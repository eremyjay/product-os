//! Relational scheduler persistence through `product-os-store`.
//!
//! PostgreSQL and SQLite share the SQL used here. The synchronous scheduler
//! calls an isolated worker that owns the asynchronous relational connection.
//! This adapter provides exclusive dispatch claims, but the scheduler's
//! schedule reconciliation and external dispatch are not transactional.

use std::sync::mpsc::{self, Sender};
use std::thread;

use chrono::{DateTime, Utc};
use product_os_store::ProductOSRelationalStore;
use tokio::runtime::Runtime;
use uuid::Uuid;

use crate::error::{JobsError, Result};
use crate::storage::sort_ready_runs;
use crate::traits::{LeaseManager, SchedulerStore};
use crate::types::{JobLease, ScheduleSpec, ScheduledRun, ScheduledRunStatus};

mod coordinated;

type Work = Box<dyn FnOnce(&ProductOSRelationalStore, &Runtime) + Send>;

/// Scheduler storage backed by a connected PostgreSQL or SQLite database.
///
/// Clones share one connection worker. Independent instances may use the same
/// database. Schedule reconciliation and external dispatch still require
/// coordination by the host for multi-scheduler deployments.
#[derive(Clone)]
pub struct RelationalSchedulerStore {
    worker: Sender<Work>,
    db_now: &'static str,
}

impl RelationalSchedulerStore {
    /// Connect an unconnected store and create the scheduler tables if absent.
    /// The store must use a real PostgreSQL or SQLite backend.
    pub fn new(mut store: ProductOSRelationalStore) -> Result<Self> {
        if !matches!(store.kind(), "postgres" | "sqlite") {
            return Err(JobsError::Backend(
                "a PostgreSQL or SQLite store is required".into(),
            ));
        }
        let db_now = match store.kind() {
            "postgres" => "CAST(EXTRACT(EPOCH FROM clock_timestamp()) * 1000000 AS BIGINT)",
            _ => "CAST((julianday('now') - 2440587.5) * 86400000000 AS BIGINT)",
        };
        let (worker, requests) = mpsc::channel::<Work>();
        let (ready, startup) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("jobs-relational-store".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready.send(Err(backend(error)));
                        return;
                    }
                };
                if let Err(error) = runtime.block_on(store.connect()) {
                    let _ = ready.send(Err(backend(error)));
                    return;
                }
                if ready.send(Ok(())).is_err() {
                    return;
                }
                for request in requests {
                    request(&store, &runtime);
                }
                let _ = runtime.block_on(store.disconnect());
            })
            .map_err(backend)?;
        startup.recv().map_err(backend)??;
        let result = Self { worker, db_now };
        result.initialize()?;
        Ok(result)
    }

    fn call<R: Send + 'static>(
        &self,
        operation: impl FnOnce(&ProductOSRelationalStore, &Runtime) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let (sender, receiver) = mpsc::sync_channel(1);
        self.worker
            .send(Box::new(move |store, runtime| {
                let _ = sender.send(operation(store, runtime));
            }))
            .map_err(|_| JobsError::Backend("relational worker stopped".into()))?;
        receiver.recv().map_err(backend)?
    }

    fn execute(&self, sql: String) -> Result<u64> {
        self.call(move |store, runtime| {
            runtime
                .block_on(store.execute_raw(&sql))
                .map(|result| result.rows_affected)
                .map_err(backend)
        })
    }

    fn query(&self, sql: String) -> Result<Vec<product_os_store::Row>> {
        self.call(move |store, runtime| runtime.block_on(store.get_raw(&sql)).map_err(backend))
    }

    fn initialize(&self) -> Result<()> {
        for sql in [
            "CREATE TABLE IF NOT EXISTS product_os_job_schedules (id TEXT PRIMARY KEY, next_at BIGINT, enabled INTEGER NOT NULL, payload TEXT NOT NULL)",
            "CREATE TABLE IF NOT EXISTS product_os_job_runs (id TEXT PRIMARY KEY, available_at BIGINT NOT NULL, status INTEGER NOT NULL, idempotency_key TEXT, payload TEXT NOT NULL)",
            "CREATE TABLE IF NOT EXISTS product_os_job_leases (run_id TEXT PRIMARY KEY, holder TEXT NOT NULL, expires_at BIGINT NOT NULL)",
            "CREATE INDEX IF NOT EXISTS product_os_job_schedules_due ON product_os_job_schedules (enabled, next_at)",
            "CREATE INDEX IF NOT EXISTS product_os_job_runs_ready ON product_os_job_runs (status, available_at)",
            "CREATE INDEX IF NOT EXISTS product_os_job_runs_key ON product_os_job_runs (idempotency_key)",
        ] {
            self.execute(sql.into())?;
        }
        self.initialize_coordination()
    }

    fn write_run(&self, run: &ScheduledRun, update: bool) -> Result<()> {
        let payload = encode_json(run)?;
        let key = run
            .job
            .idempotency_key
            .as_deref()
            .map(encoded_literal)
            .unwrap_or_else(|| "NULL".into());
        let conflict = if update {
            " ON CONFLICT (id) DO UPDATE SET available_at = excluded.available_at, status = excluded.status, idempotency_key = excluded.idempotency_key, payload = excluded.payload"
        } else {
            ""
        };
        self.execute(format!(
            "INSERT INTO product_os_job_runs (id, available_at, status, idempotency_key, payload) VALUES ('{}', {}, {}, {}, '{}'){}",
            run.id, run.available_at.timestamp_micros(), status_code(run.status), key, payload, conflict,
        ))?;
        Ok(())
    }
}

fn backend(error: impl std::fmt::Display) -> JobsError {
    JobsError::Backend(error.to_string())
}

// Encode arbitrary strings before placing them in SQL literals. Only ASCII
// hex digits reach SQL, independent of database string-escape settings.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 15) as usize] as char);
    }
    result
}

fn encoded_literal(value: &str) -> String {
    format!("'{}'", hex(value.as_bytes()))
}

fn encode_json<T: serde::Serialize>(value: &T) -> Result<String> {
    Ok(hex(&serde_json::to_vec(value).map_err(backend)?))
}

fn decode_payload<T: serde::de::DeserializeOwned>(row: &product_os_store::Row) -> Result<T> {
    let payload: String = row.get("payload").map_err(backend)?;
    if payload.len() % 2 != 0 || !payload.is_ascii() {
        return Err(backend("invalid relational scheduler payload"));
    }
    let bytes = (0..payload.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&payload[i..i + 2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(backend)?;
    serde_json::from_slice(&bytes).map_err(backend)
}

fn status_code(status: ScheduledRunStatus) -> i32 {
    match status {
        ScheduledRunStatus::Pending => 0,
        ScheduledRunStatus::Ready => 1,
        ScheduledRunStatus::Dispatched => 2,
        ScheduledRunStatus::Completed => 3,
        ScheduledRunStatus::Failed => 4,
        ScheduledRunStatus::Cancelled => 5,
        ScheduledRunStatus::DeadLetter => 6,
    }
}

impl SchedulerStore for RelationalSchedulerStore {
    fn save_schedule(&self, schedule: &ScheduleSpec) -> Result<()> {
        let next = schedule
            .next_run_at
            .map(|time| time.timestamp_micros().to_string())
            .unwrap_or_else(|| "NULL".into());
        let enabled = i32::from(schedule.enabled && !schedule.quarantined);
        self.execute(format!(
            "INSERT INTO product_os_job_schedules (id, next_at, enabled, payload) VALUES ('{}', {}, {}, '{}') ON CONFLICT (id) DO UPDATE SET next_at = excluded.next_at, enabled = excluded.enabled, payload = excluded.payload",
            schedule.id, next, enabled, encode_json(schedule)?,
        ))?;
        Ok(())
    }

    fn load_schedule(&self, id: Uuid) -> Result<Option<ScheduleSpec>> {
        self.query(format!(
            "SELECT payload FROM product_os_job_schedules WHERE id = '{id}'"
        ))?
        .first()
        .map(decode_payload)
        .transpose()
    }

    fn load_schedules(&self) -> Result<Vec<ScheduleSpec>> {
        self.query("SELECT payload FROM product_os_job_schedules ORDER BY next_at".into())?
            .iter()
            .map(decode_payload)
            .collect()
    }

    fn load_due_schedules(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduleSpec>> {
        self.query(format!("SELECT payload FROM product_os_job_schedules WHERE enabled = 1 AND next_at <= {} ORDER BY next_at LIMIT {limit}", now.timestamp_micros()))?
            .iter().map(decode_payload::<ScheduleSpec>).filter_map(|result| match result {
                Ok(schedule) if !schedule.is_due(now) => None,
                other => Some(other),
            }).collect()
    }

    fn enqueue_run(&self, run: &ScheduledRun) -> Result<()> {
        self.write_run(run, false)
    }
    fn save_run(&self, run: &ScheduledRun) -> Result<()> {
        self.write_run(run, true)
    }

    fn load_ready_runs(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduledRun>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let runs = self.query(format!("SELECT payload FROM product_os_job_runs r WHERE status IN (0, 1) AND available_at <= {} AND NOT EXISTS (SELECT 1 FROM product_os_job_leases l WHERE l.run_id = r.id AND l.expires_at > {})", now.timestamp_micros(), now.timestamp_micros()))?
            .iter().map(decode_payload::<ScheduledRun>).collect::<Result<Vec<_>>>()?
            .into_iter().filter(|run| run.is_ready(now)).collect();
        Ok(sort_ready_runs(runs, limit))
    }

    fn load_run(&self, id: Uuid) -> Result<Option<ScheduledRun>> {
        self.query(format!(
            "SELECT payload FROM product_os_job_runs WHERE id = '{id}'"
        ))?
        .first()
        .map(decode_payload)
        .transpose()
    }

    fn load_runs(&self) -> Result<Vec<ScheduledRun>> {
        self.query("SELECT payload FROM product_os_job_runs".into())?
            .iter()
            .map(decode_payload)
            .collect()
    }

    fn find_by_idempotency_key(&self, key: &str) -> Result<Option<ScheduledRun>> {
        self.query(format!(
            "SELECT payload FROM product_os_job_runs WHERE idempotency_key = {} LIMIT 1",
            encoded_literal(key)
        ))?
        .first()
        .map(decode_payload)
        .transpose()
    }

    fn count_pending_runs(&self) -> Result<usize> {
        let rows = self.query(
            "SELECT COUNT(*) AS count FROM product_os_job_runs WHERE status IN (0, 1)".into(),
        )?;
        let count: i64 = rows
            .first()
            .ok_or_else(|| backend("missing count"))?
            .get("count")
            .map_err(backend)?;
        usize::try_from(count).map_err(backend)
    }
}

impl LeaseManager for RelationalSchedulerStore {
    fn claim(&self, id: Uuid, holder: &str, expires_at: DateTime<Utc>) -> Result<JobLease> {
        self.try_claim(id, holder, Utc::now(), expires_at)?
            .ok_or_else(|| backend("run is unavailable or already leased"))
    }

    fn try_claim(
        &self,
        id: Uuid,
        holder: &str,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Option<JobLease>> {
        let changed = self.execute(format!(
            "INSERT INTO product_os_job_leases (run_id, holder, expires_at) SELECT id, {}, {} FROM product_os_job_runs WHERE id = '{}' AND status IN (0, 1) AND available_at <= {} ON CONFLICT (run_id) DO UPDATE SET holder = excluded.holder, expires_at = excluded.expires_at WHERE product_os_job_leases.expires_at <= {}",
            encoded_literal(holder), expires_at.timestamp_micros(), id, now.timestamp_micros(), now.timestamp_micros(),
        ))?;
        Ok((changed == 1).then(|| JobLease {
            job_id: id,
            holder: holder.into(),
            expires_at,
        }))
    }

    fn load_lease(&self, id: Uuid) -> Result<Option<JobLease>> {
        self.query(format!(
            "SELECT run_id, holder, expires_at FROM product_os_job_leases WHERE run_id = '{id}'"
        ))?
        .first()
        .map(decode_lease)
        .transpose()
    }

    fn load_leases(&self) -> Result<Vec<JobLease>> {
        self.query("SELECT run_id, holder, expires_at FROM product_os_job_leases".into())?
            .iter()
            .map(decode_lease)
            .collect()
    }

    fn release(&self, id: Uuid) -> Result<()> {
        self.execute(format!(
            "DELETE FROM product_os_job_leases WHERE run_id = '{id}'"
        ))?;
        Ok(())
    }

    fn release_claim(&self, lease: &JobLease) -> Result<()> {
        self.execute(format!("DELETE FROM product_os_job_leases WHERE run_id = '{}' AND holder = {} AND expires_at = {}", lease.job_id, encoded_literal(&lease.holder), lease.expires_at.timestamp_micros()))?;
        Ok(())
    }
}

fn decode_lease(row: &product_os_store::Row) -> Result<JobLease> {
    let id: String = row.get("run_id").map_err(backend)?;
    let holder: String = row.get("holder").map_err(backend)?;
    if holder.len() % 2 != 0 || !holder.is_ascii() {
        return Err(backend("invalid lease holder"));
    }
    let bytes = (0..holder.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&holder[i..i + 2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(backend)?;
    let expires: i64 = row.get("expires_at").map_err(backend)?;
    Ok(JobLease {
        job_id: Uuid::parse_str(&id).map_err(backend)?,
        holder: String::from_utf8(bytes).map_err(backend)?,
        expires_at: DateTime::from_timestamp_micros(expires)
            .ok_or_else(|| backend("invalid lease expiry"))?,
    })
}
