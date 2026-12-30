use std::{
    collections::HashMap,
    fmt,
    future::Future,
    sync::{Arc, Mutex, MutexGuard},
};

struct State {
    available: usize,
    closed: bool,
    tenants: HashMap<Arc<str>, usize>,
}

struct Inner {
    global_capacity: usize,
    tenant_capacity: usize,
    max_tenants: usize,
    max_key_bytes: usize,
    state: Mutex<State>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A shared, reject-only weighted limit with global and per-tenant capacity.
///
/// Admission updates global and tenant usage under one lock, so clones enforce
/// one strict global limit. At most `max_tenants` distinct tenants can hold
/// permits concurrently; an idle tenant entry is removed when its last permit
/// is dropped. Tenant IDs are UTF-8 strings bounded by byte length, and are not
/// included in debug output. This type does not queue or wait.
#[derive(Clone)]
pub struct TenantLimit {
    inner: Arc<Inner>,
}

impl TenantLimit {
    /// Create an isolation limit with explicit capacity and tenant-table bounds.
    pub fn new(
        global_capacity: usize,
        tenant_capacity: usize,
        max_tenants: usize,
        max_key_bytes: usize,
    ) -> Result<Self, TenantError> {
        if global_capacity == 0 || tenant_capacity == 0 {
            return Err(TenantError::ZeroCapacity);
        }
        if max_tenants == 0 {
            return Err(TenantError::ZeroTenantLimit);
        }
        if max_key_bytes == 0 {
            return Err(TenantError::ZeroKeyLimit);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                global_capacity,
                tenant_capacity,
                max_tenants,
                max_key_bytes,
                state: Mutex::new(State {
                    available: global_capacity,
                    closed: false,
                    tenants: HashMap::new(),
                }),
            }),
        })
    }

    /// Attempt to reserve capacity for `tenant` without waiting.
    ///
    /// A rejected request never creates a tenant entry or reserves capacity.
    pub fn try_acquire(&self, tenant: &str, weight: usize) -> Result<TenantPermit, TenantError> {
        if tenant.is_empty() {
            return Err(TenantError::EmptyTenant);
        }
        if tenant.len() > self.inner.max_key_bytes {
            return Err(TenantError::TenantKeyTooLong);
        }
        if weight == 0 {
            return Err(TenantError::ZeroWeight);
        }
        if weight > self.inner.global_capacity || weight > self.inner.tenant_capacity {
            return Err(TenantError::WeightExceedsCapacity);
        }
        let mut state = self.inner.lock();
        if state.closed {
            return Err(TenantError::Closed);
        }
        if weight > state.available {
            return Err(TenantError::GlobalOverloaded);
        }
        let used = state.tenants.get(tenant).copied().unwrap_or(0);
        if weight > self.inner.tenant_capacity - used {
            return Err(TenantError::TenantOverloaded);
        }
        if !state.tenants.contains_key(tenant) && state.tenants.len() >= self.inner.max_tenants {
            return Err(TenantError::TenantTableFull);
        }
        let key = state
            .tenants
            .get_key_value(tenant)
            .map(|(key, _)| key.clone())
            .unwrap_or_else(|| Arc::<str>::from(tenant));
        state.available -= weight;
        *state.tenants.entry(key.clone()).or_insert(0) += weight;
        Ok(TenantPermit {
            inner: self.inner.clone(),
            tenant: key,
            weight,
        })
    }

    /// Available global capacity at this instant, without reserving it.
    pub fn available(&self) -> usize {
        self.inner.lock().available
    }

    /// Number of tenants with at least one active permit.
    pub fn active_tenants(&self) -> usize {
        self.inner.lock().tenants.len()
    }

    /// Current reserved capacity for a tenant.
    pub fn tenant_used(&self, tenant: &str) -> usize {
        self.inner.lock().tenants.get(tenant).copied().unwrap_or(0)
    }

    /// Reject future admissions. Existing permits remain valid until dropped.
    pub fn close(&self) {
        self.inner.lock().closed = true;
    }
}

impl fmt::Debug for TenantLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.inner.lock();
        f.debug_struct("TenantLimit")
            .field("global_capacity", &self.inner.global_capacity)
            .field("tenant_capacity", &self.inner.tenant_capacity)
            .field("available", &state.available)
            .field("active_tenants", &state.tenants.len())
            .field("closed", &state.closed)
            .finish_non_exhaustive()
    }
}

/// An owned reservation of global and per-tenant capacity.
pub struct TenantPermit {
    inner: Arc<Inner>,
    tenant: Arc<str>,
    weight: usize,
}

impl TenantPermit {
    /// Reserved capacity.
    pub fn weight(&self) -> usize {
        self.weight
    }

    /// Hold capacity for a future, including cancellation and unwinding.
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        let _permit = self;
        future.await
    }
}

impl fmt::Debug for TenantPermit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TenantPermit")
            .field("weight", &self.weight)
            .finish_non_exhaustive()
    }
}

impl Drop for TenantPermit {
    fn drop(&mut self) {
        let mut state = self.inner.lock();
        let used = state
            .tenants
            .get_mut(&self.tenant)
            .expect("active tenant missing");
        *used = used
            .checked_sub(self.weight)
            .expect("tenant capacity underflow");
        if *used == 0 {
            state.tenants.remove(&self.tenant);
        }
        state.available = state
            .available
            .checked_add(self.weight)
            .expect("global capacity overflow");
        debug_assert!(state.available <= self.inner.global_capacity);
    }
}

/// Invalid tenant configuration or rejected admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TenantError {
    /// Global and tenant capacity must be positive.
    ZeroCapacity,
    /// The tenant table limit must be positive.
    ZeroTenantLimit,
    /// The maximum tenant key length must be positive.
    ZeroKeyLimit,
    /// Tenant IDs cannot be empty.
    EmptyTenant,
    /// A tenant ID exceeds its configured byte limit.
    TenantKeyTooLong,
    /// Request weight must be positive.
    ZeroWeight,
    /// Request weight exceeds global or per-tenant capacity.
    WeightExceedsCapacity,
    /// Global capacity is exhausted.
    GlobalOverloaded,
    /// This tenant's capacity is exhausted.
    TenantOverloaded,
    /// Too many distinct tenants currently hold permits.
    TenantTableFull,
    /// The limit is closed.
    Closed,
}

impl fmt::Display for TenantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ZeroCapacity => "tenant and global capacity must be positive",
            Self::ZeroTenantLimit => "tenant table limit must be positive",
            Self::ZeroKeyLimit => "tenant key limit must be positive",
            Self::EmptyTenant => "tenant ID is empty",
            Self::TenantKeyTooLong => "tenant ID exceeds byte limit",
            Self::ZeroWeight => "request weight must be positive",
            Self::WeightExceedsCapacity => "request weight exceeds capacity",
            Self::GlobalOverloaded => "global capacity exhausted",
            Self::TenantOverloaded => "tenant capacity exhausted",
            Self::TenantTableFull => "tenant table is full",
            Self::Closed => "tenant limit closed",
        })
    }
}
impl std::error::Error for TenantError {}
