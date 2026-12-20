//! Transactional coordination over the shared relational store.

use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

use super::{
    backend, decode_payload, encode_json, encoded_literal, status_code, RelationalSchedulerStore,
};
use crate::coordination::{
    validate_duration, Admission, CancellationCommit, ClaimIdentity, CompletionCommit,
    CoordinatedSchedulerStore, DispatchIntent, DispatchedClaim, ReconciliationCommit,
    ScheduleSnapshot,
};
use crate::error::Result;
use crate::types::{ScheduleSpec, ScheduledRun, ScheduledRunStatus};

// Every coordinated write first updates this singleton row. PostgreSQL locks
// the row and SQLite takes its writer lock until the transaction commits.
// The acceptance flag gates every subsequent statement in the transaction.
const GATE: &str = "EXISTS (SELECT 1 FROM product_os_job_coord_gate WHERE id = 1 AND accepted = 1)";

impl RelationalSchedulerStore {
    pub(super) fn initialize_coordination(&self) -> Result<()> {
        for sql in [
            "CREATE TABLE IF NOT EXISTS product_os_job_coord_gate (id INTEGER PRIMARY KEY, accepted INTEGER NOT NULL)",
            "INSERT INTO product_os_job_coord_gate (id, accepted) VALUES (1, 0) ON CONFLICT (id) DO NOTHING",
            "CREATE TABLE IF NOT EXISTS product_os_job_schedule_revisions (schedule_id TEXT PRIMARY KEY, revision BIGINT NOT NULL)",
            "INSERT INTO product_os_job_schedule_revisions (schedule_id, revision) SELECT id, 0 FROM product_os_job_schedules WHERE 1 = 1 ON CONFLICT (schedule_id) DO NOTHING",
            "CREATE TABLE IF NOT EXISTS product_os_job_occurrences (schedule_id TEXT NOT NULL, occurrence_at BIGINT NOT NULL, run_id TEXT NOT NULL, PRIMARY KEY (schedule_id, occurrence_at))",
            "CREATE TABLE IF NOT EXISTS product_os_job_claims (run_id TEXT PRIMARY KEY, generation BIGINT NOT NULL, token TEXT, holder TEXT, expires_at BIGINT, active INTEGER NOT NULL, concurrency_key TEXT, execution_id TEXT)",
            "CREATE INDEX IF NOT EXISTS product_os_job_claims_key ON product_os_job_claims (concurrency_key, active)",
            "CREATE TABLE IF NOT EXISTS product_os_job_dispatch_outbox (run_id TEXT PRIMARY KEY, generation BIGINT NOT NULL, state TEXT NOT NULL, delivery_token TEXT, delivery_until BIGINT)",
            "CREATE INDEX IF NOT EXISTS product_os_job_outbox_state ON product_os_job_dispatch_outbox (state, delivery_until)",
        ] {
            self.execute(sql.into())?;
        }
        Ok(())
    }

    fn atomic(&self, condition: String, statements: Vec<String>) -> Result<bool> {
        let mut sql = vec![
            "UPDATE product_os_job_coord_gate SET accepted = 0 WHERE id = 1".into(),
            format!(
                "UPDATE product_os_job_coord_gate SET accepted = 1 WHERE id = 1 AND ({condition})"
            ),
        ];
        sql.extend(statements);
        self.call(move |store, runtime| {
            let results = runtime
                .block_on(store.transaction_raw(&sql))
                .map_err(backend)?;
            Ok(results.get(1).is_some_and(|r| r.rows_affected == 1))
        })
    }

    fn db_time(&self) -> &str {
        self.db_now
    }
}

fn schedule_update(schedule: &ScheduleSpec) -> Result<String> {
    let next = schedule
        .next_run_at
        .map(|t| t.timestamp_micros().to_string())
        .unwrap_or_else(|| "NULL".into());
    let enabled = i32::from(schedule.enabled && !schedule.quarantined);
    Ok(format!("UPDATE product_os_job_schedules SET next_at = {next}, enabled = {enabled}, payload = '{}' WHERE id = '{}' AND {GATE}", encode_json(schedule)?, schedule.id))
}

fn run_insert(run: &ScheduledRun, extra: &str) -> Result<String> {
    let key = run
        .job
        .idempotency_key
        .as_deref()
        .map(encoded_literal)
        .unwrap_or_else(|| "NULL".into());
    Ok(format!("INSERT INTO product_os_job_runs (id, available_at, status, idempotency_key, payload) SELECT '{}', {}, {}, {key}, '{}' WHERE {GATE} AND ({extra})",
        run.id, run.available_at.timestamp_micros(), status_code(run.status), encode_json(run)?))
}

fn run_update(run: &ScheduledRun) -> Result<String> {
    Ok(format!("UPDATE product_os_job_runs SET available_at = {}, status = {}, payload = '{}' WHERE id = '{}' AND {GATE}",
        run.available_at.timestamp_micros(), status_code(run.status), encode_json(run)?, run.id))
}

fn revision_condition(id: Uuid, revision: i64) -> String {
    format!("EXISTS (SELECT 1 FROM product_os_job_schedule_revisions WHERE schedule_id = '{id}' AND revision = {revision})")
}

fn revision_update(id: Uuid) -> String {
    format!("UPDATE product_os_job_schedule_revisions SET revision = revision + 1 WHERE schedule_id = '{id}' AND {GATE}")
}

impl CoordinatedSchedulerStore for RelationalSchedulerStore {
    fn put_schedule(&self, schedule: &ScheduleSpec) -> Result<()> {
        let next = schedule
            .next_run_at
            .map(|t| t.timestamp_micros().to_string())
            .unwrap_or_else(|| "NULL".into());
        let enabled = i32::from(schedule.enabled && !schedule.quarantined);
        let insert = format!("INSERT INTO product_os_job_schedules (id, next_at, enabled, payload) SELECT '{}', {next}, {enabled}, '{}' WHERE {GATE} ON CONFLICT (id) DO UPDATE SET next_at = excluded.next_at, enabled = excluded.enabled, payload = excluded.payload",
            schedule.id, encode_json(schedule)?);
        let revision = format!("INSERT INTO product_os_job_schedule_revisions (schedule_id, revision) SELECT '{}', 0 WHERE {GATE} ON CONFLICT (schedule_id) DO UPDATE SET revision = product_os_job_schedule_revisions.revision + 1", schedule.id);
        self.atomic("1 = 1".into(), vec![insert, revision])?;
        Ok(())
    }

    fn schedule_snapshot(&self, id: Uuid) -> Result<Option<ScheduleSnapshot>> {
        let rows = self.query(format!("SELECT s.payload, v.revision FROM product_os_job_schedules s JOIN product_os_job_schedule_revisions v ON v.schedule_id = s.id WHERE s.id = '{id}'"))?;
        rows.first()
            .map(|row| {
                Ok(ScheduleSnapshot {
                    schedule: decode_payload(row)?,
                    revision: row.get("revision").map_err(backend)?,
                })
            })
            .transpose()
    }

    fn commit_reconciliation(&self, commit: &ReconciliationCommit) -> Result<bool> {
        let id = commit.schedule.id;
        if commit.runs.len() != commit.occurrences.len() {
            return Err(backend("each reconciled run requires an occurrence key"));
        }
        let mut seen = std::collections::HashSet::new();
        let mut condition = revision_condition(id, commit.expected_revision);
        let mut statements = vec![schedule_update(&commit.schedule)?, revision_update(id)];
        for (run, occurrence) in commit.runs.iter().zip(&commit.occurrences) {
            if run.schedule_id != Some(id) {
                return Err(backend("reconciliation run belongs to another schedule"));
            }
            let occurrence = occurrence.timestamp_micros();
            if !seen.insert(occurrence) {
                return Err(backend("duplicate occurrence in reconciliation"));
            }
            condition.push_str(&format!(" AND NOT EXISTS (SELECT 1 FROM product_os_job_occurrences WHERE schedule_id = '{id}' AND occurrence_at = {occurrence})"));
            statements.push(format!("INSERT INTO product_os_job_occurrences (schedule_id, occurrence_at, run_id) SELECT '{id}', {occurrence}, '{}' WHERE {GATE}", run.id));
            statements.push(run_insert(run, "1 = 1")?);
        }
        self.atomic(condition, statements)
    }

    fn admit(&self, run: &ScheduledRun, max_pending: usize) -> Result<Admission> {
        let key_condition = run
            .job
            .idempotency_key
            .as_deref()
            .map(|key| {
                format!(
                    "NOT EXISTS (SELECT 1 FROM product_os_job_runs WHERE idempotency_key = {})",
                    encoded_literal(key)
                )
            })
            .unwrap_or_else(|| "1 = 1".into());
        let limit = i64::try_from(max_pending).unwrap_or(i64::MAX);
        let condition = format!("{key_condition} AND (SELECT COUNT(*) FROM product_os_job_runs WHERE status IN (0, 1)) < {limit}");
        if self.atomic(condition, vec![run_insert(run, "1 = 1")?])? {
            return Ok(Admission::Inserted);
        }
        if let Some(key) = &run.job.idempotency_key {
            if crate::traits::SchedulerStore::find_by_idempotency_key(self, key)?.is_some() {
                return Ok(Admission::Duplicate);
            }
        }
        Ok(Admission::Full)
    }

    fn coordinated_ready(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduledRun>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let rows = self.query(format!("SELECT r.payload FROM product_os_job_runs r WHERE r.status IN (0, 1) AND r.available_at <= {} AND NOT EXISTS (SELECT 1 FROM product_os_job_claims c WHERE c.run_id = r.id AND c.active = 1)", now.timestamp_micros()))?;
        let runs = rows
            .iter()
            .map(decode_payload::<ScheduledRun>)
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .filter(|r| r.is_ready(now))
            .collect();
        Ok(crate::storage::sort_ready_runs(runs, limit))
    }

    fn prepare_dispatch(
        &self,
        id: Uuid,
        due_at: DateTime<Utc>,
        holder: &str,
        lease: Duration,
    ) -> Result<bool> {
        let duration = validate_duration(lease)?;
        let Some(run) = crate::traits::SchedulerStore::load_run(self, id)? else {
            return Ok(false);
        };
        if !run.is_ready(due_at) {
            return Ok(false);
        }
        let token = Uuid::new_v4();
        let key = run
            .job
            .concurrency_policy
            .as_ref()
            .and_then(|p| p.key.as_deref())
            .map(encoded_literal)
            .unwrap_or_else(|| "NULL".into());
        let mut condition = format!("EXISTS (SELECT 1 FROM product_os_job_runs WHERE id = '{id}' AND status IN (0, 1) AND payload = '{}') AND NOT EXISTS (SELECT 1 FROM product_os_job_claims WHERE run_id = '{id}' AND active = 1)", encode_json(&run)?);
        for dependency in &run.job.depends_on {
            condition.push_str(&format!(" AND EXISTS (SELECT 1 FROM product_os_job_runs WHERE id = '{dependency}' AND status = 3)"));
        }
        if let Some(policy) = &run.job.concurrency_policy {
            if policy.key.is_some() {
                condition.push_str(&format!(" AND (SELECT COUNT(*) FROM product_os_job_claims WHERE active = 1 AND concurrency_key = {key}) < {}", policy.max_concurrent_runs));
            }
        }
        let now = self.db_time();
        let claim = format!("INSERT INTO product_os_job_claims (run_id, generation, token, holder, expires_at, active, concurrency_key) SELECT '{id}', 1, '{token}', {}, {now} + {duration}, 1, {key} WHERE {GATE} ON CONFLICT (run_id) DO UPDATE SET generation = product_os_job_claims.generation + 1, token = excluded.token, holder = excluded.holder, expires_at = excluded.expires_at, active = 1, concurrency_key = excluded.concurrency_key, execution_id = NULL", encoded_literal(holder));
        let outbox = format!("INSERT INTO product_os_job_dispatch_outbox (run_id, generation, state) SELECT run_id, generation, 'pending' FROM product_os_job_claims WHERE run_id = '{id}' AND token = '{token}' AND {GATE} ON CONFLICT (run_id) DO UPDATE SET generation = excluded.generation, state = 'pending', delivery_token = NULL, delivery_until = NULL");
        self.atomic(condition, vec![claim, outbox])
    }

    fn take_dispatch(&self, lease: Duration) -> Result<Option<DispatchIntent>> {
        let duration = validate_duration(lease)?;
        let token = Uuid::new_v4();
        let now = self.db_time();
        let eligible = format!("(o.state = 'pending' OR (o.state = 'delivering' AND o.delivery_until <= {now})) AND c.active = 1 AND c.generation = o.generation AND c.expires_at > {now}");
        let take = format!("UPDATE product_os_job_dispatch_outbox SET state = 'delivering', delivery_token = '{token}', delivery_until = {now} + {duration} WHERE run_id = (SELECT o.run_id FROM product_os_job_dispatch_outbox o JOIN product_os_job_claims c ON c.run_id = o.run_id WHERE {eligible} ORDER BY o.run_id LIMIT 1) AND {GATE}");
        self.atomic("1 = 1".into(), vec![take])?;
        let rows = self.query(format!("SELECT r.payload, c.run_id, c.generation, c.token FROM product_os_job_dispatch_outbox o JOIN product_os_job_claims c ON c.run_id = o.run_id AND c.generation = o.generation JOIN product_os_job_runs r ON r.id = o.run_id WHERE o.delivery_token = '{token}' AND o.state = 'delivering' AND c.active = 1"))?;
        rows.first()
            .map(|row| {
                let id: String = row.get("run_id").map_err(backend)?;
                let claim_token: String = row.get("token").map_err(backend)?;
                Ok(DispatchIntent {
                    run: decode_payload(row)?,
                    claim: ClaimIdentity {
                        run_id: Uuid::parse_str(&id).map_err(backend)?,
                        generation: row.get("generation").map_err(backend)?,
                        token: Uuid::parse_str(&claim_token).map_err(backend)?,
                    },
                    delivery_token: token,
                })
            })
            .transpose()
    }

    fn acknowledge_dispatch(&self, intent: &DispatchIntent, execution_id: Uuid) -> Result<bool> {
        let id = intent.claim.run_id;
        if intent.run.id != id {
            return Err(backend("dispatch run does not match claim"));
        }
        let mut run = intent.run.clone();
        run.status = ScheduledRunStatus::Dispatched;
        run.dispatched_job_id = Some(execution_id);
        let now = self.db_time();
        let condition = format!("EXISTS (SELECT 1 FROM product_os_job_claims c JOIN product_os_job_dispatch_outbox o ON o.run_id = c.run_id AND o.generation = c.generation JOIN product_os_job_runs r ON r.id = c.run_id WHERE c.run_id = '{id}' AND c.generation = {} AND c.token = '{}' AND c.active = 1 AND c.expires_at > {now} AND o.state = 'delivering' AND o.delivery_token = '{}' AND o.delivery_until > {now} AND r.status IN (0, 1))",
            intent.claim.generation, intent.claim.token, intent.delivery_token);
        self.atomic(condition, vec![
            run_update(&run)?,
            format!("UPDATE product_os_job_claims SET execution_id = '{execution_id}' WHERE run_id = '{id}' AND {GATE}"),
            format!("UPDATE product_os_job_dispatch_outbox SET state = 'sent', delivery_token = NULL, delivery_until = NULL WHERE run_id = '{id}' AND {GATE}"),
        ])
    }

    fn dispatched_claims(&self, limit: usize) -> Result<Vec<DispatchedClaim>> {
        let now = self.db_time();
        let rows = self.query(format!(
            "SELECT c.run_id, c.generation, c.token, c.execution_id FROM product_os_job_claims c JOIN product_os_job_runs r ON r.id = c.run_id WHERE c.active = 1 AND c.expires_at > {now} AND c.execution_id IS NOT NULL AND r.status = 2 ORDER BY c.expires_at, c.run_id LIMIT {limit}"
        ))?;
        rows.iter()
            .map(|row| {
                let id: String = row.get("run_id").map_err(backend)?;
                let token: String = row.get("token").map_err(backend)?;
                let execution: String = row.get("execution_id").map_err(backend)?;
                Ok(DispatchedClaim {
                    claim: ClaimIdentity {
                        run_id: Uuid::parse_str(&id).map_err(backend)?,
                        generation: row.get("generation").map_err(backend)?,
                        token: Uuid::parse_str(&token).map_err(backend)?,
                    },
                    execution_id: Uuid::parse_str(&execution).map_err(backend)?,
                })
            })
            .collect()
    }

    fn commit_completion(&self, commit: &CompletionCommit) -> Result<bool> {
        let id = commit.claim.run_id;
        if commit.run.id != id || !commit.run.status.is_terminal() {
            return Err(backend("invalid completion run"));
        }
        let now = self.db_time();
        let mut condition = format!("EXISTS (SELECT 1 FROM product_os_job_claims c JOIN product_os_job_runs r ON r.id = c.run_id WHERE c.run_id = '{id}' AND c.generation = {} AND c.token = '{}' AND c.execution_id = '{}' AND c.active = 1 AND c.expires_at > {now} AND r.status = 2)",
            commit.claim.generation, commit.claim.token, commit.execution_id);
        let mut statements = vec![run_update(&commit.run)?];
        if let Some(snapshot) = &commit.schedule {
            let schedule_id = snapshot.schedule.id;
            if commit.run.schedule_id != Some(schedule_id) {
                return Err(backend("completion schedule does not match run"));
            }
            condition.push_str(&format!(
                " AND {}",
                revision_condition(schedule_id, snapshot.revision)
            ));
            statements.push(schedule_update(&snapshot.schedule)?);
            statements.push(revision_update(schedule_id));
        } else if let Some(schedule_id) = commit.run.schedule_id {
            condition.push_str(&format!(" AND NOT EXISTS (SELECT 1 FROM product_os_job_schedules WHERE id = '{schedule_id}')"));
        }
        for run in &commit.new_runs {
            // Follow-ups with an existing key are suppressed. Retries retain
            // their original key and are separate runs.
            let extra = if run.origin == crate::types::RunOrigin::Retry {
                "1 = 1".into()
            } else if let Some(key) = &run.job.idempotency_key {
                format!(
                    "NOT EXISTS (SELECT 1 FROM product_os_job_runs WHERE idempotency_key = {})",
                    encoded_literal(key)
                )
            } else {
                "1 = 1".into()
            };
            statements.push(run_insert(run, &extra)?);
        }
        statements.push(format!("UPDATE product_os_job_claims SET active = 0, token = NULL, holder = NULL, expires_at = NULL, execution_id = NULL, concurrency_key = NULL WHERE run_id = '{id}' AND {GATE}"));
        self.atomic(condition, statements)
    }

    fn renew_claim(&self, claim: &ClaimIdentity, lease: Duration) -> Result<bool> {
        let duration = validate_duration(lease)?;
        let now = self.db_time();
        let condition = format!(
            "EXISTS (SELECT 1 FROM product_os_job_claims WHERE run_id = '{}' AND generation = {} AND token = '{}' AND active = 1 AND expires_at > {now})",
            claim.run_id, claim.generation, claim.token,
        );
        self.atomic(condition, vec![format!(
            "UPDATE product_os_job_claims SET expires_at = CASE WHEN expires_at > {now} + {duration} THEN expires_at ELSE {now} + {duration} END WHERE run_id = '{}' AND {GATE}",
            claim.run_id,
        )])
    }

    fn commit_cancellation(&self, commit: &CancellationCommit) -> Result<bool> {
        let id = commit.expected_run.id;
        if commit.run.id != id || commit.run.status != ScheduledRunStatus::Cancelled {
            return Err(backend("invalid cancellation"));
        }
        let mut condition = format!(
            "EXISTS (SELECT 1 FROM product_os_job_runs WHERE id = '{id}' AND status IN (0, 1, 2) AND payload = '{}')",
            encode_json(&commit.expected_run)?,
        );
        let mut statements = vec![run_update(&commit.run)?];
        if let Some(snapshot) = &commit.schedule {
            let schedule_id = snapshot.schedule.id;
            if commit.run.schedule_id != Some(schedule_id) {
                return Err(backend("cancellation schedule does not match run"));
            }
            condition.push_str(&format!(
                " AND {}",
                revision_condition(schedule_id, snapshot.revision)
            ));
            statements.push(schedule_update(&snapshot.schedule)?);
            statements.push(revision_update(schedule_id));
        } else if let Some(schedule_id) = commit.run.schedule_id {
            condition.push_str(&format!(" AND NOT EXISTS (SELECT 1 FROM product_os_job_schedules WHERE id = '{schedule_id}')"));
        }
        statements.push(format!("UPDATE product_os_job_claims SET active = 0, token = NULL, holder = NULL, expires_at = NULL, execution_id = NULL, concurrency_key = NULL WHERE run_id = '{id}' AND {GATE}"));
        statements.push(format!("UPDATE product_os_job_dispatch_outbox SET state = 'cancelled', delivery_token = NULL, delivery_until = NULL WHERE run_id = '{id}' AND {GATE}"));
        self.atomic(condition, statements)
    }

    fn recover_expired(&self, limit: usize) -> Result<usize> {
        let now = self.db_time();
        let rows = self.query(format!("SELECT run_id, generation, token FROM product_os_job_claims WHERE active = 1 AND expires_at <= {now} ORDER BY expires_at LIMIT {limit}"))?;
        let mut recovered = 0;
        for row in rows {
            let id: String = row.get("run_id").map_err(backend)?;
            let id = Uuid::parse_str(&id).map_err(backend)?;
            let generation: i64 = row.get("generation").map_err(backend)?;
            let token: String = row.get("token").map_err(backend)?;
            let token = Uuid::parse_str(&token).map_err(backend)?;
            let Some(mut run) = crate::traits::SchedulerStore::load_run(self, id)? else {
                continue;
            };
            if !matches!(
                run.status,
                ScheduledRunStatus::Pending
                    | ScheduledRunStatus::Ready
                    | ScheduledRunStatus::Dispatched
            ) {
                continue;
            }
            let condition = format!("EXISTS (SELECT 1 FROM product_os_job_claims WHERE run_id = '{id}' AND generation = {generation} AND token = '{token}' AND active = 1 AND expires_at <= {now})");
            run.status = ScheduledRunStatus::Pending;
            run.dispatched_job_id = None;
            let accepted = self.atomic(condition, vec![
                run_update(&run)?,
                format!("UPDATE product_os_job_claims SET active = 0, token = NULL, holder = NULL, expires_at = NULL, execution_id = NULL, concurrency_key = NULL WHERE run_id = '{id}' AND {GATE}"),
                format!("UPDATE product_os_job_dispatch_outbox SET state = 'cancelled', delivery_token = NULL, delivery_until = NULL WHERE run_id = '{id}' AND {GATE}"),
            ])?;
            recovered += usize::from(accepted);
        }
        Ok(recovered)
    }
}
