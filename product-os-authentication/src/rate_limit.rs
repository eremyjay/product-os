//! Shared, atomic rate-limit counters stored in the application's configured
//! relational backend.

use chrono::Utc;
use product_os_store::{
    Action, Expression, Fields, ProductOSRelationalObject, ProductOSRelationalStore,
    ProductOSStoreError, Target, Value,
};
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicI64, Ordering};

#[derive(ProductOSRelational)]
#[do_not_pluralize]
pub(crate) struct ProductOSAuthRateLimit {
    #[primary_key]
    scope_key: String,
    window_started_at: i64,
    window_expires_at: i64,
    count: i64,
}

impl Default for ProductOSAuthRateLimit {
    fn default() -> Self {
        Self {
            scope_key: String::new(),
            window_started_at: 0,
            window_expires_at: 0,
            count: 0,
        }
    }
}

/// Creates the shared limiter table in the already-connected configured store.
pub(crate) async fn setup_rate_limit_store(
    store: &ProductOSRelationalStore,
) -> Result<(), ProductOSStoreError> {
    store
        .create(&ProductOSAuthRateLimit::default().relational_create(
            None,
            Some(vec![Action::DoNothingIfExists]),
            None,
        ))
        .await?;
    Ok(())
}

/// Atomically consumes one attempt from a hashed, domain-separated scope.
/// Compare-and-set updates keep counters correct when requests hit separate
/// application instances at the same time.
pub(crate) async fn allow_attempt(
    store: &ProductOSRelationalStore,
    last_expiry_sweep_at: &AtomicI64,
    scope: &str,
    limit: u16,
    window_seconds: u64,
) -> Result<bool, ProductOSStoreError> {
    let key = rate_limit_key(scope);
    let window_seconds = i64::try_from(window_seconds).unwrap_or(i64::MAX);
    let sweep_now = Utc::now().timestamp();
    let previous_sweep = last_expiry_sweep_at.load(Ordering::Relaxed);
    if sweep_now.saturating_sub(previous_sweep) >= 60
        && last_expiry_sweep_at
            .compare_exchange(
                previous_sweep,
                sweep_now,
                Ordering::Relaxed,
                Ordering::Relaxed,
            )
            .is_ok()
    {
        store
            .delete(&ProductOSAuthRateLimit::relational_delete(
                Expression::LessThanEqualTo("window_expires_at".into(), sweep_now.to_string()),
                None,
            ))
            .await?;
    }

    // Expired entries are swept at most once per minute per service instance;
    // random account identifiers therefore do not leave permanent rows, while
    // requests avoid a full-table delete on every authentication attempt.
    for _ in 0..16 {
        let now = Utc::now().timestamp();
        let query = ProductOSAuthRateLimit::relational_query_basic(
            Fields::All,
            Some(Expression::EqualTo("scope_key".into(), key.clone())),
        );
        let current = store.get_one::<ProductOSAuthRateLimit>(&query).await?;

        let Some(current) = current else {
            let row = ProductOSAuthRateLimit {
                scope_key: key.clone(),
                window_started_at: now,
                window_expires_at: now.saturating_add(window_seconds),
                count: 1,
            };
            let result = store
                .upsert(&row.relational_upsert(
                    Target::Column("scope_key".into()),
                    Action::DoNothingIfExists,
                ))
                .await?;
            if result.rows_affected == 1 {
                return Ok(true);
            }
            // A concurrent insert won the unique-key race; read and CAS it.
            continue;
        };

        if current.count < 0 || current.window_expires_at < current.window_started_at {
            return Err(ProductOSStoreError::ReadError(
                "invalid authentication rate-limit row".into(),
            ));
        }

        // A shorter configured window also applies to counters created under
        // an earlier policy, without discarding the current attempt.
        let effective_expires_at = current
            .window_expires_at
            .min(current.window_started_at.saturating_add(window_seconds));
        let expired = effective_expires_at <= now;
        if !expired && current.count >= i64::from(limit) {
            return Ok(false);
        }

        let (started_at, expires_at, count) = if expired {
            (now, now.saturating_add(window_seconds), 1)
        } else {
            (
                current.window_started_at,
                current.window_expires_at,
                current.count.saturating_add(1),
            )
        };
        let conditions = Expression::And4(
            Box::new(Expression::EqualTo("scope_key".into(), key.clone())),
            Box::new(Expression::EqualTo(
                "window_started_at".into(),
                current.window_started_at.to_string(),
            )),
            Box::new(Expression::EqualTo(
                "window_expires_at".into(),
                current.window_expires_at.to_string(),
            )),
            Box::new(Expression::EqualTo(
                "count".into(),
                current.count.to_string(),
            )),
        );
        let update = ProductOSAuthRateLimit::relational_update_custom(
            Fields::SpecificString(vec![
                "window_started_at".into(),
                "window_expires_at".into(),
                "count".into(),
            ]),
            vec![
                Value::BigNumber(i128::from(started_at)),
                Value::BigNumber(i128::from(expires_at)),
                Value::BigNumber(i128::from(count)),
            ],
            conditions,
            None,
        );
        if store.update(&update).await?.rows_affected == 1 {
            return Ok(true);
        }
    }

    // Contention that does not settle quickly is treated as a denied attempt.
    Ok(false)
}

fn rate_limit_key(scope: &str) -> String {
    let digest = Sha256::digest(
        [
            b"product-os-auth-rate-limit-v1:".as_slice(),
            scope.as_bytes(),
        ]
        .concat(),
    );
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(encoded, "{byte:02x}");
    }
    encoded
}
