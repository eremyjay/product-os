use std::sync::Arc;

use product_os_messaging::{
    mailbox::{
        health_router, router, run_health_server, run_https_server, run_policy_listener,
        validate_tls_identity, AppState, BlobStore, FileBlobStore, MailboxConfig, MailboxService,
        PostfixPolicy, SqliteMailboxRepository, WebhookDispatcher,
    },
    SmtpEmailProvider,
};

#[tokio::main]
async fn main() {
    if run().await.is_err() {
        eprintln!(
            "product-os-messaging mailbox service stopped due to a configuration or runtime error"
        );
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut arguments = std::env::args().skip(1);
    match arguments.next().as_deref() {
        Some("--check-config") if arguments.next().is_none() => return check_config(),
        Some("--cleanup-expired") if arguments.next().is_none() => return cleanup_expired(),
        None => {}
        _ => return Err("usage: mailboxd [--check-config|--cleanup-expired]".into()),
    }

    run_service().await
}

fn check_config() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let config = MailboxConfig::from_env()?;
    let _smtp = SmtpEmailProvider::from_env()?;
    validate_tls_identity(&config.tls_certificate_path, &config.tls_private_key_path)?;
    let _webhook = WebhookDispatcher::new(&config)?;
    SqliteMailboxRepository::check_schema_compatible(&config.database_path)?;
    let blobs = FileBlobStore::new(config.blob_directory.clone(), config.maximum_storage_bytes)?;
    let _ = blobs.total_bytes()?;
    println!("mailbox configuration and storage are ready");
    Ok(())
}

fn cleanup_expired() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let config = MailboxConfig::from_ingest_env()?;
    let service = MailboxService::open(config)?;
    let expired = service.repository.cleanup_expired()?;
    println!("expired {expired} mailbox payloads");
    Ok(())
}

async fn run_service() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let config = MailboxConfig::from_env()?;
    let service = MailboxService::open(config)?;
    let smtp = SmtpEmailProvider::from_env()?;
    let state = Arc::new(AppState::new(service, smtp)?);
    let app = router(state.clone());
    let policy = Arc::new(PostfixPolicy::new(state.repository.clone()));

    tokio::spawn(product_os_messaging::mailbox::run_outbound_worker(
        state.repository.clone(),
        state.smtp.clone(),
        state.worker_heartbeats.clone(),
    ));
    tokio::spawn(product_os_messaging::mailbox::run_webhook_worker(
        state.repository.clone(),
        state.webhook_dispatcher.clone(),
        state.worker_heartbeats.clone(),
    ));
    tokio::try_join!(
        run_https_server(
            state.config.bind_address,
            &state.config.tls_certificate_path,
            &state.config.tls_private_key_path,
            app,
        ),
        run_health_server(
            state.config.health_bind_address,
            health_router(state.clone()),
        ),
        run_policy_listener(state.config.policy_bind_address, policy),
    )?;
    Ok(())
}
