//! Convert [`AcceptedStream`] into `tokio::net::TcpStream`.

use crate::error::Result;
use crate::net::AcceptedStream;

/// Convert an accepted stream into a Tokio TCP stream.
///
/// - [`AcceptedStream::Tokio`] is returned as-is.
/// - On Linux, the io_uring `Uring` variant is duplicated to a std socket
///   (tokio-uring has no `into_std`), then wrapped with `tokio::net::TcpStream::from_std`.
pub fn into_tokio_tcp_stream(stream: AcceptedStream) -> Result<tokio::net::TcpStream> {
    match stream {
        AcceptedStream::Tokio(s) => Ok(s),
        #[cfg(target_os = "linux")]
        AcceptedStream::Uring(uring) => {
            use crate::error::Error;
            use std::os::fd::{AsRawFd, BorrowedFd};

            // tokio-uring::TcpStream does not expose into_std; dup the fd so the
            // uring handle can close its SharedFd independently.
            let owned = unsafe {
                let borrowed = BorrowedFd::borrow_raw(uring.as_raw_fd());
                borrowed.try_clone_to_owned().map_err(Error::Io)?
            };
            drop(uring);

            let std_stream = std::net::TcpStream::from(owned);
            std_stream.set_nonblocking(true).map_err(Error::Io)?;
            tokio::net::TcpStream::from_std(std_stream).map_err(Error::Io)
        }
    }
}
