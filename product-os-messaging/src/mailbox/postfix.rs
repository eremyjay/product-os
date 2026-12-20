use std::net::SocketAddr;
use std::{io, sync::Arc};

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
};

use super::{
    repository::{MailboxRepository, RecipientStatus},
    MailboxError,
};

/// Postfix policy protocol adapter for RCPT-time mailbox route validation.
pub struct PostfixPolicy {
    repository: Arc<dyn MailboxRepository>,
}

impl PostfixPolicy {
    pub fn new(repository: Arc<dyn MailboxRepository>) -> Self {
        Self { repository }
    }

    pub fn check_recipient(&self, recipient: &str) -> Result<RecipientStatus, MailboxError> {
        self.repository.recipient_status(recipient)
    }
}

/// Runs the local-only Postfix policy service. `MailboxConfig` rejects non-loopback binds.
pub async fn run_policy_listener(
    bind_address: SocketAddr,
    policy: Arc<PostfixPolicy>,
) -> io::Result<()> {
    if !bind_address.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Postfix policy listener must bind to loopback",
        ));
    }
    let listener = TcpListener::bind(bind_address).await?;
    let permits = Arc::new(Semaphore::new(64));
    loop {
        let (stream, _) = listener.accept().await?;
        let permit = match permits.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                let mut stream = stream;
                let _ = stream
                    .write_all(b"action=451 4.3.0 Policy service is busy\n\n")
                    .await;
                continue;
            }
        };
        let policy = policy.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = handle_connection(stream, policy).await;
        });
    }
}

async fn handle_connection(stream: TcpStream, policy: Arc<PostfixPolicy>) -> io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half).take(64 * 1024 + 1);
    let mut line = Vec::with_capacity(128);
    let mut request = Vec::with_capacity(512);
    loop {
        line.clear();
        let count = reader.read_until(b'\n', &mut line).await?;
        if count == 0 {
            return Ok(());
        }
        if request.len().saturating_add(line.len()) > 64 * 1024 {
            write_half
                .write_all(b"action=451 4.3.0 Policy request too large\n\n")
                .await?;
            return Ok(());
        }
        let blank = line == b"\n" || line == b"\r\n";
        request.extend_from_slice(&line);
        if blank {
            break;
        }
    }
    let recipient = request
        .split(|byte| *byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .find_map(|line| line.strip_prefix("recipient="))
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let action = match recipient {
        Some(recipient) => match policy.check_recipient(recipient) {
            Ok(RecipientStatus::Accept) => "action=OK\n\n".to_owned(),
            Ok(RecipientStatus::Reject) => {
                "action=550 5.1.1 Recipient address rejected\n\n".to_owned()
            }
            Ok(RecipientStatus::Defer) => {
                "action=452 4.2.2 Mailbox recipient is temporarily over quota\n\n".to_owned()
            }
            Err(_) => {
                "action=451 4.3.0 Mailbox route lookup temporarily unavailable\n\n".to_owned()
            }
        },
        None => "action=550 5.1.1 Recipient address rejected\n\n".to_owned(),
    };
    write_half.write_all(action.as_bytes()).await
}
