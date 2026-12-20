//! Compare the scheduler's per-tick cached status summary with the former
//! full-index scan at increasing retained-run counts.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, Utc};
use product_os_jobs::{JobSpec, RunIndex, RunOrigin, ScheduledRun, ScheduledRunStatus};
use uuid::Uuid;

const SAMPLES: usize = 21;
const TARGET_SCANNED_RUNS_PER_SAMPLE: usize = 100_000;
static RESULT_SINK: AtomicU64 = AtomicU64::new(0);

fn main() {
    println!("run-index status summary benchmark (21 samples; local microbenchmark)");
    println!("runs,sample_iterations,legacy_scan_median_ns,legacy_scan_p95_ns,cached_median_ns,cached_p95_ns,speedup");

    for count in [1_000, 10_000, 100_000] {
        let (index, legacy_runs) = build_indexes(count);
        assert_eq!(index.counts_by_status(), legacy_scan(&legacy_runs));
        let iterations = (TARGET_SCANNED_RUNS_PER_SAMPLE / count).max(1);
        let scan = measure_samples(iterations, || {
            consume(legacy_scan(black_box(&legacy_runs)));
        });
        let cached = measure_samples(iterations, || {
            consume(black_box(&index).counts_by_status());
        });
        let speedup = scan.median.as_secs_f64() / cached.median.as_secs_f64();
        println!(
            "{count},{iterations},{},{},{},{},{speedup:.2}x",
            scan.median.as_nanos(),
            scan.p95.as_nanos(),
            cached.median.as_nanos(),
            cached.p95.as_nanos(),
        );
    }
}

struct Samples {
    median: Duration,
    p95: Duration,
}

fn measure_samples(iterations: usize, mut operation: impl FnMut()) -> Samples {
    let mut samples = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let start = Instant::now();
        for _ in 0..iterations {
            operation();
        }
        samples.push(start.elapsed() / iterations as u32);
    }
    samples.sort_unstable();
    Samples {
        median: samples[SAMPLES / 2],
        p95: samples[(SAMPLES * 95).div_ceil(100).saturating_sub(1)],
    }
}

fn build_indexes(count: usize) -> (RunIndex, HashMap<Uuid, Arc<ScheduledRun>>) {
    let index = RunIndex::new();
    let mut legacy = HashMap::with_capacity(count);
    let now = Utc::now();
    let mut status_seed = now.timestamp_micros() as u64 ^ count as u64;
    let statuses = [
        ScheduledRunStatus::Pending,
        ScheduledRunStatus::Ready,
        ScheduledRunStatus::Dispatched,
        ScheduledRunStatus::Completed,
        ScheduledRunStatus::Failed,
        ScheduledRunStatus::Cancelled,
        ScheduledRunStatus::DeadLetter,
    ];

    for position in 0..count {
        // Runtime-derived status distribution prevents the benchmark compiler
        // from folding a known repeating enum sequence into fixed counts.
        status_seed ^= status_seed << 13;
        status_seed ^= status_seed >> 7;
        status_seed ^= status_seed << 17;
        let run = ScheduledRun {
            id: Uuid::from_u128(position as u128 + 1),
            schedule_id: None,
            job: JobSpec::new("benchmark", serde_json::Value::Null),
            available_at: now + ChronoDuration::days(1),
            status: statuses[(status_seed as usize) % statuses.len()],
            attempt: 0,
            dispatched_job_id: None,
            origin: RunOrigin::Manual,
            completed_at: None,
            error: None,
        };
        index.upsert(run.clone());
        legacy.insert(run.id, Arc::new(run));
    }

    (index, legacy)
}

#[inline(never)]
fn legacy_scan(runs: &HashMap<Uuid, Arc<ScheduledRun>>) -> HashMap<String, u64> {
    let mut counts = HashMap::new();
    for run in runs.values() {
        let status = black_box(run.status);
        let key = format!("{status:?}").to_lowercase();
        *counts.entry(key).or_insert(0) += 1;
    }
    counts
}

fn consume(counts: HashMap<String, u64>) {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (status, count) in counts {
        status.hash(&mut hasher);
        count.hash(&mut hasher);
    }
    RESULT_SINK.fetch_xor(black_box(hasher.finish()), Ordering::Relaxed);
}
