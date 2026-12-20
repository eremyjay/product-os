use std::sync::Arc;

use product_os_store::{
    Action, Expression, Fields, ProductOSRelationalObject, ProductOSRelationalStore,
    ProductOSStoreError,
};

use crate::rate_limit::setup_rate_limit_store;
use crate::user::is_session_token_digest;
use crate::{ProductOSAuthentication, ProductOSUser};

/// Sets up the authentication store database schema.
pub async fn setup_auth_store(
    store: Arc<ProductOSRelationalStore>,
    _scopes: std::collections::BTreeMap<String, String>,
    auth: Arc<ProductOSAuthentication>,
) -> Result<(), ProductOSStoreError> {
    crate::events::observe(auth.log_trace(), "authentication_store_setup", async {
        match store
            .create(&ProductOSUser::default().relational_create(
                None,
                Some(vec![Action::DoNothingIfExists]),
                None,
            ))
            .await
        {
            Ok(_) => (),
            Err(e) => {
                crate::events::emit_store_failed_at(
                    auth.log_trace(),
                    "authentication_store_setup",
                    "account_schema",
                    &e,
                );
                return Err(e);
            }
        }

        setup_rate_limit_store(&store).await.map_err(|error| {
            crate::events::emit_store_failed_at(
                auth.log_trace(),
                "authentication_store_setup",
                "limiter_schema",
                &error,
            );
            error
        })?;

        // Older versions persisted bearer tokens directly in `sessions`. Invalidate
        // those sessions once and remove the reversible credentials from the user
        // rows. Versioned digest entries survive subsequent startups.
        let mut users = store
            .get_all::<ProductOSUser>(&ProductOSUser::relational_query_basic(Fields::All, None))
            .await
            .map_err(|error| {
                crate::events::emit_store_failed_at(
                    auth.log_trace(),
                    "authentication_store_setup",
                    "legacy_session_scan",
                    &error,
                );
                error
            })?;
        for user in &mut users {
            if user
                .sessions
                .iter()
                .any(|session| !is_session_token_digest(session))
            {
                user.sessions.clear();
                let started = std::time::Instant::now();
                let written = store
                    .update(&ProductOSUser::relational_update_custom(
                        Fields::SpecificString(vec!["sessions".into()]),
                        vec![product_os_store::Value::Json(serde_json::json!([]))],
                        Expression::EqualTo("user_id".to_string(), user.user_id.to_string()),
                        None,
                    ))
                    .await
                    .map_err(|error| {
                        crate::events::emit_store_failed_at(
                            auth.log_trace(),
                            "authentication_store_setup",
                            "legacy_session_clear",
                            &error,
                        );
                        error
                    })?;
                crate::events::emit_write_returned(
                    auth.log_trace(),
                    "legacy_session_clear",
                    written.rows_affected,
                    started,
                );
            }
        }

        crate::events::emit_completed(
            auth.log_trace(),
            "authentication_store_setup",
            "schema_setup_returned",
        );
        Ok(())
    })
    .await
}
