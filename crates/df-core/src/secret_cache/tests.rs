use std::sync::Arc;

use secrecy::ExposeSecret;
use tokio::sync::Notify;

use super::*;
use crate::testing::FakeSecretStore;

const TTL: Duration = Duration::from_secs(30);

fn r(text: &str) -> SecretRef {
    SecretRef::parse(text).unwrap()
}

/// A clock the test moves.
#[derive(Clone)]
struct TestClock(Arc<Mutex<Instant>>);

impl TestClock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }

    fn clock(&self) -> Clock {
        let now = Arc::clone(&self.0);
        Arc::new(move || *now.lock().unwrap())
    }
}

fn setup(ttl: Duration) -> (Arc<ReadCache>, FakeSecretStore, TestClock) {
    let (fake, clock) = (FakeSecretStore::new(), TestClock::new());
    let cache = ReadCache::with_clock(Arc::new(fake.clone()), ttl, clock.clock());
    (cache, fake, clock)
}

async fn value(store: &Arc<dyn SecretStore>, reference: &SecretRef) -> String {
    store
        .get(reference)
        .await
        .unwrap()
        .expose_secret()
        .to_owned()
}

#[tokio::test]
async fn a_second_read_within_the_lifetime_asks_the_store_once() {
    let (cache, fake, clock) = setup(TTL);
    let (cached, reference) = (cache.cached(), r("bao://secret/forge#token"));
    fake.insert(&reference, "a");
    assert_eq!(value(&cached, &reference).await, "a");
    clock.advance(Duration::from_secs(20));
    assert_eq!(value(&cached, &reference).await, "a");
    assert_eq!(fake.calls().len(), 1);
}

#[tokio::test]
async fn a_read_after_the_lifetime_returns_the_new_value() {
    let (cache, fake, clock) = setup(TTL);
    let (cached, reference) = (cache.cached(), r("bao://secret/forge#token"));
    fake.insert(&reference, "old");
    assert_eq!(value(&cached, &reference).await, "old");
    clock.advance(Duration::from_secs(10));
    fake.insert(&reference, "new");
    clock.advance(Duration::from_secs(21));
    assert_eq!(value(&cached, &reference).await, "new");
}

#[tokio::test]
async fn not_found_and_backend_errors_are_not_cached_and_expired_values_are_no_fallback() {
    let (cache, fake, clock) = setup(TTL);
    let (cached, reference) = (cache.cached(), r("k8s://grants/a"));
    assert!(matches!(
        cached.get(&reference).await,
        Err(SecretError::NotFound(_))
    ));
    fake.insert(&reference, "v");
    assert_eq!(value(&cached, &reference).await, "v");

    clock.advance(TTL);
    fake.insert_error(&reference, SecretError::Backend("down".into()));
    assert!(matches!(
        cached.get(&reference).await,
        Err(SecretError::Backend(_))
    ));
    fake.insert(&reference, "w");
    assert_eq!(value(&cached, &reference).await, "w");
}

#[tokio::test]
async fn an_own_write_through_either_view_makes_the_next_cached_read_ask_the_store() {
    let (cache, fake, _clock) = setup(TTL);
    let (cached, uncached, reference) = (cache.cached(), cache.uncached(), r("k8s://grants/a"));
    fake.insert(&reference, "v1");
    assert_eq!(value(&cached, &reference).await, "v1");

    cached
        .replace(&reference, &SecretString::from("v2"))
        .await
        .unwrap();
    assert_eq!(value(&cached, &reference).await, "v2");

    uncached
        .replace(&reference, &SecretString::from("v3"))
        .await
        .unwrap();
    assert_eq!(value(&cached, &reference).await, "v3");

    uncached.delete(&reference).await.unwrap();
    assert!(cached.get(&reference).await.is_err());
}

#[tokio::test]
async fn a_write_drops_the_entries_of_the_same_value_under_another_spelling() {
    let (cache, fake, _clock) = setup(TTL);
    let (cached, with_field, without) = (
        cache.cached(),
        r("bao://secret/x#value"),
        r("bao://secret/x"),
    );
    fake.insert(&with_field, "old");
    fake.insert(&without, "old");
    assert_eq!(value(&cached, &with_field).await, "old");
    cached
        .replace(&without, &SecretString::from("new"))
        .await
        .unwrap();
    fake.insert(&with_field, "new");
    assert_eq!(value(&cached, &with_field).await, "new");
}

/// A store whose `get` reads, then waits until the test lets it return.
struct Gated {
    inner: FakeSecretStore,
    read: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl SecretStore for Gated {
    fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.inner.check(r)
    }

    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError> {
        let read = self.inner.get(r).await;
        self.read.notify_one();
        self.release.notified().await;
        read
    }

    async fn create_if_absent(
        &self,
        r: &SecretRef,
        value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        self.inner.create_if_absent(r, value).await
    }

    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError> {
        self.inner.replace(r, value).await
    }

    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.inner.delete(r).await
    }
}

#[tokio::test]
async fn a_read_during_a_write_is_not_cached() {
    let (fake, read, release) = (
        FakeSecretStore::new(),
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    );
    let gated = Gated {
        inner: fake.clone(),
        read: Arc::clone(&read),
        release: Arc::clone(&release),
    };
    let cache = ReadCache::new(Arc::new(gated), TTL);
    let (cached, reference) = (cache.cached(), r("k8s://grants/a"));
    fake.insert(&reference, "old");

    let miss = {
        let (cached, reference) = (Arc::clone(&cached), reference.clone());
        tokio::spawn(async move { value(&cached, &reference).await })
    };
    read.notified().await;
    cache
        .uncached()
        .replace(&reference, &SecretString::from("new"))
        .await
        .unwrap();
    release.notify_one();
    assert_eq!(miss.await.unwrap(), "old");

    release.notify_one(); // the next read must reach the store, which waits for this
    assert_eq!(value(&cached, &reference).await, "new");
    assert_eq!(fake.calls().len(), 2);
}

#[tokio::test]
async fn the_uncached_view_never_fills_the_cache() {
    let (cache, fake, _clock) = setup(TTL);
    let (cached, uncached, reference) = (cache.cached(), cache.uncached(), r("k8s://grants/a"));
    fake.insert(&reference, "v");
    value(&uncached, &reference).await;
    value(&uncached, &reference).await;
    assert_eq!(fake.calls().len(), 2);
    value(&cached, &reference).await;
    assert_eq!(fake.calls().len(), 3);
}

#[tokio::test]
async fn a_ttl_of_zero_keeps_no_entries() {
    let (cache, fake, _clock) = setup(Duration::ZERO);
    let (cached, reference) = (cache.cached(), r("k8s://grants/a"));
    fake.insert(&reference, "v");
    value(&cached, &reference).await;
    value(&cached, &reference).await;
    assert_eq!(fake.calls().len(), 2);
}

#[tokio::test]
async fn at_most_1024_entries_are_kept_and_the_oldest_goes_first() {
    let (cache, fake, clock) = setup(TTL);
    let cached = cache.cached();
    for n in 0..=MAX_ENTRIES {
        let reference = r(&format!("k8s://s{n}/k"));
        fake.insert(&reference, "v");
        value(&cached, &reference).await;
        clock.advance(Duration::from_millis(1));
    }
    assert_eq!(cache.entries().values.len(), MAX_ENTRIES);
    assert!(!cache.entries().values.contains_key(&r("k8s://s0/k")));
}

#[test]
fn both_views_pass_check_to_the_inner_store() {
    let (cache, fake, _clock) = setup(TTL);
    fake.reject(&r("k8s://Claude/token"), "lower case");
    for view in [cache.cached(), cache.uncached()] {
        assert!(view.check(&r("k8s://Claude/token")).is_err());
        assert!(view.check(&r("k8s://claude/token")).is_ok());
    }
}
