//! Relational store setup module
//!
//! Defines the database schema for the content management system,
//! including tables, constraints, and relationships.

use product_os_store::{
    Action, ConstraintAction, ConstraintFunction, ProductOSRelationalObject,
    ProductOSRelationalStore, ProductOSStoreError,
};
use std::sync::Arc;

use crate::{
    ProductOSContentAnalytics, ProductOSContentAsset, ProductOSContentSite,
    ProductOSContentTemplate,
};
use product_os_log_trace::LogTrace;

/// Sets up the content store database schema
///
/// Creates all necessary tables and constraints for the content system:
/// - ProductOSContentSites: Site configuration
/// - ProductOSContentTemplates: Content templates
/// - ProductOSContentAssets: Content assets with foreign keys to sites and templates
/// - ProductOSContentAnalytics: Usage analytics with foreign key to assets
///
/// All foreign keys use `ON DELETE CASCADE` for automatic cleanup.
///
/// # Arguments
///
/// * `store` - The relational store to initialize
///
/// # Returns
///
/// * `Ok(())` - Schema setup successful
/// * `Err(ProductOSStoreError)` - Database error occurred
///
/// # Errors
///
/// Returns an error if:
/// - Table creation fails
/// - Constraint addition fails
/// - Database connection is lost
pub async fn setup_content_store(
    store: Arc<ProductOSRelationalStore>,
) -> Result<(), ProductOSStoreError> {
    setup_content_store_with_log_trace(store, LogTrace::noop()).await
}

/// Sets up the content schema and emits operation events through `log_trace`.
pub async fn setup_content_store_with_log_trace(
    store: Arc<ProductOSRelationalStore>,
    log_trace: LogTrace,
) -> Result<(), ProductOSStoreError> {
    match store
        .create(&ProductOSContentSite::default().relational_create(
            None,
            Some(vec![Action::DoNothingIfExists]),
            None,
        ))
        .await
    {
        Ok(_) => crate::events::emit_completed(&log_trace, "create_site_table", "accepted"),
        Err(e) => {
            crate::events::emit_store_failed(&log_trace, "create_site_table", &e);
            return Err(e);
        }
    }

    match store
        .create(&ProductOSContentTemplate::default().relational_create(
            None,
            Some(vec![Action::DoNothingIfExists]),
            None,
        ))
        .await
    {
        Ok(_) => crate::events::emit_completed(&log_trace, "create_template_table", "accepted"),
        Err(e) => {
            crate::events::emit_store_failed(&log_trace, "create_template_table", &e);
            return Err(e);
        }
    }

    match store
        .create(&ProductOSContentAsset::default().relational_create(
            None,
            Some(vec![
                Action::DoNothingIfExists,
                Action::AddConstraint(
                    "primary_key".to_string(),
                    ConstraintFunction::PrimaryKey(vec!["identifier".to_string()]),
                ),
                Action::AddConstraint(
                    "reference_unique".to_string(),
                    ConstraintFunction::Unique(vec!["reference".to_string()]),
                ),
                Action::AddConstraint(
                    "foreign_key_site".to_string(),
                    ConstraintFunction::ForeignKey(
                        vec!["site".to_string()],
                        "ProductOSContentSites".to_string(),
                        vec!["identifier".to_string()],
                        vec![Action::OnDelete(ConstraintAction::Cascade)],
                    ),
                ),
                Action::AddConstraint(
                    "foreign_key_template".to_string(),
                    ConstraintFunction::ForeignKey(
                        vec!["template".to_string()],
                        "ProductOSContentTemplates".to_string(),
                        vec!["identifier".to_string()],
                        vec![Action::OnDelete(ConstraintAction::Cascade)],
                    ),
                ),
            ]),
            None,
        ))
        .await
    {
        Ok(_) => crate::events::emit_completed(&log_trace, "create_asset_table", "accepted"),
        Err(e) => {
            crate::events::emit_store_failed(&log_trace, "create_asset_table", &e);
            return Err(e);
        }
    }

    let result = if store.kind() == "sqlite" {
        // SQLite cannot alter table constraints. Rebuild the equivalent unique
        // index atomically so existing databases retain the same invariant.
        store
            .transaction_raw(&[
                "DROP INDEX IF EXISTS site_content_asset".to_string(),
                "CREATE UNIQUE INDEX site_content_asset ON ProductOSContentAssets (path, site)"
                    .to_string(),
            ])
            .await
    } else {
        let instructions = vec![
            ProductOSContentAsset::default().relational_alter(
                Some(Action::DropConstraint("site_content_asset".to_string())),
                None,
            ),
            ProductOSContentAsset::default().relational_alter(
                Some(Action::AddConstraint(
                    "site_content_asset".to_string(),
                    ConstraintFunction::Unique(vec!["path".to_string(), "site".to_string()]),
                )),
                None,
            ),
        ];
        store.transaction(&instructions).await
    };
    match result {
        Ok(_) => crate::events::emit_completed(&log_trace, "alter_asset_table", "accepted"),
        Err(e) => {
            crate::events::emit_store_failed(&log_trace, "alter_asset_table", &e);
            return Err(e);
        }
    }

    match store
        .create(&ProductOSContentAnalytics::default().relational_create(
            None,
            Some(vec![
                Action::DoNothingIfExists,
                Action::AddConstraint(
                    "foreign_key_asset".to_string(),
                    ConstraintFunction::ForeignKey(
                        vec!["asset".to_string()],
                        "ProductOSContentAssets".to_string(),
                        vec!["identifier".to_string()],
                        vec![Action::OnDelete(ConstraintAction::Cascade)],
                    ),
                ),
            ]),
            None,
        ))
        .await
    {
        Ok(_) => crate::events::emit_completed(&log_trace, "create_analytics_table", "accepted"),
        Err(e) => {
            crate::events::emit_store_failed(&log_trace, "create_analytics_table", &e);
            return Err(e);
        }
    }

    Ok(())
}
