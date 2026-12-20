#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

pub mod clock;
pub mod coordination;
pub mod cron;
mod diagnostics;
pub mod error;
pub mod event_trigger;
/// Structured scheduler event contracts for host policies.
pub mod events;
pub mod index;
pub mod indexed_store;
#[cfg(feature = "relational-store")]
pub mod relational_store;
pub mod scheduler;
pub mod storage;
pub mod traits;
pub mod types;

#[cfg(feature = "daemon")]
pub mod daemon;

pub use clock::{Clock, SystemClock};
#[cfg(feature = "daemon")]
#[allow(deprecated)]
pub use daemon::DaemonJobDispatcher;
#[cfg(feature = "daemon")]
pub use daemon::{CompletionPollReport, DaemonIdempotentDispatcher, DaemonListenAddr};
pub use error::{JobsError, Result};
pub use index::{LeaseIndex, RunIndex, RunIndexWarmup, RunWarmupPhase, ScheduleIndex};
pub use indexed_store::{IndexedSchedulerStore, WarmupConfig};
#[cfg(feature = "relational-store")]
pub use relational_store::RelationalSchedulerStore;
pub use scheduler::{ReconciliationReport, SchedulerEngine, SchedulerMetrics};
pub use storage::{
    sort_ready_runs, FileSchedulerStore, InMemorySchedulerStore, MaintenanceBatchResult,
    RunMaintenanceReport, RunMaintenanceSession, RunRetentionPolicy, StorageKind,
};
pub use traits::{JobDispatcher, JobExecutor, LeaseManager, SchedulerStore};
pub use types::{
    matches_filters, AgentEvent, AgentEventKind, CalendarPattern, CalendarTrigger,
    ConcurrencyPolicy, DispatchReceipt, DispatchRequest, EventContextInclude, EventSourceIdentity,
    EventTriggerFilters, EventTriggerSpec, HarnessQualityContextInclude, JobLease, JobOutcome,
    JobPriority, JobSpec, MisfirePolicy, ModelStepStartContextInclude, QueuePolicy, ReconcileMode,
    ReconcileOptions, RecoverySettings, RetryPolicy, RunOrigin, ScheduleSpec, ScheduledRun,
    ScheduledRunStatus, SessionFinishedContextInclude, SharedContextInclude, TriggerSpec,
};
