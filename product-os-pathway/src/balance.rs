use std::{
    collections::{HashMap, HashSet},
    fmt,
    future::Future,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

struct Endpoint<T> {
    key: String,
    value: T,
    outstanding: AtomicUsize,
}
struct Member<T> {
    endpoint: Arc<Endpoint<T>>,
    healthy: bool,
    sequence: u64,
    observed: Instant,
    discovery_revision: Option<u64>,
}
struct State<T> {
    members: HashMap<String, Member<T>>,
    snapshot_sequence: Option<u64>,
}
struct Inner<T> {
    max_members: usize,
    max_key_bytes: usize,
    max_health_age: Duration,
    state: Mutex<State<T>>,
}
impl<T> Inner<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Bounded destination membership with expiring, sequenced health observations.
///
/// Updates and selection are serialized. Existing leases retain removed
/// destinations until dropped, and handles also retain their endpoint values;
/// removal immediately prevents new selection. Keys and endpoint values are
/// caller-owned data; entry count and key length are bounded, while the size of
/// each supplied value and the number of caller-held handles or leases are not.
pub struct DestinationPool<T> {
    inner: Arc<Inner<T>>,
}
impl<T> Clone for DestinationPool<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}
impl<T> DestinationPool<T> {
    /// Configure maximum entries, maximum UTF-8 key bytes and health age.
    pub fn new(
        max_members: usize,
        max_key_bytes: usize,
        max_health_age: Duration,
    ) -> Result<Self, DestinationError> {
        if max_members == 0 || max_key_bytes == 0 {
            return Err(DestinationError::InvalidBounds);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                max_members,
                max_key_bytes,
                max_health_age,
                state: Mutex::new(State {
                    members: HashMap::new(),
                    snapshot_sequence: None,
                }),
            }),
        })
    }
    /// Add a new healthy destination with an initial sequence of zero.
    /// The returned handle identifies this particular membership incarnation.
    pub fn insert(
        &self,
        key: &str,
        value: T,
        observed: Instant,
    ) -> Result<DestinationHandle<T>, DestinationError> {
        if key.is_empty() || key.len() > self.inner.max_key_bytes {
            return Err(DestinationError::InvalidKey);
        }
        let mut state = self.inner.lock();
        if state.members.contains_key(key) {
            return Err(DestinationError::Duplicate);
        }
        if state.members.len() >= self.inner.max_members {
            return Err(DestinationError::Full);
        }
        let endpoint = Arc::new(Endpoint {
            key: key.to_owned(),
            value,
            outstanding: AtomicUsize::new(0),
        });
        state.members.insert(
            key.to_owned(),
            Member {
                endpoint: endpoint.clone(),
                healthy: true,
                sequence: 0,
                observed,
                discovery_revision: None,
            },
        );
        Ok(DestinationHandle { endpoint })
    }
    /// Remove this exact membership incarnation. Outstanding leases remain valid.
    pub fn remove(&self, handle: &DestinationHandle<T>) -> Result<(), DestinationError> {
        let mut state = self.inner.lock();
        let member = state
            .members
            .get(&handle.endpoint.key)
            .ok_or(DestinationError::StaleHandle)?;
        if !Arc::ptr_eq(&member.endpoint, &handle.endpoint) {
            return Err(DestinationError::StaleHandle);
        }
        state.members.remove(&handle.endpoint.key);
        Ok(())
    }
    /// Apply a newer health observation to the exact membership incarnation.
    /// Sequence and observation time must both advance (time may be equal).
    pub fn update_health(
        &self,
        handle: &DestinationHandle<T>,
        sequence: u64,
        healthy: bool,
        observed: Instant,
    ) -> Result<(), DestinationError> {
        let mut state = self.inner.lock();
        let member = state
            .members
            .get_mut(&handle.endpoint.key)
            .ok_or(DestinationError::StaleHandle)?;
        if !Arc::ptr_eq(&member.endpoint, &handle.endpoint) {
            return Err(DestinationError::StaleHandle);
        }
        if sequence <= member.sequence || observed < member.observed {
            return Err(DestinationError::StaleHealth);
        }
        member.sequence = sequence;
        member.healthy = healthy;
        member.observed = observed;
        Ok(())
    }

    /// Return a handle to the current incarnation of `key`, if present.
    ///
    /// The handle is a snapshot and can become stale immediately after return.
    pub fn handle(&self, key: &str) -> Option<DestinationHandle<T>> {
        self.inner
            .lock()
            .members
            .get(key)
            .map(|member| DestinationHandle {
                endpoint: member.endpoint.clone(),
            })
    }

    /// Lease this exact current, healthy and fresh destination.
    ///
    /// This supports caller-selected affinity without remapping to another
    /// endpoint. A removed or replaced handle returns `StaleHandle`; an
    /// unhealthy, expired or counter-exhausted endpoint returns `NoHealthyDestination`.
    /// Selection and removal are serialized, but this pool does not enforce
    /// application authorization, per-endpoint capacity, or locality policy.
    pub fn lease_at(
        &self,
        handle: &DestinationHandle<T>,
        now: Instant,
    ) -> Result<DestinationLease<T>, DestinationError> {
        let state = self.inner.lock();
        let member = state
            .members
            .get(&handle.endpoint.key)
            .filter(|member| Arc::ptr_eq(&member.endpoint, &handle.endpoint))
            .ok_or(DestinationError::StaleHandle)?;
        if !self.eligible(member, now) {
            return Err(DestinationError::NoHealthyDestination);
        }
        Self::lease(&member.endpoint)
    }

    /// Atomically replace membership with a newer authoritative snapshot.
    ///
    /// A snapshot must fit the configured bounds, contain unique valid keys,
    /// and have a sequence strictly greater than the previously applied
    /// snapshot. Rejection leaves membership and the sequence unchanged.
    /// Matching keys with the same discovery revision retain their endpoint
    /// identity, value, outstanding leases and newer health observations.
    /// Providers must change the revision whenever a destination value changes.
    /// Other entries are replaced; old leases remain usable but cannot be
    /// selected or updated. Manual membership changes are allowed, but the next
    /// accepted snapshot is authoritative and replaces manually inserted entries.
    /// Caller-supplied values and retired endpoints are dropped after unlocking.
    pub fn apply_snapshot(&self, snapshot: DiscoverySnapshot<T>) -> Result<(), DestinationError> {
        if snapshot.entries.len() > self.inner.max_members {
            return Err(DestinationError::Full);
        }
        let mut keys = HashSet::with_capacity(snapshot.entries.len());
        for entry in &snapshot.entries {
            if entry.key.is_empty() || entry.key.len() > self.inner.max_key_bytes {
                return Err(DestinationError::InvalidKey);
            }
            if !keys.insert(entry.key.as_str()) {
                return Err(DestinationError::Duplicate);
            }
        }
        drop(keys);

        let mut state = self.inner.lock();
        if state
            .snapshot_sequence
            .is_some_and(|sequence| snapshot.sequence <= sequence)
        {
            return Err(DestinationError::StaleSnapshot);
        }
        let mut next = HashMap::with_capacity(snapshot.entries.len());
        let mut discarded_values = Vec::new();
        for entry in snapshot.entries {
            let member = match state.members.get(&entry.key) {
                Some(previous) if previous.discovery_revision == Some(entry.revision) => {
                    let newer = entry.health_sequence > previous.sequence
                        && entry.observed >= previous.observed;
                    discarded_values.push(entry.value);
                    Member {
                        endpoint: previous.endpoint.clone(),
                        healthy: if newer {
                            entry.healthy
                        } else {
                            previous.healthy
                        },
                        sequence: if newer {
                            entry.health_sequence
                        } else {
                            previous.sequence
                        },
                        observed: if newer {
                            entry.observed
                        } else {
                            previous.observed
                        },
                        discovery_revision: Some(entry.revision),
                    }
                }
                _ => {
                    let endpoint = Arc::new(Endpoint {
                        key: entry.key.clone(),
                        value: entry.value,
                        outstanding: AtomicUsize::new(0),
                    });
                    Member {
                        endpoint,
                        healthy: entry.healthy,
                        sequence: entry.health_sequence,
                        observed: entry.observed,
                        discovery_revision: Some(entry.revision),
                    }
                }
            };
            next.insert(entry.key, member);
        }
        let retired = std::mem::replace(&mut state.members, next);
        state.snapshot_sequence = Some(snapshot.sequence);
        drop(state);
        drop(retired);
        drop(discarded_values);
        Ok(())
    }
    /// Select the least-outstanding healthy, fresh destination.
    pub fn least_outstanding_at(
        &self,
        now: Instant,
    ) -> Result<DestinationLease<T>, DestinationError> {
        let state = self.inner.lock();
        let member = state
            .members
            .values()
            .filter(|m| self.eligible(m, now))
            .min_by(|a, b| {
                a.endpoint
                    .outstanding
                    .load(Ordering::Relaxed)
                    .cmp(&b.endpoint.outstanding.load(Ordering::Relaxed))
                    .then_with(|| a.endpoint.key.cmp(&b.endpoint.key))
            })
            .ok_or(DestinationError::NoHealthyDestination)?;
        Self::lease(&member.endpoint)
    }
    /// Sample two distinct eligible destinations and select the less busy one.
    ///
    /// The caller supplies independent random samples when randomized balancing
    /// is desired; modulo reduction may introduce small sampling bias. Ties use
    /// the first sampled destination. Only one destination is sampled if one is
    /// eligible. The candidate order is sorted by key for reproducible samples.
    pub fn power_of_two_at(
        &self,
        now: Instant,
        first: u64,
        second: u64,
    ) -> Result<DestinationLease<T>, DestinationError> {
        let state = self.inner.lock();
        let mut candidates: Vec<_> = state
            .members
            .values()
            .filter(|m| self.eligible(m, now))
            .collect();
        if candidates.is_empty() {
            return Err(DestinationError::NoHealthyDestination);
        }
        candidates.sort_unstable_by(|a, b| a.endpoint.key.cmp(&b.endpoint.key));
        let a = (u128::from(first) % candidates.len() as u128) as usize;
        let chosen = if candidates.len() == 1 {
            a
        } else {
            let mut b = (u128::from(second) % (candidates.len() - 1) as u128) as usize;
            if b >= a {
                b += 1;
            }
            if candidates[b].endpoint.outstanding.load(Ordering::Relaxed)
                < candidates[a].endpoint.outstanding.load(Ordering::Relaxed)
            {
                b
            } else {
                a
            }
        };
        Self::lease(&candidates[chosen].endpoint)
    }
    fn eligible(&self, member: &Member<T>, now: Instant) -> bool {
        member.healthy
            && now
                .checked_duration_since(member.observed)
                .is_some_and(|age| age <= self.inner.max_health_age)
            && member.endpoint.outstanding.load(Ordering::Relaxed) < usize::MAX
    }
    fn lease(endpoint: &Arc<Endpoint<T>>) -> Result<DestinationLease<T>, DestinationError> {
        endpoint
            .outstanding
            .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| DestinationError::NoHealthyDestination)?;
        Ok(DestinationLease {
            endpoint: endpoint.clone(),
        })
    }
}

/// Identity of one membership incarnation, suitable for health updates/removal.
pub struct DestinationHandle<T> {
    endpoint: Arc<Endpoint<T>>,
}
impl<T> Clone for DestinationHandle<T> {
    fn clone(&self) -> Self {
        Self {
            endpoint: self.endpoint.clone(),
        }
    }
}
impl<T> DestinationHandle<T> {
    /// Destination key.
    pub fn key(&self) -> &str {
        &self.endpoint.key
    }
    /// Current number of leases for this incarnation.
    pub fn outstanding(&self) -> usize {
        self.endpoint.outstanding.load(Ordering::Acquire)
    }
}

/// Selected destination and one outstanding-call reservation.
/// Dropping the lease, including on cancellation or unwind, releases the count.
pub struct DestinationLease<T> {
    endpoint: Arc<Endpoint<T>>,
}
impl<T> DestinationLease<T> {
    /// Selected destination key.
    pub fn key(&self) -> &str {
        &self.endpoint.key
    }
    /// Selected destination value; remains accessible after membership removal.
    pub fn value(&self) -> &T {
        &self.endpoint.value
    }
}
impl<T> Drop for DestinationLease<T> {
    fn drop(&mut self) {
        self.endpoint.outstanding.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Membership, health or selection failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DestinationError {
    /// Pool bounds must be positive.
    InvalidBounds,
    /// Key is empty or exceeds the configured byte limit.
    InvalidKey,
    /// A current destination already has this key.
    Duplicate,
    /// The membership table is full.
    Full,
    /// The handle refers to a removed or replaced incarnation.
    StaleHandle,
    /// Observation sequence or time regressed.
    StaleHealth,
    /// The snapshot sequence has already been applied or has regressed.
    StaleSnapshot,
    /// No current, healthy and fresh destination can be selected.
    NoHealthyDestination,
}
impl fmt::Display for DestinationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidBounds => "destination pool bounds must be positive",
            Self::InvalidKey => "invalid destination key",
            Self::Duplicate => "duplicate destination key",
            Self::Full => "destination pool is full",
            Self::StaleHandle => "destination handle is stale",
            Self::StaleHealth => "health observation is stale",
            Self::StaleSnapshot => "discovery snapshot is stale",
            Self::NoHealthyDestination => "no healthy destination available",
        })
    }
}
impl std::error::Error for DestinationError {}

/// One member in an authoritative discovery snapshot.
///
/// Revision identifies an endpoint incarnation; it must change when `value`
/// changes. Health sequence and observation time belong to that incarnation.
pub struct DiscoveryEntry<T> {
    key: String,
    revision: u64,
    value: T,
    health_sequence: u64,
    healthy: bool,
    observed: Instant,
}
impl<T> DiscoveryEntry<T> {
    /// Create an entry; bounds and duplicate keys are validated on application.
    pub fn new(
        key: String,
        revision: u64,
        value: T,
        health_sequence: u64,
        healthy: bool,
        observed: Instant,
    ) -> Self {
        Self {
            key,
            revision,
            value,
            health_sequence,
            healthy,
            observed,
        }
    }
}

/// A complete membership view with a monotonically increasing sequence.
pub struct DiscoverySnapshot<T> {
    sequence: u64,
    entries: Vec<DiscoveryEntry<T>>,
}
impl<T> DiscoverySnapshot<T> {
    /// Create a snapshot. Empty entries remove all current members when applied.
    pub fn new(sequence: u64, entries: Vec<DiscoveryEntry<T>>) -> Self {
        Self { sequence, entries }
    }
}

/// Runtime-independent provider of complete, ordered membership snapshots.
///
/// The caller controls scheduling, retries, cancellation and provider lifetime.
pub trait DiscoverySource {
    /// Destination value stored by the pool.
    type Endpoint;
    /// Provider-specific failure.
    type Error;
    /// Borrowing future returned by the provider.
    type SnapshotFuture<'a>: Future<Output = Result<DiscoverySnapshot<Self::Endpoint>, Self::Error>>
        + 'a
    where
        Self: 'a;
    /// Fetch a snapshot without applying it.
    fn snapshot(&mut self) -> Self::SnapshotFuture<'_>;
}

/// Discovery provider or snapshot application failure.
#[derive(Debug, Eq, PartialEq)]
pub enum DiscoveryError<E> {
    /// Fetch failed before membership changed.
    Source(E),
    /// Snapshot was rejected without changing membership.
    Snapshot(DestinationError),
}
impl<E: fmt::Display> fmt::Display for DiscoveryError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source(error) => write!(f, "discovery source failed: {error}"),
            Self::Snapshot(error) => write!(f, "discovery snapshot rejected: {error}"),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for DiscoveryError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Source(error) => Some(error),
            Self::Snapshot(error) => Some(error),
        }
    }
}

/// Fetch one snapshot and apply it atomically. No work is spawned.
/// Dropping the future while fetching leaves the pool unchanged.
pub async fn refresh_discovery<T, D: DiscoverySource<Endpoint = T>>(
    pool: &DestinationPool<T>,
    source: &mut D,
) -> Result<(), DiscoveryError<D::Error>> {
    let snapshot = source.snapshot().await.map_err(DiscoveryError::Source)?;
    pool.apply_snapshot(snapshot)
        .map_err(DiscoveryError::Snapshot)
}
