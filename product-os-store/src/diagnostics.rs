//! Reviewed storage failure classification; never formats driver payloads into logs.

use crate::ProductOSStoreError;

/// Payload-free backend failure categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreFailureKind {
    /// authentication failed.
    Authentication,
    /// connection dropped.
    ConnectionDropped,
    /// server busy.
    ServerBusy,
    /// cluster unavailable.
    ClusterUnavailable,
    /// read only server.
    ReadOnly,
    /// topology changed.
    TopologyChanged,
    /// transaction aborted.
    TransactionAborted,
    /// script missing.
    ScriptMissing,
    /// queue empty.
    QueueEmpty,

    /// A storage file or parent directory is missing.
    PathMissing,
    /// table missing.
    TableMissing,
    /// value missing.
    ValueMissing,
    /// database locked.
    DatabaseLocked,
    /// storage corrupted.
    Corrupted,
    /// value too large.
    ValueTooLarge,
    /// storage type mismatch.
    TypeMismatch,
    /// lock poisoned.
    LockPoisoned,
    /// storage upgrade required.
    UpgradeRequired,
    /// store not connected.
    NotConnected,
    /// invalid search pattern.
    InvalidPattern,

    /// pool timeout.
    PoolTimeout,
    /// pool closed.
    PoolClosed,
    /// row not found.
    NotFound,
    /// unique constraint.
    UniqueConstraint,
    /// foreign key constraint.
    ForeignKeyConstraint,
    /// not null constraint.
    NotNullConstraint,
    /// check constraint.
    CheckConstraint,
    /// decode failed.
    Decode,
    /// permission denied.
    PermissionDenied,
    /// io timeout.
    Timeout,
    /// connection refused.
    ConnectionRefused,
    /// io failed.
    Io,
    /// tls failed.
    Tls,
    /// protocol failed.
    Protocol,
    /// configuration invalid.
    Configuration,
    /// database failed.
    Database,
    /// driver failed.
    Driver,
}

impl StoreFailureKind {
    /// Stable reason and reviewed investigation guidance.
    pub fn diagnostic_detail(self) -> (&'static str, &'static str) {
        match self {
            Self::Authentication => ("authentication_failed", "The storage server requires or rejected authentication. Check configured credentials and account permissions without logging their values."),
            Self::ConnectionDropped => ("connection_dropped", "The storage connection closed unexpectedly. Check server restarts, network interruptions, and connection reuse."),
            Self::ServerBusy => ("server_busy", "The storage server is loading data or requested a later retry. Check readiness and use the caller retry policy."),
            Self::ClusterUnavailable => ("cluster_unavailable", "No usable storage cluster node was available. Check cluster health, topology, and discovery configuration."),
            Self::ReadOnly => ("read_only_server", "The write reached a read-only storage node. Check failover state and whether the connection targets a writable primary."),
            Self::TopologyChanged => ("topology_changed", "The storage server redirected the operation to another node. Check cluster-aware routing and topology refresh."),
            Self::TransactionAborted => ("transaction_aborted", "The storage server aborted the transaction or script. Check earlier command errors and transaction preconditions."),
            Self::ScriptMissing => ("script_missing", "The requested server-side script was unavailable. Check script loading after restart or failover."),
            Self::QueueEmpty => ("queue_empty", "The queue returned no item. This is an ordinary empty-queue outcome, not proof of a storage failure."),

            Self::PathMissing => ("storage_path_missing", "A storage file or parent directory is missing. Check directory provisioning and the configured storage location."),
            Self::TableMissing => ("table_missing", "The requested storage group or queue table does not exist. Check initialization and whether an empty collection is expected."),
            Self::ValueMissing => ("value_missing", "The requested key or queue item is absent. Check whether absence is expected or the item was already removed."),
            Self::DatabaseLocked => ("database_locked", "The database is already open or locked. Check competing processes and existing store handles."),
            Self::Corrupted => ("storage_corrupted", "The storage engine detected corruption. Check storage health and recovery procedures before retrying writes."),
            Self::ValueTooLarge => ("value_too_large", "The value exceeds the storage engine limit. Check item sizing or split the data into supported units."),
            Self::TypeMismatch => ("storage_type_mismatch", "The stored table type does not match the requested type. Check schema and group/queue configuration."),
            Self::LockPoisoned => ("lock_poisoned", "A storage lock was poisoned after an earlier panic. Check the preceding failure before recreating the store."),
            Self::UpgradeRequired => ("storage_upgrade_required", "The on-disk database format requires an upgrade. Check supported engine versions and migration procedures."),
            Self::NotConnected => ("store_not_connected", "The store has no active database handle. Connect it before use and check shutdown ordering."),
            Self::InvalidPattern => ("invalid_search_pattern", "The search pattern is absent or invalid. Check the supported regular-expression syntax."),

            Self::PoolTimeout => ("pool_timeout", "The connection pool did not provide a connection before its deadline. Check pool capacity, long-running transactions, and database health."),
            Self::PoolClosed => ("pool_closed", "The connection pool is closed. Check shutdown ordering and use of a disconnected store."),
            Self::NotFound => ("row_not_found", "The requested row was absent. Check whether absence is expected and whether concurrent deletion occurred."),
            Self::UniqueConstraint => ("unique_constraint", "The write violated a uniqueness constraint. Check duplicate insertion or concurrent writers."),
            Self::ForeignKeyConstraint => ("foreign_key_constraint", "The write violated a foreign-key constraint. Check referenced-record existence and transaction ordering."),
            Self::NotNullConstraint => ("not_null_constraint", "The write omitted a required value. Check schema requirements and input mapping."),
            Self::CheckConstraint => ("check_constraint", "The write violated a database check constraint. Check input validation against the schema."),
            Self::Decode => ("decode_failed", "A database value could not be decoded. Check schema/type compatibility and row conversion."),
            Self::PermissionDenied => ("permission_denied", "Storage access was denied. Check database or filesystem permissions."),
            Self::Timeout => ("io_timeout", "Storage I/O timed out. Check database responsiveness and network/storage health."),
            Self::ConnectionRefused => ("connection_refused", "The storage connection was refused. Check the listener and connection configuration."),
            Self::Io => ("io_failed", "Storage I/O failed. Check filesystem/network availability and database health."),
            Self::Tls => ("tls_failed", "The database TLS handshake failed. Check trust configuration and required protocol compatibility."),
            Self::Protocol => ("protocol_failed", "The database protocol exchange failed. Check driver/server compatibility and connection health."),
            Self::Configuration => ("configuration_invalid", "Database connection configuration was rejected. Check the configured backend and connection options."),
            Self::Database => ("database_failed", "The database reported an error outside the recognized constraint categories. Check schema and database-side diagnostics."),
            Self::Driver => ("driver_failed", "The database driver could not complete the operation. Check the operation stage and driver diagnostics."),
        }
    }
}

impl ProductOSStoreError {
    /// Maximum number of primary transaction wrappers inspected for diagnostics.
    pub const MAX_DIAGNOSTIC_CAUSE_DEPTH: u64 = 4;

    /// Returns the observed primary cause depth and whether deeper causes were omitted.
    pub fn diagnostic_cause_depth(&self) -> (u64, bool) {
        let (_, depth, truncated) = self.diagnostic_primary();
        (depth, truncated)
    }

    fn diagnostic_primary(&self) -> (&Self, u64, bool) {
        let mut current = self;
        let mut depth = 0;
        while let Self::TransactionError { primary, .. }
        | Self::TransactionCommitError { primary, .. }
        | Self::BatchError { primary, .. } = current
        {
            if depth == Self::MAX_DIAGNOSTIC_CAUSE_DEPTH {
                return (current, depth, true);
            }
            depth += 1;
            current = primary;
        }
        (current, depth, false)
    }

    /// Return only validated producer metadata from the bounded primary cause.
    pub fn diagnostic_location(&self) -> Option<product_os_log_trace::CodeLocation> {
        let (primary, _, truncated) = self.diagnostic_primary();
        if truncated {
            return None;
        }
        match primary {
            Self::BackendError { location, .. } => *location,
            _ => None,
        }
    }

    /// Stable reason and reviewed explanation without keys, SQL, or driver payloads.
    pub fn diagnostic_detail(&self) -> (&'static str, &'static str) {
        let (primary, _, truncated) = self.diagnostic_primary();
        if truncated {
            return ("cause_depth_exceeded", "The transaction cause chain exceeds the diagnostic depth limit. Inspect the transaction boundary and database state before retrying.");
        }
        match primary {
            Self::BackendError { kind, .. } => kind.diagnostic_detail(),
            Self::TransactionError { .. } | Self::TransactionCommitError { .. }
            | Self::BatchError { .. } => unreachable!("bounded primary cause"),
            Self::ConnectionError(_) => ("connection", "The storage connection could not be established or used. Check initialization, credentials, TLS, and backend availability."),
            Self::QueryError(_) => ("query", "The storage query failed. Check query construction, schema compatibility, and backend diagnostics."),
            Self::WriteError(_) => ("write", "The storage write failed. Check transaction state, constraints, and available storage."),
            Self::ReadError(_) => ("read", "The storage read failed. Check backend availability and value decoding."),
            Self::DeleteError(_) => ("delete", "The storage deletion failed. Check permissions, constraints, and concurrent modifications."),
            Self::UnsupportedFeature(_) => ("unsupported_feature", "The requested store capability is unavailable. Check the selected backend and enabled build features."),
            Self::VectorStoreError(_) => ("vector", "The vector-store operation failed. Check collection configuration and backend availability."),
            Self::KeywordStoreError(_) => ("keyword", "The keyword-index operation failed. Check index availability and persistence state."),
            Self::EmbedderMismatch { .. } => ("embedder_mismatch", "The collection and requested embedder use different model or dimension settings. Use matching settings or rebuild the index."),
        }
    }

    #[cfg(any(
        feature = "key_value_store",
        feature = "queue_store",
        feature = "relational_store"
    ))]
    pub(crate) fn is_rejection(&self) -> bool {
        let mut current = self;
        for _ in 0..Self::MAX_DIAGNOSTIC_CAUSE_DEPTH {
            match current {
                Self::TransactionError {
                    primary,
                    rollback: None,
                    ..
                } => current = primary,
                Self::TransactionError { .. }
                | Self::TransactionCommitError { .. }
                | Self::BatchError { .. } => return false,
                _ => break,
            }
        }
        match current {
            Self::BackendError { kind, .. } => matches!(
                kind,
                StoreFailureKind::TableMissing
                    | StoreFailureKind::ValueMissing
                    | StoreFailureKind::ValueTooLarge
                    | StoreFailureKind::InvalidPattern
                    | StoreFailureKind::NotFound
                    | StoreFailureKind::UniqueConstraint
                    | StoreFailureKind::ForeignKeyConstraint
                    | StoreFailureKind::NotNullConstraint
                    | StoreFailureKind::CheckConstraint
            ),
            Self::UnsupportedFeature(_) | Self::EmbedderMismatch { .. } => true,
            _ => false,
        }
    }

    #[cfg(any(
        feature = "key_value_store",
        feature = "queue_store",
        feature = "relational_store"
    ))]
    pub(crate) fn diagnostic_stage(&self) -> &'static str {
        let (primary, _, truncated) = self.diagnostic_primary();
        if truncated {
            return "transaction_cause";
        }
        match primary {
            Self::BackendError { stage, .. } => stage,
            _ => "store_operation",
        }
    }

    #[cfg(any(
        feature = "key_value_store",
        feature = "queue_store",
        feature = "relational_store"
    ))]
    pub(crate) fn is_empty_outcome(&self) -> bool {
        matches!(
            self,
            Self::BackendError {
                kind: StoreFailureKind::QueueEmpty,
                ..
            }
        )
    }

    /// Constructs a reviewed category/stage while preserving caller-facing detail separately.
    #[cfg(any(
        feature = "redis",
        feature = "memory_key_value_store",
        feature = "file_key_value_store",
        feature = "memory_queue_store",
        feature = "file_queue_store"
    ))]
    #[track_caller]
    pub(crate) fn backend_failure(
        kind: StoreFailureKind,
        stage: &'static str,
        message: String,
    ) -> Self {
        Self::BackendError {
            kind,
            stage,
            message,
            location: store_caller_location(),
        }
    }

    #[cfg(any(
        feature = "memory_key_value_store",
        feature = "file_key_value_store",
        feature = "memory_queue_store",
        feature = "file_queue_store"
    ))]
    #[track_caller]
    pub(crate) fn from_redb(error: impl Into<redb::Error>, stage: &'static str) -> Self {
        let error = error.into();
        let kind = match &error {
            redb::Error::DatabaseAlreadyOpen | redb::Error::TableAlreadyOpen(..) => {
                StoreFailureKind::DatabaseLocked
            }
            redb::Error::Corrupted(_) => StoreFailureKind::Corrupted,
            redb::Error::UpgradeRequired(_) => StoreFailureKind::UpgradeRequired,
            redb::Error::ValueTooLarge(_) => StoreFailureKind::ValueTooLarge,
            redb::Error::TableDoesNotExist(_) => StoreFailureKind::TableMissing,
            redb::Error::TableTypeMismatch { .. }
            | redb::Error::TableIsMultimap(_)
            | redb::Error::TableIsNotMultimap(_)
            | redb::Error::TypeDefinitionChanged { .. } => StoreFailureKind::TypeMismatch,
            redb::Error::LockPoisoned(_) => StoreFailureKind::LockPoisoned,
            redb::Error::Io(error) => match error.kind() {
                std::io::ErrorKind::NotFound => StoreFailureKind::PathMissing,
                std::io::ErrorKind::PermissionDenied => StoreFailureKind::PermissionDenied,
                std::io::ErrorKind::TimedOut => StoreFailureKind::Timeout,
                std::io::ErrorKind::ConnectionRefused => StoreFailureKind::ConnectionRefused,
                _ => StoreFailureKind::Io,
            },
            redb::Error::PreviousIo => StoreFailureKind::Io,
            _ => StoreFailureKind::Driver,
        };
        Self::backend_failure(kind, stage, error.to_string())
    }

    #[cfg(feature = "redis")]
    #[track_caller]
    pub(crate) fn from_redis(error: redis::RedisError, stage: &'static str) -> Self {
        use redis::{ErrorKind, ServerErrorKind};
        let kind = if matches!(error.code(), Some("WRONGPASS" | "NOAUTH")) {
            // RESP3 HELLO authentication can return an extension error.
            // Classify the server's protocol code without inspecting its text.
            StoreFailureKind::Authentication
        } else if error.is_timeout() {
            StoreFailureKind::Timeout
        } else if error.is_connection_refusal() {
            StoreFailureKind::ConnectionRefused
        } else if error.is_connection_dropped() {
            StoreFailureKind::ConnectionDropped
        } else {
            match error.kind() {
                ErrorKind::AuthenticationFailed => StoreFailureKind::Authentication,
                ErrorKind::UnexpectedReturnType | ErrorKind::Parse => StoreFailureKind::Decode,
                ErrorKind::InvalidClientConfig
                | ErrorKind::EmptySentinelList
                | ErrorKind::RESP3NotSupported => StoreFailureKind::Configuration,
                ErrorKind::MasterNameNotFoundBySentinel
                | ErrorKind::NoValidReplicasFoundBySentinel
                | ErrorKind::ClusterConnectionNotFound => StoreFailureKind::ClusterUnavailable,
                ErrorKind::Io => StoreFailureKind::Io,
                ErrorKind::Server(kind) => match kind {
                    ServerErrorKind::NoPerm => StoreFailureKind::PermissionDenied,
                    ServerErrorKind::BusyLoading | ServerErrorKind::TryAgain => {
                        StoreFailureKind::ServerBusy
                    }
                    ServerErrorKind::ClusterDown | ServerErrorKind::MasterDown => {
                        StoreFailureKind::ClusterUnavailable
                    }
                    ServerErrorKind::ReadOnly => StoreFailureKind::ReadOnly,
                    ServerErrorKind::Moved | ServerErrorKind::Ask => {
                        StoreFailureKind::TopologyChanged
                    }
                    ServerErrorKind::CrossSlot => StoreFailureKind::Configuration,
                    ServerErrorKind::ExecAbort => StoreFailureKind::TransactionAborted,
                    ServerErrorKind::NoScript => StoreFailureKind::ScriptMissing,
                    _ => StoreFailureKind::Database,
                },
                _ => StoreFailureKind::Driver,
            }
        };
        Self::backend_failure(kind, stage, error.to_string())
    }

    #[cfg(feature = "redis")]
    pub(crate) fn decode_redis_value(value: redis::Value, queue: bool) -> Result<String, Self> {
        match value {
            redis::Value::Nil => Err(Self::backend_failure(
                if queue {
                    StoreFailureKind::QueueEmpty
                } else {
                    StoreFailureKind::ValueMissing
                },
                "value_read",
                "No stored value".into(),
            )),
            redis::Value::Int(value) => Ok(value.to_string()),
            redis::Value::SimpleString(value) => Ok(value),
            redis::Value::BulkString(value) => String::from_utf8(value).map_err(|error| {
                Self::backend_failure(StoreFailureKind::Decode, "value_decode", error.to_string())
            }),
            redis::Value::Okay => Ok("true".into()),
            _ => Err(Self::backend_failure(
                StoreFailureKind::Decode,
                "value_decode",
                "Unexpected Redis value type".into(),
            )),
        }
    }

    #[cfg(feature = "sql_relational_store")]
    #[track_caller]
    pub(crate) fn from_sqlx(error: sqlx::Error) -> Self {
        Self::from_sqlx_at(error, "sql_operation")
    }

    #[cfg(any(feature = "sql_relational_store", feature = "pgvector_vector_store"))]
    #[track_caller]
    pub(crate) fn from_sqlx_at(error: sqlx::Error, stage: &'static str) -> Self {
        use sqlx::error::ErrorKind;
        let kind = match &error {
            sqlx::Error::PoolTimedOut => StoreFailureKind::PoolTimeout,
            sqlx::Error::PoolClosed => StoreFailureKind::PoolClosed,
            sqlx::Error::RowNotFound => StoreFailureKind::NotFound,
            sqlx::Error::ColumnNotFound(_)
            | sqlx::Error::ColumnIndexOutOfBounds { .. }
            | sqlx::Error::ColumnDecode { .. }
            | sqlx::Error::Decode(_) => StoreFailureKind::Decode,
            sqlx::Error::Configuration(_) => StoreFailureKind::Configuration,
            sqlx::Error::Tls(_) => StoreFailureKind::Tls,
            sqlx::Error::Protocol(_) => StoreFailureKind::Protocol,
            sqlx::Error::Io(error) => match error.kind() {
                std::io::ErrorKind::PermissionDenied => StoreFailureKind::PermissionDenied,
                std::io::ErrorKind::TimedOut => StoreFailureKind::Timeout,
                std::io::ErrorKind::ConnectionRefused => StoreFailureKind::ConnectionRefused,
                _ => StoreFailureKind::Io,
            },
            sqlx::Error::Database(error) => match error.kind() {
                ErrorKind::UniqueViolation => StoreFailureKind::UniqueConstraint,
                ErrorKind::ForeignKeyViolation => StoreFailureKind::ForeignKeyConstraint,
                ErrorKind::NotNullViolation => StoreFailureKind::NotNullConstraint,
                ErrorKind::CheckViolation => StoreFailureKind::CheckConstraint,
                _ => StoreFailureKind::Database,
            },
            _ => StoreFailureKind::Driver,
        };
        Self::BackendError {
            kind,
            stage,
            message: error.to_string(),
            location: store_caller_location(),
        }
    }
}

#[cfg(any(
    feature = "redis",
    feature = "memory_key_value_store",
    feature = "file_key_value_store",
    feature = "memory_queue_store",
    feature = "file_queue_store",
    feature = "sql_relational_store",
    feature = "pgvector_vector_store"
))]
#[track_caller]
fn store_caller_location() -> Option<product_os_log_trace::CodeLocation> {
    let caller = std::panic::Location::caller();
    product_os_log_trace::CodeLocation::from_compiler_location(
        "product-os-store",
        env!("CARGO_MANIFEST_DIR"),
        caller.file(),
        caller.line(),
        caller.column(),
    )
    .ok()
}

#[cfg(all(test, feature = "sqlite_relational_store"))]
mod tests {
    use super::*;
    use crate::{ProductOSRelationalStore, RelationalKind, RelationalStore};
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(&'static str, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_string(),
                        FieldValue::Explanation(value) => value.as_str().to_string(),
                        FieldValue::DurationMs(value) => value.to_string(),
                        FieldValue::Count(value) => value.to_string(),
                        FieldValue::Bool(value) => value.to_string(),
                        FieldValue::CodeLocation(value) => {
                            format!("{}:{}", value.component(), value.path())
                        }
                        _ => panic!("unexpected store field"),
                    };
                    (field.key, value)
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }

    #[test]
    fn policies_cover_all_storage_details() {
        use product_os_log_trace::tracing::{
            product_os_server_default_policy, product_os_store_default_policy,
            validate_policy_coverage,
        };
        for descriptor in crate::events::ALL {
            assert_eq!(
                validate_policy_coverage(
                    descriptor,
                    product_os_store_default_policy(descriptor.code.as_str()),
                    &[]
                ),
                Ok(())
            );
            assert_eq!(
                validate_policy_coverage(
                    descriptor,
                    product_os_server_default_policy(descriptor.code.as_str()),
                    &[]
                ),
                Ok(())
            );
        }
    }

    #[test]
    fn typed_pool_io_and_secondary_failures_do_not_export_payloads() {
        for (error, reason) in [
            (sqlx::Error::PoolTimedOut, "pool_timeout"),
            (sqlx::Error::PoolClosed, "pool_closed"),
            (sqlx::Error::RowNotFound, "row_not_found"),
            (
                sqlx::Error::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "PRIVATE_IO",
                )),
                "permission_denied",
            ),
            (
                sqlx::Error::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "PRIVATE_IO",
                )),
                "io_timeout",
            ),
        ] {
            assert_eq!(
                ProductOSStoreError::from_sqlx(error).diagnostic_detail().0,
                reason
            );
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let error = ProductOSStoreError::TransactionError {
            primary: Box::new(ProductOSStoreError::BackendError {
                kind: StoreFailureKind::UniqueConstraint,
                stage: "transaction_execute",
                message: "PRIVATE_SQL".into(),
                location: None,
            }),
            rollback: Some(Box::new(ProductOSStoreError::from_sqlx_at(
                sqlx::Error::PoolClosed,
                "transaction_rollback",
            ))),
            progress: None,
        };
        crate::emit_store_operation::<()>(&trace, "sqlite", "transaction", &Err(error), 12);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows[0].0, "product_os.store.operation.failed");
        let fields = &rows[0].1;
        assert!(fields.contains(&("reason", "unique_constraint".into())));
        assert!(fields.contains(&("rollback_reason", "pool_closed".into())));
        assert!(fields.contains(&("rollback_outcome", "failed".into())));
        assert!(fields.contains(&("cause_depth", "1".into())));
        assert!(fields.contains(&("cause_truncated", "false".into())));
        assert!(fields
            .iter()
            .any(|(key, value)| *key == "rollback_explanation" && !value.is_empty()));
        assert!(!format!("{rows:?}").contains("PRIVATE_SQL"));
    }

    #[test]
    fn unconfirmed_commit_reports_durable_state_guidance() {
        let capture = Box::leak(Box::new(Capture::default()));
        let error = ProductOSStoreError::TransactionCommitError {
            primary: Box::new(ProductOSStoreError::from_sqlx_at(
                sqlx::Error::Io(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "PRIVATE_DRIVER_DETAIL",
                )),
                "transaction_commit",
            )),
            progress: crate::TransactionProgress {
                statements_completed: 1,
                rows_affected: 1,
            },
        };
        crate::emit_store_operation::<()>(
            &LogTrace::from_static(capture),
            "postgres",
            "transaction",
            &Err(error),
            0,
        );
        let rows = capture.0.lock().unwrap();
        let fields = &rows[0].1;
        assert!(fields.contains(&("stage", "transaction_commit".into())));
        assert!(fields.contains(&("statements_completed", "1".into())));
        assert!(fields.iter().any(|(key, value)| *key == "explanation"
            && value.contains("Check durable state before retrying")
            && value.contains("may not be committed")));
        assert!(!fields.iter().any(|(key, _)| *key == "rollback_outcome"));
        assert!(!format!("{rows:?}").contains("PRIVATE_DRIVER_DETAIL"));
    }

    #[test]
    fn transaction_cause_inspection_is_bounded() {
        let mut error = ProductOSStoreError::BackendError {
            kind: StoreFailureKind::UniqueConstraint,
            stage: "transaction_execute",
            message: "PRIVATE_SQL".into(),
            location: None,
        };
        for _ in 0..=ProductOSStoreError::MAX_DIAGNOSTIC_CAUSE_DEPTH {
            error = ProductOSStoreError::TransactionError {
                primary: Box::new(error),
                rollback: None,
                progress: None,
            };
        }
        assert_eq!(error.diagnostic_cause_depth(), (4, true));
        assert_eq!(error.diagnostic_detail().0, "cause_depth_exceeded");
        assert_eq!(error.diagnostic_stage(), "transaction_cause");
        assert!(!error.is_rejection());
        let capture = Box::leak(Box::new(Capture::default()));
        crate::emit_store_operation::<()>(
            &LogTrace::from_static(capture),
            "sqlite",
            "transaction",
            &Err(error),
            0,
        );
        let rows = capture.0.lock().unwrap();
        assert!(rows[0].1.contains(&("cause_truncated", "true".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_SQL"));
    }

    #[tokio::test]
    async fn sqlite_constraints_and_successful_rollback_reach_the_hook() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            host: String::new(),
            port: 0,
            secure: false,
            db_name: file.path().to_string_lossy().into_owned(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let capture = Box::leak(Box::new(Capture::default()));
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.set_log_trace(LogTrace::from_static(capture));
        store.connect().await.unwrap();
        store.execute_raw("CREATE TABLE private_fixture (id INTEGER PRIMARY KEY, value TEXT NOT NULL, amount INTEGER CHECK(amount > 0))").await.unwrap();
        store
            .execute_raw("INSERT INTO private_fixture VALUES (1, 'PRIVATE_VALUE', 1)")
            .await
            .unwrap();
        let failed = store
            .transaction_raw(&[
                "INSERT INTO private_fixture VALUES (2, 'PRIVATE_VALUE', 1)".into(),
                "INSERT INTO private_fixture VALUES (1, 'PRIVATE_VALUE', 1)".into(),
            ])
            .await;
        assert_eq!(
            failed.err().unwrap().diagnostic_detail().0,
            "unique_constraint"
        );
        assert!(store
            .get_raw("SELECT id FROM private_fixture WHERE id = 2")
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            store
                .execute_raw("INSERT INTO private_fixture VALUES (3, NULL, 1)")
                .await
                .err()
                .unwrap()
                .diagnostic_detail()
                .0,
            "not_null_constraint"
        );
        assert_eq!(
            store
                .execute_raw("INSERT INTO private_fixture VALUES (3, 'PRIVATE_VALUE', 0)")
                .await
                .err()
                .unwrap()
                .diagnostic_detail()
                .0,
            "check_constraint"
        );
        let rows = capture.0.lock().unwrap();
        assert!(rows.iter().any(|(_, fields)| fields
            .contains(&("rollback_outcome", "succeeded".into()))
            && fields.contains(&("stage", "transaction_execute".into()))));
        assert!(rows.iter().any(
            |(code, fields)| code == "product_os.store.operation.rejected"
                && fields.contains(&("reason", "unique_constraint".into()))
        ));
        assert!(!format!("{rows:?}").contains("PRIVATE_VALUE"));
        assert!(!format!("{rows:?}").contains("private_fixture"));
        assert!(!format!("{rows:?}").contains(&file.path().to_string_lossy().to_string()));
    }
}

#[cfg(all(
    test,
    feature = "memory_key_value_store",
    feature = "file_key_value_store"
))]
mod redb_tests {
    use super::ProductOSStoreError;
    use crate::{KeyValueKind, KeyValueStore, ProductOSKeyValueStore};
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<Vec<(String, String)>>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            self.0.lock().unwrap().push(
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(value) => value.into(),
                                FieldValue::Explanation(value) => value.as_str().into(),
                                FieldValue::DurationMs(value) => value.to_string(),
                                FieldValue::Count(value) => value.to_string(),
                                FieldValue::CodeLocation(value) => {
                                    format!("{}:{}", value.component(), value.path())
                                }
                                _ => panic!("unexpected store field"),
                            },
                        )
                    })
                    .collect(),
            );
            Ok(())
        }
    }
    fn config(kind: KeyValueKind, db_name: Option<String>) -> KeyValueStore {
        KeyValueStore {
            enabled: true,
            kind,
            host: String::new(),
            port: 0,
            secure: false,
            db_number: 0,
            db_name,
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
        }
    }

    #[test]
    fn successful_calls_explain_operation_and_actual_backend_scope() {
        let directory = tempfile::tempdir().unwrap();
        for (kind, db, scope) in [
            (KeyValueKind::Sink, None, "none"),
            (KeyValueKind::Memory, None, "volatile"),
            (
                KeyValueKind::File,
                Some(
                    directory
                        .path()
                        .join("PRIVATE_DATABASE")
                        .to_string_lossy()
                        .into_owned(),
                ),
                "local_file",
            ),
        ] {
            let capture = Box::leak(Box::new(Capture::default()));
            let mut store = ProductOSKeyValueStore::try_new(&config(kind, db)).unwrap();
            store.set_log_trace(LogTrace::from_static(capture));
            store.connect().unwrap();
            store.set_group("PRIVATE_GROUP");
            store.group_set("PRIVATE_KEY", "PRIVATE_VALUE").unwrap();
            let value = store.group_get("PRIVATE_KEY").unwrap();
            if scope != "none" {
                assert_eq!(value, "PRIVATE_VALUE");
            }
            store.group_remove("PRIVATE_KEY").unwrap();
            store.disconnect().unwrap();
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 5);
            for (fields, reason) in rows.iter().zip([
                "connect_returned",
                "write_returned",
                "read_returned",
                "delete_returned",
                "disconnect_returned",
            ]) {
                assert!(fields.contains(&("reason".into(), reason.into())));
                assert!(fields.contains(&("stage".into(), "backend_returned".into())));
                assert!(fields.contains(&("backend_scope".into(), scope.into())));
                assert!(fields
                    .iter()
                    .any(|(key, value)| key == "explanation" && !value.is_empty()));
                let explanation = &fields
                    .iter()
                    .find(|(key, _)| key == "backend_explanation")
                    .unwrap()
                    .1;
                if scope == "none" {
                    assert!(explanation.contains("does not retain data"));
                }
            }
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
        for descriptor in crate::events::ALL {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                product_os_log_trace::tracing::product_os_store_default_policy(
                    descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
        }
    }

    #[test]
    fn memory_and_file_key_value_errors_keep_causes_and_exclude_data() {
        let directory = tempfile::tempdir().unwrap();
        for (kind, db) in [
            (KeyValueKind::Memory, None),
            (
                KeyValueKind::File,
                Some(
                    directory
                        .path()
                        .join("PRIVATE_DATABASE")
                        .to_string_lossy()
                        .into_owned(),
                ),
            ),
        ] {
            let capture = Box::leak(Box::new(Capture::default()));
            let mut store = ProductOSKeyValueStore::try_new(&config(kind, db)).unwrap();
            store.set_log_trace(LogTrace::from_static(capture));
            assert_eq!(
                store
                    .group_specific_get("PRIVATE_KEY", "PRIVATE_GROUP")
                    .unwrap_err()
                    .diagnostic_detail()
                    .0,
                "store_not_connected"
            );
            store.connect().unwrap();
            assert_eq!(
                store
                    .group_specific_get("PRIVATE_KEY", "PRIVATE_GROUP")
                    .unwrap_err()
                    .diagnostic_detail()
                    .0,
                "table_missing"
            );
            store
                .group_specific_set("PRIVATE_KEY", "PRIVATE_VALUE", "PRIVATE_GROUP")
                .unwrap();
            assert_eq!(
                store
                    .group_specific_get("PRIVATE_ABSENT", "PRIVATE_GROUP")
                    .unwrap_err()
                    .diagnostic_detail()
                    .0,
                "value_missing"
            );
            assert_eq!(
                store
                    .group_specific_find(Some("[PRIVATE_PATTERN"), "PRIVATE_GROUP")
                    .unwrap_err()
                    .diagnostic_detail()
                    .0,
                "invalid_search_pattern"
            );
            let rows = capture.0.lock().unwrap();
            for reason in [
                "store_not_connected",
                "table_missing",
                "value_missing",
                "invalid_search_pattern",
            ] {
                assert!(rows
                    .iter()
                    .any(|fields| fields.contains(&("reason".into(), reason.into()))));
            }
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
    }

    #[test]
    fn file_open_failure_identifies_missing_parent_without_path_disclosure() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory
            .path()
            .join("PRIVATE_MISSING_PARENT")
            .join("database");
        let capture = Box::leak(Box::new(Capture::default()));
        let mut store = ProductOSKeyValueStore::try_new(&config(
            KeyValueKind::File,
            Some(db.to_string_lossy().into_owned()),
        ))
        .unwrap();
        store.set_log_trace(LogTrace::from_static(capture));
        assert_eq!(
            store.connect().unwrap_err().diagnostic_detail().0,
            "storage_path_missing"
        );
        let rows = capture.0.lock().unwrap();
        assert!(rows[0].contains(&("stage".into(), "file_open".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_MISSING_PARENT"));
    }
    #[test]
    fn redb_causes_are_classified_without_exporting_engine_messages() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for (error, reason) in [
            (
                redb::Error::Corrupted("PRIVATE_ENGINE_DETAIL".into()),
                "storage_corrupted",
            ),
            (redb::Error::DatabaseAlreadyOpen, "database_locked"),
            (redb::Error::ValueTooLarge(123), "value_too_large"),
            (redb::Error::UpgradeRequired(1), "storage_upgrade_required"),
        ] {
            let error = ProductOSStoreError::from_redb(error, "transaction_commit");
            assert_eq!(error.diagnostic_detail().0, reason);
            crate::emit_store_operation::<()>(&trace, "file", "write", &Err(error), 1);
        }
        assert!(!format!("{:?}", capture.0.lock().unwrap()).contains("PRIVATE_ENGINE_DETAIL"));
    }

    #[cfg(all(feature = "memory_queue_store", feature = "file_queue_store"))]
    #[test]
    fn queue_access_and_missing_metadata_have_safe_causes() {
        use crate::{ProductOSQueueStore, QueueKind, QueueStore};
        let directory = tempfile::tempdir().unwrap();
        for (kind, db_name) in [
            (QueueKind::Memory, None),
            (
                QueueKind::File,
                Some(
                    directory
                        .path()
                        .join("PRIVATE_QUEUE_DATABASE")
                        .to_string_lossy()
                        .into_owned(),
                ),
            ),
        ] {
            let capture = Box::leak(Box::new(Capture::default()));
            let config = QueueStore {
                enabled: true,
                kind,
                host: String::new(),
                port: 0,
                secure: false,
                db_number: 0,
                db_name,
                username: None,
                password: None,
                pool_size: 1,
                default_limit: 100,
                default_offset: 0,
                prefix: None,
            };
            let mut store = ProductOSQueueStore::try_new(&config).unwrap();
            store.set_log_trace(LogTrace::from_static(capture));
            assert_eq!(
                store
                    .queue_specific_pop("PRIVATE_QUEUE")
                    .unwrap_err()
                    .diagnostic_detail()
                    .0,
                "store_not_connected"
            );
            store.connect().unwrap();
            assert_eq!(
                store
                    .queue_specific_pop("PRIVATE_QUEUE")
                    .unwrap_err()
                    .diagnostic_detail()
                    .0,
                "queue_empty"
            );
            let rows = capture.0.lock().unwrap();
            assert!(rows
                .iter()
                .any(|fields| fields.contains(&("reason".into(), "queue_empty".into()))));
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
    }
}

#[cfg(all(test, feature = "redis_key_value_store", feature = "redis_queue_store"))]
mod redis_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::Mutex;
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.into(),
                        match field.value {
                            FieldValue::Code(value) => value.into(),
                            FieldValue::Explanation(value) => value.as_str().into(),
                            FieldValue::DurationMs(value) => value.to_string(),
                            FieldValue::Count(value) => value.to_string(),
                            FieldValue::CodeLocation(value) => {
                                format!("{}:{}", value.component(), value.path())
                            }
                            _ => panic!("unexpected storage field"),
                        },
                    )
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }

    #[test]
    fn redis_client_and_server_causes_remain_typed_and_private() {
        use redis::{ErrorKind, ServerErrorKind};
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for (kind, reason) in [
            (ErrorKind::AuthenticationFailed, "authentication_failed"),
            (ErrorKind::UnexpectedReturnType, "decode_failed"),
            (ErrorKind::InvalidClientConfig, "configuration_invalid"),
            (
                ErrorKind::Server(ServerErrorKind::NoPerm),
                "permission_denied",
            ),
            (
                ErrorKind::Server(ServerErrorKind::BusyLoading),
                "server_busy",
            ),
            (
                ErrorKind::Server(ServerErrorKind::ReadOnly),
                "read_only_server",
            ),
            (
                ErrorKind::Server(ServerErrorKind::Moved),
                "topology_changed",
            ),
            (
                ErrorKind::Server(ServerErrorKind::ClusterDown),
                "cluster_unavailable",
            ),
            (
                ErrorKind::Server(ServerErrorKind::ExecAbort),
                "transaction_aborted",
            ),
            (
                ErrorKind::Server(ServerErrorKind::NoScript),
                "script_missing",
            ),
        ] {
            let error = ProductOSStoreError::from_redis(
                redis::RedisError::from((kind, "PRIVATE_SERVER_DETAIL")),
                "redis_command",
            );
            assert_eq!(error.diagnostic_detail().0, reason);
            crate::emit_store_operation::<()>(&trace, "redis", "read", &Err(error), 1);
        }
        for (kind, reason) in [
            (std::io::ErrorKind::TimedOut, "io_timeout"),
            (std::io::ErrorKind::ConnectionRefused, "connection_refused"),
            (std::io::ErrorKind::UnexpectedEof, "connection_dropped"),
        ] {
            let error = ProductOSStoreError::from_redis(
                std::io::Error::new(kind, "PRIVATE_IO_DETAIL").into(),
                "connect",
            );
            assert_eq!(error.diagnostic_detail().0, reason);
        }
        assert!(!format!("{:?}", capture.0.lock().unwrap()).contains("PRIVATE_"));
    }

    #[test]
    fn nil_queue_and_malformed_values_have_distinct_outcomes() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let empty = ProductOSStoreError::decode_redis_value(redis::Value::Nil, true);
        assert_eq!(
            empty.as_ref().unwrap_err().diagnostic_detail().0,
            "queue_empty"
        );
        crate::emit_store_operation(&trace, "redis", "queue_pop", &empty, 0);
        let missing = ProductOSStoreError::decode_redis_value(redis::Value::Nil, false);
        assert_eq!(
            missing.as_ref().unwrap_err().diagnostic_detail().0,
            "value_missing"
        );
        crate::emit_store_operation(&trace, "redis", "group_get", &missing, 0);
        let malformed =
            ProductOSStoreError::decode_redis_value(redis::Value::BulkString(vec![0xff]), false);
        assert_eq!(
            malformed.as_ref().unwrap_err().diagnostic_detail().0,
            "decode_failed"
        );
        crate::emit_store_operation(&trace, "redis", "group_get", &malformed, 0);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows[0].0, "product_os.store.operation.empty");
        assert_eq!(rows[1].0, "product_os.store.operation.rejected");
        assert_eq!(rows[2].0, "product_os.store.operation.failed");
        for (code, _) in rows.iter() {
            assert!(crate::events::ALL
                .iter()
                .any(|descriptor| descriptor.code.as_str() == code));
        }
        use product_os_log_trace::tracing::{
            product_os_store_default_policy, validate_policy_coverage, EventLevel,
        };
        assert_eq!(
            product_os_store_default_policy(&rows[0].0).unwrap().level,
            EventLevel::Debug
        );
        for descriptor in crate::events::ALL {
            assert_eq!(
                validate_policy_coverage(
                    descriptor,
                    product_os_store_default_policy(descriptor.code.as_str()),
                    &[]
                ),
                Ok(())
            );
        }
    }

    #[test]
    fn unified_redis_constructors_reject_invalid_configuration_without_panicking() {
        let kv = crate::KeyValueStore {
            enabled: true,
            kind: crate::KeyValueKind::Redis,
            host: String::new(),
            port: 0,
            secure: true,
            db_number: 0,
            db_name: None,
            username: Some("PRIVATE_USER".into()),
            password: Some("PRIVATE_SECRET".into()),
            pool_size: 0,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
        };
        let error = crate::ProductOSKeyValueStore::try_new(&kv).err().unwrap();
        assert_eq!(error.diagnostic_detail().0, "configuration_invalid");
        assert_eq!(error.diagnostic_stage(), "client_build");
        let queue = crate::QueueStore {
            enabled: true,
            kind: crate::QueueKind::Redis,
            host: kv.host,
            port: kv.port,
            secure: kv.secure,
            db_number: kv.db_number,
            db_name: None,
            username: kv.username,
            password: kv.password,
            pool_size: 0,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
        };
        assert_eq!(
            crate::ProductOSQueueStore::try_new(&queue)
                .err()
                .unwrap()
                .diagnostic_detail()
                .0,
            "configuration_invalid"
        );
        assert!(!error.to_string().contains("PRIVATE_"));
    }
}
