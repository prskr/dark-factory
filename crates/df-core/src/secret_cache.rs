//! A read cache in front of the secret stores (ADR-0067, design D6).
//!
//! One [`ReadCache`] hands out two views of the same entries: the cached view serves reads from
//! the cache; the uncached view always asks the store and never fills the cache. Writes through
//! either view drop the affected entries.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use secrecy::SecretString;

use crate::seams::{SecretError, SecretStore};
use crate::secret_ref::SecretRef;

/// Most entries kept; the oldest one is dropped to make room.
const MAX_ENTRIES: usize = 1024;

type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

#[derive(Default)]
struct Entries {
    values: HashMap<SecretRef, (Instant, SecretString)>,
    /// Counts the starts and ends of writes: a read that sees it change must not be cached.
    writes: u64,
}

impl Entries {
    /// Drops every entry with the scheme and path of `r`, whatever the field: a store may treat
    /// `bao://secret/x` and `bao://secret/x#value` as one value.
    fn drop_value(&mut self, r: &SecretRef) {
        self.values
            .retain(|k, _| k.scheme() != r.scheme() || k.path() != r.path());
    }
}

/// The cache. Create it with [`ReadCache::new`] and use [`ReadCache::cached`] and
/// [`ReadCache::uncached`].
pub struct ReadCache {
    inner: Arc<dyn SecretStore>,
    ttl: Duration,
    clock: Clock,
    entries: Mutex<Entries>,
}

impl ReadCache {
    /// A cache in front of `inner`; a `ttl` of zero keeps no entries.
    pub fn new(inner: Arc<dyn SecretStore>, ttl: Duration) -> Arc<Self> {
        Self::aging_with(inner, ttl, Arc::new(Instant::now))
    }

    /// Like [`ReadCache::new`] with the clock that ages entries, for tests.
    #[cfg(any(test, feature = "test-util"))]
    pub fn with_clock(inner: Arc<dyn SecretStore>, ttl: Duration, clock: Clock) -> Arc<Self> {
        Self::aging_with(inner, ttl, clock)
    }

    fn aging_with(inner: Arc<dyn SecretStore>, ttl: Duration, clock: Clock) -> Arc<Self> {
        Arc::new(Self {
            inner,
            ttl,
            clock,
            entries: Mutex::new(Entries::default()),
        })
    }

    /// The view that serves reads from the cache.
    pub fn cached(self: &Arc<Self>) -> Arc<dyn SecretStore> {
        Arc::new(View {
            cache: Arc::clone(self),
            cached: true,
        })
    }

    /// The view that always asks the store.
    pub fn uncached(self: &Arc<Self>) -> Arc<dyn SecretStore> {
        Arc::new(View {
            cache: Arc::clone(self),
            cached: false,
        })
    }

    fn entries(&self) -> MutexGuard<'_, Entries> {
        self.entries
            .lock()
            .expect("the cache lock is never poisoned")
    }

    /// The fresh value of `r` and the write counter at the time, to pass to [`Self::fill`].
    fn lookup(&self, r: &SecretRef) -> (Option<SecretString>, u64) {
        let now = (self.clock)();
        let mut entries = self.entries();
        let fresh = match entries.values.get(r) {
            Some((read_at, value)) if now.saturating_duration_since(*read_at) < self.ttl => {
                Some(value.clone())
            }
            Some(_) => {
                entries.values.remove(r);
                None
            }
            None => None,
        };
        (fresh, entries.writes)
    }

    /// Keeps `value` unless a write started or ended since `writes_before`.
    fn fill(&self, r: &SecretRef, value: &SecretString, writes_before: u64) {
        let now = (self.clock)();
        let mut entries = self.entries();
        if entries.writes != writes_before {
            return;
        }
        if entries.values.len() >= MAX_ENTRIES
            && !entries.values.contains_key(r)
            && let Some(oldest) = entries
                .values
                .iter()
                .min_by_key(|(_, (read_at, _))| *read_at)
                .map(|(k, _)| k.clone())
        {
            entries.values.remove(&oldest);
        }
        entries.values.insert(r.clone(), (now, value.clone()));
    }

    /// Runs the write `op` with the affected entries dropped before and after it.
    async fn write<T>(
        &self,
        r: &SecretRef,
        op: impl Future<Output = Result<T, SecretError>>,
    ) -> Result<T, SecretError> {
        self.invalidate(r);
        let result = op.await;
        self.invalidate(r);
        result
    }

    /// Counts a start or an end of a write and drops the entries it affects.
    fn invalidate(&self, r: &SecretRef) {
        let mut entries = self.entries();
        entries.writes += 1;
        entries.drop_value(r);
    }
}

struct View {
    cache: Arc<ReadCache>,
    cached: bool,
}

#[async_trait]
impl SecretStore for View {
    fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.cache.inner.check(r)
    }

    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError> {
        let cache = &self.cache;
        if !self.cached || cache.ttl.is_zero() {
            return cache.inner.get(r).await;
        }
        let (fresh, writes) = cache.lookup(r);
        if let Some(value) = fresh {
            return Ok(value);
        }
        let value = cache.inner.get(r).await?;
        cache.fill(r, &value, writes);
        Ok(value)
    }

    async fn create_if_absent(
        &self,
        r: &SecretRef,
        value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        self.cache
            .write(r, self.cache.inner.create_if_absent(r, value))
            .await
    }

    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError> {
        self.cache
            .write(r, self.cache.inner.replace(r, value))
            .await
    }

    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.cache.write(r, self.cache.inner.delete(r)).await
    }
}

#[cfg(test)]
mod tests;
