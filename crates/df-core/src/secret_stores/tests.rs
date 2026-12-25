use secrecy::{ExposeSecret, SecretString};

use super::*;
use crate::testing::FakeSecretStore;

fn r(text: &str) -> SecretRef {
    SecretRef::parse(text).unwrap()
}

fn stores(ttl: Duration, prefix: Option<&str>) -> (SecretStores, FakeSecretStore, FakeSecretStore) {
    let (k8s, bao) = (FakeSecretStore::new(), FakeSecretStore::new());
    let router =
        SecretStoreRouter::new(Arc::new(k8s.clone())).with_store("bao", Arc::new(bao.clone()));
    let generated = GeneratedSecrets::from_config(prefix.map(r).as_ref()).unwrap();
    (SecretStores::new(router, ttl, generated), k8s, bao)
}

#[test]
fn the_default_scheme_is_k8s_without_a_prefix_and_the_prefix_scheme_with_one() {
    let (without, ..) = stores(Duration::ZERO, None);
    assert_eq!(without.default_scheme(), "k8s");
    let (with, ..) = stores(Duration::ZERO, Some("bao://secret/dark-factory"));
    assert_eq!(with.default_scheme(), "bao");
    assert_eq!(with.schemes(), ["k8s", "bao"]);
}

#[test]
fn persona_keys_keep_their_kubernetes_name_or_go_below_the_prefix() {
    let id = PersonaId::new();
    assert_eq!(
        GeneratedSecrets::Kubernetes.persona_key(id),
        r(&format!("k8s://df-persona-key-{id}/id_ed25519"))
    );
    let prefix = GeneratedSecrets::with_prefix(&r("bao://secret/dark-factory")).unwrap();
    assert_eq!(
        prefix.persona_key(id),
        r(&format!("bao://secret/dark-factory/df-persona-key-{id}"))
    );
}

#[tokio::test]
async fn credential_reads_are_cached_and_the_cache_can_be_turned_off() {
    let reference = r("bao://secret/forge#token");
    let (cached, _k8s, bao) = stores(Duration::from_secs(30), None);
    bao.insert(&reference, "v");
    cached.credentials.get(&reference).await.unwrap();
    cached.credentials.get(&reference).await.unwrap();
    assert_eq!(bao.calls().len(), 1);

    let (off, _k8s, bao) = stores(Duration::ZERO, None);
    bao.insert(&reference, "v");
    off.credentials.get(&reference).await.unwrap();
    off.credentials.get(&reference).await.unwrap();
    assert_eq!(bao.calls().len(), 2);
}

#[tokio::test]
async fn a_write_through_direct_makes_the_next_credential_read_ask_the_store() {
    let reference = r("bao://secret/forge#token");
    let (stores, _k8s, bao) = stores(Duration::from_secs(30), None);
    bao.insert(&reference, "old");
    assert_eq!(
        stores
            .credentials
            .get(&reference)
            .await
            .unwrap()
            .expose_secret(),
        "old"
    );
    stores
        .direct
        .replace(&reference, &SecretString::from("new"))
        .await
        .unwrap();
    assert_eq!(
        stores
            .credentials
            .get(&reference)
            .await
            .unwrap()
            .expose_secret(),
        "new"
    );
}

#[test]
fn a_prefix_with_a_field_or_over_512_bytes_cannot_hold_generated_secrets() {
    assert_eq!(
        GeneratedSecrets::with_prefix(&r("bao://secret/df#value")),
        Err(PrefixError::HasField)
    );
    let long = format!("bao://secret/{}", "a".repeat(MAX_PREFIX_BYTES));
    assert_eq!(
        GeneratedSecrets::with_prefix(&r(&long)),
        Err(PrefixError::TooLong)
    );
    let longest = format!("bao://{}", "a".repeat(MAX_PREFIX_BYTES - "bao://".len()));
    assert!(GeneratedSecrets::with_prefix(&r(&longest)).is_ok());
}

fn key_id(n: u32) -> KeyId {
    KeyId::new(n).unwrap()
}

#[test]
fn data_keys_have_their_own_name_in_the_default_store() {
    assert_eq!(
        GeneratedSecrets::Kubernetes.data_key(key_id(1)),
        r("k8s://df-db-key-1/key")
    );
    let prefix = GeneratedSecrets::with_prefix(&r("bao://secret/dark-factory")).unwrap();
    let reference = prefix.data_key(key_id(1));
    assert_eq!(reference, r("bao://secret/dark-factory/df-db-key-1"));
    assert_eq!(reference.field(), None);
}

#[test]
fn the_webhook_receiver_key_has_its_own_name_in_the_default_store() {
    assert_eq!(
        GeneratedSecrets::Kubernetes.webhook_receiver_key(),
        r("k8s://df-webhook-receiver-key/key")
    );
    let prefix = GeneratedSecrets::with_prefix(&r("bao://secret/dark-factory")).unwrap();
    assert_eq!(
        prefix.webhook_receiver_key(),
        r("bao://secret/dark-factory/df-webhook-receiver-key")
    );
}

#[test]
fn a_512_byte_prefix_and_key_id_999999999_give_a_valid_reference() {
    let longest = format!("bao://{}", "a".repeat(MAX_PREFIX_BYTES - "bao://".len()));
    let prefix = GeneratedSecrets::with_prefix(&r(&longest)).unwrap();
    let reference = prefix.data_key(key_id(999_999_999));
    assert!(reference.as_str().ends_with("/df-db-key-999999999"));
    assert!(SecretRef::parse(reference.as_str()).is_ok());
}

#[tokio::test]
async fn data_keys_are_read_through_the_uncached_view() {
    let (stores, k8s, _bao) = stores(Duration::from_secs(30), None);
    let reference = r("k8s://df-db-key-1/key");
    k8s.insert(&reference, "v");
    // A cached read first, then the data key read: it still reaches the store.
    stores.credentials.get(&reference).await.unwrap();
    let (store, data_key) = stores.default_store.data_key(key_id(1));
    assert_eq!(data_key, reference);
    store.get(&data_key).await.unwrap();
    assert_eq!(k8s.calls().len(), 2);
}

#[tokio::test]
async fn generated_secrets_are_read_uncached_and_checks_go_through_the_router() {
    let id = PersonaId::new();
    let (stores, k8s, _bao) = stores(Duration::from_secs(30), None);
    let (store, reference) = stores.default_store.persona_key(id);
    k8s.insert(&reference, "key");
    store.get(&reference).await.unwrap();
    store.get(&reference).await.unwrap();
    assert_eq!(k8s.calls().len(), 2);
    assert!(stores.check(&r("azkv://vault/a")).is_err());
    assert!(stores.check(&r("bao://anything/goes#x")).is_ok());
}
