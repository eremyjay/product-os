use std::io::Read;

use product_os_messaging::mailbox::{MailboxConfig, MailboxError, MailboxService};

fn main() {
    match run() {
        Ok(()) => {}
        Err(MailboxError::InvalidRequest | MailboxError::MessageTooLarge) => {
            eprintln!("mailbox delivery was rejected as invalid or oversized");
            std::process::exit(65);
        }
        Err(MailboxError::NotFound) => {
            eprintln!("mailbox recipient is no longer active");
            std::process::exit(67);
        }
        Err(_) => {
            eprintln!("mailbox delivery was not committed; Postfix should retry");
            std::process::exit(75);
        }
    }
}

fn run() -> Result<(), MailboxError> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--recipient") {
        return Err(MailboxError::InvalidRequest);
    }
    let recipient = args.next().ok_or(MailboxError::InvalidRequest)?;
    if args.next().is_some() {
        return Err(MailboxError::InvalidRequest);
    }
    let config = MailboxConfig::from_ingest_env()?;
    let maximum = config.maximum_message_bytes;
    let service = MailboxService::open(config)?;
    let mut raw_message = Vec::new();
    std::io::stdin()
        .take(maximum.saturating_add(1) as u64)
        .read_to_end(&mut raw_message)
        .map_err(|_| MailboxError::StorageUnavailable)?;
    if raw_message.len() > maximum {
        return Err(MailboxError::MessageTooLarge);
    }
    service.repository.ingest(&recipient, &raw_message)?;
    Ok(())
}
