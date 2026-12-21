//! Durable access lease journal shared by firewall adapters.

use crate::{config::Config, Error, Result, VerifiedLease};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

/// A source-address permission authorized by one credential.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Lease {
    /// Credential that authorized this permission.
    pub credential_id: String,
    /// Protected service ID.
    pub service_id: String,
    /// Authorized client source address.
    pub source_ip: IpAddr,
    /// Unix expiry time in seconds.
    pub expires_at: u64,
}

/// Effective permission after overlapping credential leases are combined.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EffectiveLease {
    /// Protected service ID.
    pub service_id: String,
    /// Authorized client source address.
    pub source_ip: IpAddr,
    /// Latest expiry among still-valid grants for this source and service.
    pub expires_at: u64,
}

/// Journal mutation details needed to roll back a failed firewall update.
#[derive(Clone, Debug)]
pub struct GrantChange {
    /// Effective grant after the requested authorization.
    pub lease: Lease,
    /// Prior grant for the same credential/service/source tuple, if any.
    pub previous: Option<Lease>,
}

/// Durable journal used to reconstruct platform firewall state after restart.
pub struct LeaseJournal {
    path: PathBuf,
    entries: Mutex<Vec<Lease>>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u8,
    entries: Vec<Lease>,
}

impl LeaseJournal {
    /// Open or create the journal.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let parent = path.parent().ok_or_else(|| {
            Error::InvalidConfig("lease journal needs a parent directory".to_owned())
        })?;
        fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
        set_private_dir(parent)?;
        let entries = if path.exists() {
            let bytes = fs::read(&path).map_err(|error| Error::io(&path, error))?;
            let snapshot: Snapshot = serde_json::from_slice(&bytes)
                .map_err(|error| Error::CorruptState(error.to_string()))?;
            if snapshot.version != 1 || snapshot.entries.len() > 1_000_000 {
                return Err(Error::CorruptState(
                    "unsupported lease journal version or size".to_owned(),
                ));
            }
            snapshot.entries
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            entries: Mutex::new(entries),
        })
    }

    /// Add or extend a grant, persisting it before a firewall update.
    pub fn grant(&self, grant: &VerifiedLease, now: u64) -> Result<GrantChange> {
        let expires_at = now.saturating_add(grant.duration.as_secs());
        let lease = Lease {
            credential_id: grant.credential_id.clone(),
            service_id: grant.service_id.clone(),
            source_ip: grant.source_ip,
            expires_at,
        };
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| Error::Unavailable("lease-journal lock poisoned".to_owned()))?;
        entries.retain(|entry| entry.expires_at > now);
        let previous = entries
            .iter()
            .find(|entry| {
                entry.credential_id == lease.credential_id
                    && entry.service_id == lease.service_id
                    && entry.source_ip == lease.source_ip
            })
            .cloned();
        let applied = if let Some(existing) = entries.iter_mut().find(|entry| {
            entry.credential_id == lease.credential_id
                && entry.service_id == lease.service_id
                && entry.source_ip == lease.source_ip
        }) {
            existing.expires_at = existing.expires_at.max(lease.expires_at);
            existing.clone()
        } else {
            entries.push(lease.clone());
            lease
        };
        write_snapshot(&self.path, &entries)?;
        Ok(GrantChange {
            lease: applied,
            previous,
        })
    }

    /// Remove a grant after an unsuccessful firewall update.
    pub fn rollback(&self, change: &GrantChange) -> Result<()> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| Error::Unavailable("lease-journal lock poisoned".to_owned()))?;
        if let Some(index) = entries.iter().position(|entry| {
            entry.credential_id == change.lease.credential_id
                && entry.service_id == change.lease.service_id
                && entry.source_ip == change.lease.source_ip
                && entry.expires_at == change.lease.expires_at
        }) {
            if let Some(previous) = &change.previous {
                entries[index] = previous.clone();
            } else {
                entries.remove(index);
            }
            write_snapshot(&self.path, &entries)?;
        }
        Ok(())
    }

    /// Remove all grants owned by a credential.
    pub fn revoke_credential(&self, credential_id: &str) -> Result<usize> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| Error::Unavailable("lease-journal lock poisoned".to_owned()))?;
        let old_len = entries.len();
        entries.retain(|entry| entry.credential_id != credential_id);
        let removed = old_len - entries.len();
        if removed > 0 {
            write_snapshot(&self.path, &entries)?;
        }
        Ok(removed)
    }

    /// Remove expired grants and return the number removed.
    pub fn prune_expired(&self, now: u64) -> Result<usize> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| Error::Unavailable("lease-journal lock poisoned".to_owned()))?;
        let old_len = entries.len();
        entries.retain(|entry| entry.expires_at > now);
        let removed = old_len - entries.len();
        if removed > 0 {
            write_snapshot(&self.path, &entries)?;
        }
        Ok(removed)
    }

    /// Remove all leases, used for explicit administrative shutdown/cleanup.
    pub fn clear(&self) -> Result<()> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| Error::Unavailable("lease-journal lock poisoned".to_owned()))?;
        entries.clear();
        write_snapshot(&self.path, &entries)
    }

    /// Return all unexpired grants for state restoration.
    pub fn active(&self, now: u64) -> Result<Vec<Lease>> {
        let entries = self
            .entries
            .lock()
            .map_err(|_| Error::Unavailable("lease-journal lock poisoned".to_owned()))?;
        Ok(entries
            .iter()
            .filter(|entry| entry.expires_at > now)
            .cloned()
            .collect())
    }

    /// Combine grants that authorize the same source/service pair.
    pub fn effective(&self, now: u64) -> Result<Vec<EffectiveLease>> {
        let mut grouped: HashMap<(String, IpAddr), u64> = HashMap::new();
        for entry in self.active(now)? {
            grouped
                .entry((entry.service_id, entry.source_ip))
                .and_modify(|expiry| *expiry = (*expiry).max(entry.expires_at))
                .or_insert(entry.expires_at);
        }
        Ok(grouped
            .into_iter()
            .map(|((service_id, source_ip), expires_at)| EffectiveLease {
                service_id,
                source_ip,
                expires_at,
            })
            .collect())
    }

    /// Expire the journal then return current effective permissions.
    pub fn prune_and_effective(&self, now: u64) -> Result<Vec<EffectiveLease>> {
        self.prune_expired(now)?;
        self.effective(now)
    }
}

/// Compute the lease duration allowed by daemon, service, and credential policy.
pub fn lease_duration(config: &Config, grant: &VerifiedLease) -> Result<Duration> {
    let credential = config
        .credential(&grant.credential_id)
        .ok_or(Error::Authentication)?;
    let service = config
        .service(&grant.service_id)
        .ok_or(Error::Authentication)?;
    Ok(Duration::from_secs(
        grant
            .duration
            .as_secs()
            .min(config.daemon.lease_default_seconds)
            .min(service.max_lease_seconds)
            .min(credential.max_lease_seconds),
    ))
}

fn write_snapshot(path: &Path, entries: &[Lease]) -> Result<()> {
    let snapshot = Snapshot {
        version: 1,
        entries: entries.to_vec(),
    };
    let data =
        serde_json::to_vec(&snapshot).map_err(|error| Error::CorruptState(error.to_string()))?;
    let tmp = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(|error| Error::io(&tmp, error))?;
    set_private_file(&file)?;
    file.write_all(&data)
        .map_err(|error| Error::io(&tmp, error))?;
    file.sync_all().map_err(|error| Error::io(&tmp, error))?;
    fs::rename(&tmp, path).map_err(|error| Error::io(path, error))?;
    if let Some(parent) = path.parent() {
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| Error::io(parent, error))?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_private_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| Error::io(path, error))
}

#[cfg(not(unix))]
fn set_private_dir(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_private_file(file: &File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|error| Error::io("lease temporary file", error))
}

#[cfg(not(unix))]
fn set_private_file(_file: &File) -> Result<()> {
    Ok(())
}
