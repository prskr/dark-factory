//! Shared fixture of the tests of this module: a database, a fake secret store for the data
//! keys, a fake token endpoint and an `oauth` credential with a client.

use std::sync::Arc;
use std::time::Duration;

use df_core::config::DataKeyConfig;
use df_core::sealed::{Algorithm, KeyId};
use df_core::testing::FakeSecretStore;
use df_core::{
    CredentialKind, CredentialRef, DefaultSecretStore, GeneratedSecrets, Principal, UserId,
};
use df_db::catalog::{Actor, CredentialRefInput, save_credential_ref};
use df_db::data_keys::DataKeys;
use df_db::oauth_clients::{self, Client, NewClient};
use df_db::oauth_grants::{self, TokenSet};
use jiff::{SignedDuration, Timestamp};
use secrecy::SecretString;
use sqlx::PgPool;
use uuid::Uuid;

use super::fake::FakeTokenEndpoint;
use super::{INSTANCE_SUBJECT, OAuthGrants};

pub(super) const HOUR: SignedDuration = SignedDuration::from_hours(1);

pub(super) fn minutes(minutes: i64) -> SignedDuration {
    SignedDuration::from_mins(minutes)
}

pub(super) fn secret(text: &str) -> SecretString {
    SecretString::from(text)
}

pub(super) fn key_config(id: u32) -> DataKeyConfig {
    DataKeyConfig {
        id: KeyId::new(id).unwrap(),
        algorithm: Algorithm::XChaCha20Poly1305,
        ..DataKeyConfig::default()
    }
}

pub(super) struct Fixture {
    pub pool: PgPool,
    /// The default secret store: data keys.
    pub key_store: FakeSecretStore,
    /// The store of operator-provided client secrets.
    pub client_secrets: FakeSecretStore,
    pub endpoint: FakeTokenEndpoint,
    pub keys: Arc<DataKeys>,
    pub grants: Arc<OAuthGrants>,
    pub credential: CredentialRef,
    pub client: Client,
}

pub(super) fn new_client(credential: &CredentialRef) -> NewClient {
    NewClient {
        resource: Some("https://mcp.example.com/mcp".into()),
        scopes: vec!["read".into()],
        ..NewClient::public(
            credential.id.as_uuid(),
            "docs-client",
            "https://auth.example.com",
        )
    }
}

impl Fixture {
    /// A public client at `https://auth.example.com/token`, data key 1.
    pub(super) async fn new() -> Self {
        Self::with(key_config(1), |client| client).await
    }

    /// `adjust` changes the client before it is stored; `config` is the data key configuration of
    /// the `OAuthGrants` under test (the client is stored with key 1).
    pub(super) async fn with(
        config: DataKeyConfig,
        adjust: impl FnOnce(NewClient) -> NewClient,
    ) -> Self {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let key_store = FakeSecretStore::new();
        let principal = Principal::human(UserId::new(), "Peter");
        let roles = vec!["board-member".to_string()];
        let credential = save_credential_ref(
            &pool,
            Actor {
                principal: &principal,
                roles: &roles,
            },
            None,
            &CredentialRefInput {
                name: "docs-mcp".into(),
                kind: CredentialKind::OAuth {
                    issuer: None,
                    resource: None,
                },
            },
        )
        .await
        .unwrap();
        let first_keys = Self::keys(&pool, &key_store, key_config(1));
        let client = oauth_clients::create(&pool, &first_keys, &adjust(new_client(&credential)))
            .await
            .unwrap();
        let keys = Arc::new(Self::keys(&pool, &key_store, config));
        let endpoint = FakeTokenEndpoint::new();
        let client_secrets = FakeSecretStore::new();
        let grants = Arc::new(
            OAuthGrants::new(
                pool.clone(),
                Arc::clone(&keys),
                Arc::new(client_secrets.clone()),
                Arc::new(endpoint.clone()),
                false,
            )
            .with_lock_timeout(Duration::from_millis(300)),
        );
        Self {
            pool,
            key_store,
            client_secrets,
            endpoint,
            keys,
            grants,
            credential,
            client,
        }
    }

    fn keys(pool: &PgPool, store: &FakeSecretStore, config: DataKeyConfig) -> DataKeys {
        let store =
            DefaultSecretStore::for_tests(Arc::new(store.clone()), GeneratedSecrets::Kubernetes);
        DataKeys::new(pool.clone(), store, config)
    }

    /// `OAuthGrants` over the same database with `allow_plain_http`.
    pub(super) fn grants_allowing_plain_http(&self) -> OAuthGrants {
        OAuthGrants::new(
            self.pool.clone(),
            Arc::clone(&self.keys),
            Arc::new(self.client_secrets.clone()),
            Arc::new(self.endpoint.clone()),
            true,
        )
    }

    /// Stores the grant of `subject` obtained `age` ago for `lifetime`, sealed with data key 1.
    pub(super) async fn store_for(
        &self,
        subject: &str,
        access: &str,
        refresh: Option<&str>,
        age: SignedDuration,
        lifetime: SignedDuration,
    ) -> Uuid {
        let obtained_at = Timestamp::now() - age;
        let tokens = TokenSet {
            access_token: secret(access),
            refresh_token: refresh.map(secret),
            obtained_at,
            expires_at: obtained_at + lifetime,
            scopes: vec!["read".into()],
        };
        self.store_tokens(subject, &tokens).await
    }

    pub(super) async fn store_tokens(&self, subject: &str, tokens: &TokenSet) -> Uuid {
        let first_keys = Self::keys(&self.pool, &self.key_store, key_config(1));
        let mut conn = self.pool.acquire().await.unwrap();
        oauth_grants::store(&mut conn, &first_keys, self.client.id, subject, tokens)
            .await
            .unwrap()
    }

    /// The `instance` grant: obtained `age` ago, valid for `lifetime` in total.
    pub(super) async fn store(
        &self,
        access: &str,
        refresh: Option<&str>,
        age: SignedDuration,
        lifetime: SignedDuration,
    ) -> Uuid {
        self.store_for(INSTANCE_SUBJECT, access, refresh, age, lifetime)
            .await
    }

    /// A grant that expires in `left` and was valid for `lifetime`.
    pub(super) async fn store_expiring(
        &self,
        access: &str,
        refresh: Option<&str>,
        left: SignedDuration,
        lifetime: SignedDuration,
    ) -> Uuid {
        self.store(access, refresh, lifetime - left, lifetime).await
    }

    /// The decrypted grant.
    pub(super) async fn read(&self, grant: Uuid) -> Option<oauth_grants::Grant> {
        oauth_grants::get(&self.pool, &self.keys, grant)
            .await
            .unwrap()
    }

    /// `algorithm$k=<id>` of the stored access and refresh token.
    pub(super) async fn headers(&self, grant: Uuid) -> (String, Option<String>) {
        sqlx::query_as(
            "SELECT split_part(access_token, '$', 2) || '$' || split_part(access_token, '$', 3),
                    split_part(refresh_token, '$', 2) || '$' || split_part(refresh_token, '$', 3)
             FROM oauth_grants WHERE id = $1",
        )
        .bind(grant)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}
