//! Where the daemon listens for JSON-framed connections (Unix socket, TCP, or Windows named pipe).

#[cfg(windows)]
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::net::SocketAddr;
#[cfg(unix)]
use std::path::{Path, PathBuf};

/// Listen address for the daemon server and matching client connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonListenAddr {
    /// Unix domain socket path (Unix-like systems only).
    #[cfg(unix)]
    Unix(PathBuf),
    /// TCP bind address. Use `127.0.0.1:0` for an ephemeral port; the server writes the
    /// resolved address to [`DaemonConfig::tcp_addr_file`](crate::server::DaemonConfig::tcp_addr_file).
    Tcp(SocketAddr),
    /// Windows named pipe path (for example `\\.\pipe\MyApp`). Only available on Windows.
    #[cfg(windows)]
    NamedPipe(OsString),
}

/// Normalize a user-supplied pipe name or path to a `\\.\pipe\...` string.
#[cfg(windows)]
pub(crate) fn normalize_named_pipe_path(name: &OsStr) -> Result<OsString, String> {
    let s = name.to_string_lossy();
    let t = s.trim();
    if t.is_empty() {
        return Err("named pipe path must not be empty".into());
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with(r"\\.\pipe\") || lower.starts_with("//./pipe/") {
        return Ok(OsString::from(t));
    }
    // Logical name only: allow a conservative character set.
    if !t
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(
            "named pipe logical name may only contain ASCII letters, digits, '_', '-', and '.'"
                .into(),
        );
    }
    Ok(OsString::from(format!(r"\\.\pipe\{}", t)))
}

impl DaemonListenAddr {
    /// Returns `true` if this is a TCP listen address.
    pub fn is_tcp(&self) -> bool {
        matches!(self, Self::Tcp(_))
    }

    /// Returns `true` if this is a Windows named pipe address.
    #[cfg(windows)]
    pub fn is_named_pipe(&self) -> bool {
        matches!(self, Self::NamedPipe(_))
    }

    /// Returns the Unix socket path when [`DaemonListenAddr::Unix`], else `None`.
    #[cfg(unix)]
    pub fn unix_socket_path(&self) -> Option<&Path> {
        match self {
            Self::Unix(p) => Some(p.as_path()),
            Self::Tcp(_) => None,
        }
    }

    /// Socket address used for TCP `bind` / `connect`.
    pub fn tcp_socket_addr(&self) -> Option<SocketAddr> {
        match self {
            Self::Tcp(a) => Some(*a),
            #[cfg(unix)]
            Self::Unix(_) => None,
            #[cfg(windows)]
            Self::NamedPipe(_) => None,
        }
    }

    /// Full Windows named pipe path (`\\.\pipe\...`) when [`DaemonListenAddr::NamedPipe`].
    #[cfg(windows)]
    pub fn named_pipe_path(&self) -> Option<&OsStr> {
        match self {
            Self::NamedPipe(p) => Some(p.as_os_str()),
            Self::Tcp(_) => None,
        }
    }

    /// Build a [`DaemonListenAddr::NamedPipe`] from a logical name (for example `MyDaemon`) or a full `\\.\pipe\...` path.
    #[cfg(windows)]
    pub fn named_pipe(name: impl AsRef<OsStr>) -> Result<Self, String> {
        Ok(Self::NamedPipe(normalize_named_pipe_path(name.as_ref())?))
    }
}

impl fmt::Display for DaemonListenAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(unix)]
            Self::Unix(p) => write!(f, "unix://{}", p.display()),
            Self::Tcp(a) => write!(f, "tcp://{}", a),
            #[cfg(windows)]
            Self::NamedPipe(p) => write!(f, "named-pipe://{}", p.to_string_lossy()),
        }
    }
}

impl Default for DaemonListenAddr {
    fn default() -> Self {
        #[cfg(unix)]
        {
            Self::Unix(PathBuf::from("/tmp/product-os-daemon.sock"))
        }
        #[cfg(not(unix))]
        {
            Self::Tcp(SocketAddr::from(([127, 0, 0, 1], 0)))
        }
    }
}
