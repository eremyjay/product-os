//! Short-lived grants for files explicitly opened in a browser session.

use std::collections::HashMap;
use std::path::{Component, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use url::Url;

const LOCAL_FILE_HOST_PREFIX: &str = "pos-file-";
const LOCAL_FILE_HOST_SUFFIX: &str = ".local";
const LOCAL_FILE_GRANT_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_LOCAL_FILE_GRANTS: usize = 256;

#[derive(Clone)]
pub(crate) struct LocalFileRegistry {
    entries: Arc<Mutex<HashMap<String, LocalFileGrant>>>,
}

#[derive(Clone)]
struct LocalFileGrant {
    root: PathBuf,
    window_id: String,
    expires_at: Instant,
}

impl Default for LocalFileRegistry {
    fn default() -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl LocalFileRegistry {
    /// Register an existing local file and return its isolated proxy-backed browser URL.
    pub(crate) fn register(
        &self,
        url: &Url,
        window_id: &str,
    ) -> Result<Url, product_os_utilities::ProductOSError> {
        let canonical_url = crate::validate_local_file_url(url)?;
        let file_path = canonical_url.to_file_path().map_err(|_| {
            product_os_utilities::ProductOSError::GenericError(
                "file:// URL does not contain a valid local path".into(),
            )
        })?;
        let root = file_path.parent().ok_or_else(|| {
            product_os_utilities::ProductOSError::GenericError(
                "local file has no parent directory".into(),
            )
        })?;
        let relative_path = file_path.strip_prefix(root).map_err(|_| {
            product_os_utilities::ProductOSError::GenericError(
                "local file could not be scoped to its parent directory".into(),
            )
        })?;

        let token = uuid::Uuid::new_v4().simple().to_string();
        let host = format!("{LOCAL_FILE_HOST_PREFIX}{token}{LOCAL_FILE_HOST_SUFFIX}");
        let mut browser_url = Url::parse(&format!("https://{host}/")).map_err(|error| {
            product_os_utilities::ProductOSError::GenericError(format!(
                "could not create local file browser URL: {error}"
            ))
        })?;
        {
            let mut segments = browser_url.path_segments_mut().map_err(|_| {
                product_os_utilities::ProductOSError::GenericError(
                    "could not create local file browser URL path".into(),
                )
            })?;
            segments.pop_if_empty();
            for component in relative_path.components() {
                match component {
                    Component::Normal(value) => {
                        let value = value.to_str().ok_or_else(|| {
                            product_os_utilities::ProductOSError::GenericError(
                                "local file path contains a non-UTF-8 name".into(),
                            )
                        })?;
                        segments.push(value);
                    }
                    _ => {
                        return Err(product_os_utilities::ProductOSError::GenericError(
                            "local file path could not be safely represented".into(),
                        ));
                    }
                }
            }
        }
        browser_url.set_query(canonical_url.query());
        browser_url.set_fragment(canonical_url.fragment());

        let mut entries = self.entries.lock();
        entries.retain(|_, grant| grant.expires_at > Instant::now());
        if entries.len() >= MAX_LOCAL_FILE_GRANTS {
            if let Some(oldest_host) = entries
                .iter()
                .min_by_key(|(_, grant)| grant.expires_at)
                .map(|(host, _)| host.clone())
            {
                entries.remove(&oldest_host);
            }
        }
        entries.insert(
            host,
            LocalFileGrant {
                root: root.to_path_buf(),
                window_id: window_id.to_string(),
                expires_at: Instant::now() + LOCAL_FILE_GRANT_TTL,
            },
        );

        Ok(browser_url)
    }

    /// Resolve a requested local-file URL to a file beneath its explicit grant directory.
    pub(crate) fn resolve(&self, host: &str, request_path: &str) -> Option<PathBuf> {
        if !is_local_file_host(host) {
            return None;
        }
        let root = {
            let mut entries = self.entries.lock();
            let grant = entries.get(host)?;
            if grant.expires_at <= Instant::now() {
                entries.remove(host);
                return None;
            }
            grant.root.clone()
        };

        let path = request_path.strip_prefix('/')?;
        if path.is_empty() || path.len() > 4096 {
            return None;
        }
        let mut relative = PathBuf::new();
        let mut segment_count = 0usize;
        for encoded_segment in path.split('/') {
            if encoded_segment.is_empty() {
                return None;
            }
            let segment = product_os_urlencoding::decode(encoded_segment).ok()?;
            if segment.is_empty()
                || segment == "."
                || segment == ".."
                || segment.contains('/')
                || segment.contains('\\')
                || segment.contains(':')
                || segment.contains('\0')
            {
                return None;
            }
            relative.push(segment);
            segment_count += 1;
            if segment_count > 128 {
                return None;
            }
        }

        let candidate = std::fs::canonicalize(root.join(relative)).ok()?;
        if candidate.starts_with(&root) && candidate.is_file() {
            Some(candidate)
        } else {
            None
        }
    }

    /// Resolve the browser window that owns a live local-file origin.
    pub(crate) fn window_id(&self, host: &str) -> Option<String> {
        if !is_local_file_host(host) {
            return None;
        }
        let mut entries = self.entries.lock();
        let grant = entries.get(host)?;
        if grant.expires_at <= Instant::now() {
            entries.remove(host);
            return None;
        }
        Some(grant.window_id.clone())
    }
}

/// Dynamic `.local` origin reserved for a currently registered local-file grant.
pub(crate) fn is_local_file_host(host: &str) -> bool {
    let Some(token) = host
        .strip_prefix(LOCAL_FILE_HOST_PREFIX)
        .and_then(|host| host.strip_suffix(LOCAL_FILE_HOST_SUFFIX))
    else {
        return false;
    };
    token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}
