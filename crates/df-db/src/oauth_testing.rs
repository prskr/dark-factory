//! Fixtures of the tests of OAuth clients, grants and data keys.

use std::sync::Arc;

use df_core::config::DataKeyConfig;
use df_core::sealed::{Algorithm, KeyId};
use df_core::testing::FakeSecretStore;
use df_core::{DefaultSecretStore, GeneratedSecrets};
use jiff::{SignedDuration, Timestamp};
use secrecy::SecretString;
use sqlx::PgPool;
use uuid::Uuid;

use crate::data_keys::DataKeys;
use crate::oauth_clients::NewClient;
use crate::oauth_grants::TokenSet;

/// A sealed-looking value that passes the CHECK constraints but opens with no key.
pub(crate) const SEALED_SHAPE: &str = "$xchacha20poly1305$k=1$AAAA$AAAA";

pub(crate) fn key_id(id: u32) -> KeyId {
    KeyId::new(id).unwrap()
}

pub(crate) fn config(id: u32, algorithm: Algorithm) -> DataKeyConfig {
    DataKeyConfig {
        id: key_id(id),
        algorithm,
        ..DataKeyConfig::default()
    }
}

/// `fake` as the default secret store with the Kubernetes names.
pub(crate) fn default_store(fake: &FakeSecretStore) -> DefaultSecretStore {
    DefaultSecretStore::for_tests(Arc::new(fake.clone()), GeneratedSecrets::Kubernetes)
}

/// Data keys over `fake`, with the default configuration (key ID 1, `xchacha20poly1305`).
pub(crate) fn keys(pool: &PgPool, fake: &FakeSecretStore) -> DataKeys {
    DataKeys::new(pool.clone(), default_store(fake), DataKeyConfig::default())
}

/// An `oauth` credential reference, inserted as raw SQL.
pub(crate) async fn oauth_credential(pool: &PgPool, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO credential_refs (id, name, kind, secret_ref) VALUES ($1, $2, 'oauth', NULL)",
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// A public client with a resource.
pub(crate) fn public_client(credential: Uuid) -> NewClient {
    NewClient {
        resource: Some("https://mcp.example.com/mcp".into()),
        scopes: vec!["read".into()],
        ..NewClient::public(credential, "docs-client", "https://auth.example.com/token")
    }
}

pub(crate) fn secret(text: &str) -> SecretString {
    SecretString::from(text)
}

/// Tokens obtained at `obtained_at`, valid for `lifetime`.
pub(crate) fn tokens(
    access: &str,
    refresh: Option<&str>,
    obtained_at: Timestamp,
    lifetime: SignedDuration,
) -> TokenSet {
    TokenSet {
        access_token: secret(access),
        refresh_token: refresh.map(secret),
        obtained_at,
        expires_at: obtained_at + lifetime,
        scopes: vec!["read".into()],
    }
}
