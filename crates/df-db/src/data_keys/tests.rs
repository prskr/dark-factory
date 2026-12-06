use std::sync::Arc;
use std::time::Duration;

use df_core::sealed::Algorithm;
use df_core::testing::FakeSecretStore;
use df_core::{GeneratedSecrets, SecretRef, SecretStoreRouter, SecretStores};
use jiff::{SignedDuration, Timestamp};
use secrecy::ExposeSecret;

use super::*;
use crate::oauth_clients::{self, Client, ClientSecret, NewClient, TokenEndpointAuth};
use crate::oauth_grants;
use crate::oauth_testing::{
    SEALED_SHAPE, config, default_store, key_id, keys, oauth_credential, public_client, secret,
    tokens,
};

const HOUR: SignedDuration = SignedDuration::from_hours(1);

fn reference(id: u32) -> SecretRef {
    GeneratedSecrets::Kubernetes.data_key(key_id(id))
}

fn hex(byte: char) -> String {
    byte.to_string().repeat(64)
}

struct Fixture {
    pool: PgPool,
    fake: FakeSecretStore,
    client: Client,
}

impl Fixture {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let fake = FakeSecretStore::new();
        let credential = oauth_credential(&pool, "docs").await;
        let client = oauth_clients::create(&pool, &keys(&pool, &fake), &public_client(credential))
            .await
            .unwrap();
        Self { pool, fake, client }
    }

    fn keys(&self, id: u32, algorithm: Algorithm) -> DataKeys {
        DataKeys::new(
            self.pool.clone(),
            default_store(&self.fake),
            config(id, algorithm),
        )
    }

    async fn store(&self, keys: &DataKeys, subject: &str) -> Uuid {
        let mut conn = self.pool.acquire().await.unwrap();
        let set = tokens("access", Some("refresh"), Timestamp::now(), HOUR);
        oauth_grants::store(&mut conn, keys, self.client.id, subject, &set)
            .await
            .unwrap()
    }

    async fn stored_header(&self, subject: &str) -> String {
        sqlx::query_scalar("SELECT split_part(access_token, '$', 2) || '$' || split_part(access_token, '$', 3) FROM oauth_grants WHERE subject = $1")
            .bind(subject)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn counts(&self) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM oauth_grants), (SELECT count(*) FROM oauth_clients)",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn check(&self, config: DataKeyConfig) -> Result<DataKeys, DataKeyError> {
        DataKeys::check(&self.pool, &default_store(&self.fake), config).await
    }
}

fn discard(id: u32, listed: &[u32]) -> DataKeyConfig {
    DataKeyConfig {
        discard_unreadable: listed.iter().map(|id| key_id(*id)).collect(),
        ..config(id, Algorithm::XChaCha20Poly1305)
    }
}

// ---------------------------------------------------------------------------------------------
// Creating and reading keys

#[tokio::test]
async fn the_first_grant_creates_data_key_1_in_the_default_store_and_opens_with_it() {
    let f = Fixture::new().await;
    let keys = f.keys(1, Algorithm::XChaCha20Poly1305);

    let id = f.store(&keys, "instance").await;

    let created = f.fake.created();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].0.as_str(), "k8s://df-db-key-1/key");
    assert_eq!(created[0].1.expose_secret().len(), 64);
    let key = DataKey::from_hex(key_id(1), Algorithm::XChaCha20Poly1305, &created[0].1).unwrap();
    let sealed: String = sqlx::query_scalar("SELECT access_token FROM oauth_grants WHERE id = $1")
        .bind(id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let parts = grant_key(f.client.id, "instance");
    let place = Place {
        table: "oauth_grants",
        key: &[&parts[0], &parts[1]],
        column: "access_token",
    };
    assert_eq!(key.open(&place, &sealed).unwrap().expose_secret(), "access");
}

#[tokio::test]
async fn the_default_configuration_seals_with_key_1_and_xchacha20poly1305() {
    let f = Fixture::new().await;
    let keys = DataKeys::new(
        f.pool.clone(),
        default_store(&f.fake),
        DataKeyConfig::default(),
    );
    f.store(&keys, "instance").await;
    let sealed: String = sqlx::query_scalar("SELECT access_token FROM oauth_grants")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert!(sealed.starts_with("$xchacha20poly1305$k=1$"), "{sealed}");
}

#[tokio::test]
async fn a_data_key_in_openbao_is_created_below_the_generated_prefix() {
    let f = Fixture::new().await;
    let prefix = SecretRef::parse("bao://secret/dark-factory").unwrap();
    let store = DefaultSecretStore::for_tests(
        Arc::new(f.fake.clone()),
        GeneratedSecrets::with_prefix(&prefix).unwrap(),
    );
    let keys = DataKeys::new(f.pool.clone(), store, DataKeyConfig::default());

    f.store(&keys, "instance").await;

    assert_eq!(
        f.fake.created()[0].0.as_str(),
        "bao://secret/dark-factory/df-db-key-1"
    );
}

#[tokio::test]
async fn two_replicas_writing_their_first_grant_use_the_key_stored_first() {
    let f = Fixture::new().await;
    let (a, b) = (
        f.keys(1, Algorithm::XChaCha20Poly1305),
        f.keys(1, Algorithm::XChaCha20Poly1305),
    );

    tokio::join!(f.store(&a, "a"), f.store(&b, "b"));

    assert_eq!(f.fake.created().len(), 1);
    // Both open with the one key.
    for (keys, subject) in [(&a, "a"), (&b, "b")] {
        let id = oauth_grants::find(&f.pool, f.client.id, subject)
            .await
            .unwrap()
            .unwrap();
        let grant = oauth_grants::get(&f.pool, keys, id).await.unwrap().unwrap();
        assert_eq!(grant.tokens.access_token.expose_secret(), "access");
    }
}

#[tokio::test]
async fn a_key_lost_while_a_replica_runs_is_not_replaced() {
    let f = Fixture::new().await;
    let early = f
        .check(config(1, Algorithm::XChaCha20Poly1305))
        .await
        .unwrap();
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "other")
        .await;
    f.fake.remove(&reference(1));
    let created_before = f.fake.created().len();

    let error = early.current().await.unwrap_err();

    assert!(
        error.to_string().contains("k8s://df-db-key-1/key"),
        "{error}"
    );
    assert_eq!(f.fake.created().len(), created_before, "no new data key");
}

#[tokio::test]
async fn old_rows_stay_readable_and_a_refresh_after_rotation_writes_the_new_key() {
    let f = Fixture::new().await;
    let old = f.keys(1, Algorithm::XChaCha20Poly1305);
    let id = f.store(&old, "instance").await;
    let rotated = f.keys(2, Algorithm::XChaCha20Poly1305);

    let grant = oauth_grants::get(&f.pool, &rotated, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(grant.tokens.access_token.expose_secret(), "access");
    assert_eq!(f.stored_header("instance").await, "xchacha20poly1305$k=1");

    let mut conn = f.pool.acquire().await.unwrap();
    let refreshed = tokens("new-access", Some("new-refresh"), Timestamp::now(), HOUR);
    oauth_grants::update_refreshed(&mut conn, &rotated, &grant, &refreshed)
        .await
        .unwrap();

    assert_eq!(f.stored_header("instance").await, "xchacha20poly1305$k=2");
    assert_eq!(
        f.fake.created().last().unwrap().0.as_str(),
        "k8s://df-db-key-2/key"
    );
    let again = oauth_grants::get(&f.pool, &rotated, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.tokens.access_token.expose_secret(), "new-access");
}

#[tokio::test]
async fn a_header_with_another_algorithm_than_the_recorded_one_is_wrong_key() {
    let f = Fixture::new().await;
    let keys = f.keys(1, Algorithm::XChaCha20Poly1305);
    keys.current().await.unwrap();

    let error = keys
        .for_header(&Header {
            algorithm: Algorithm::Aes256Gcm,
            key_id: key_id(1),
        })
        .await
        .unwrap_err();

    assert!(
        matches!(error, DataKeyError::Seal(SealError::WrongKey { .. })),
        "{error}"
    );
}

#[tokio::test]
async fn a_slow_store_read_of_one_key_does_not_block_a_key_that_is_loaded() {
    let f = Fixture::new().await;
    let keys = Arc::new(f.keys(1, Algorithm::XChaCha20Poly1305));
    keys.current().await.unwrap();
    f.fake.insert(&reference(2), hex('e'));
    let gate = f.fake.hold_get(&reference(2));
    let slow = tokio::spawn({
        let keys = Arc::clone(&keys);
        async move {
            keys.for_header(&Header {
                algorithm: Algorithm::XChaCha20Poly1305,
                key_id: key_id(2),
            })
            .await
            .map(|_key| ())
        }
    });
    gate.entered().await;

    // The read of key 2 is held in the store: key 1 must still be served.
    let loaded = tokio::time::timeout(
        Duration::from_secs(10),
        keys.for_header(&Header {
            algorithm: Algorithm::XChaCha20Poly1305,
            key_id: key_id(1),
        }),
    )
    .await;

    assert!(loaded.is_ok(), "the loaded key waited for the slow read");
    gate.release();
    slow.await.unwrap().unwrap();
}

// ---------------------------------------------------------------------------------------------
// The start-up check

#[tokio::test]
async fn nothing_encrypted_means_no_secret_store_call() {
    let f = Fixture::new().await;

    f.check(DataKeyConfig::default()).await.unwrap();

    assert!(f.fake.calls().is_empty());
}

#[tokio::test]
async fn the_right_key_starts_and_a_few_damaged_rows_do_not_stop_it() {
    let f = Fixture::new().await;
    let keys = f.keys(1, Algorithm::XChaCha20Poly1305);
    f.store(&keys, "a").await;
    f.store(&keys, "b").await;
    f.check(DataKeyConfig::default()).await.unwrap();

    // The newest row damaged: the second newest still opens.
    sqlx::query("UPDATE oauth_grants SET access_token = $1, refresh_token = NULL, updated_at = now() + interval '1 minute' WHERE subject = 'b'")
        .bind(SEALED_SHAPE)
        .execute(&f.pool)
        .await
        .unwrap();
    f.check(DataKeyConfig::default()).await.unwrap();
}

#[tokio::test]
async fn a_key_replaced_within_the_cache_time_is_read_from_the_store() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "instance")
        .await;
    let router = SecretStoreRouter::new(Arc::new(f.fake.clone()));
    let stores = SecretStores::new(
        router,
        Duration::from_secs(300),
        GeneratedSecrets::Kubernetes,
    );
    // The cached view reads key 1, then the value is replaced.
    stores.credentials.get(&reference(1)).await.unwrap();
    let old = f.fake.created()[0].1.expose_secret().to_owned();
    f.fake.insert(&reference(1), hex('a'));
    assert_ne!(old, hex('a'));

    let error = DataKeys::check(&f.pool, &stores.default_store, DataKeyConfig::default())
        .await
        .err()
        .expect("the replaced value does not open the grant");

    assert!(
        error.to_string().contains("key ID 1") || error.to_string().contains("data key 1"),
        "{error}"
    );
    // Restoring the old value makes the check pass: it reads through to the store both times.
    f.fake.insert(&reference(1), old);
    DataKeys::check(&f.pool, &stores.default_store, DataKeyConfig::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_lost_data_key_refuses_to_start_naming_the_key_and_creates_none() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "instance")
        .await;
    f.fake.remove(&reference(1));
    let created = f.fake.created().len();

    let error = f
        .check(DataKeyConfig::default())
        .await
        .err()
        .unwrap()
        .to_string();

    assert!(error.contains("data key 1"), "{error}");
    assert!(error.contains("k8s://df-db-key-1/key"), "{error}");
    assert!(error.contains("discardUnreadable"), "{error}");
    assert_eq!(f.fake.created().len(), created);
}

#[tokio::test]
async fn a_wrong_data_key_refuses_to_start_naming_the_key_and_its_grants() {
    let f = Fixture::new().await;
    let keys = f.keys(1, Algorithm::XChaCha20Poly1305);
    f.store(&keys, "a").await;
    f.store(&keys, "b").await;
    f.fake.insert(&reference(1), hex('c'));

    let error = f
        .check(DataKeyConfig::default())
        .await
        .err()
        .unwrap()
        .to_string();

    assert!(error.contains("data key 1"), "{error}");
    assert!(error.contains("2 grant"), "{error}");
}

#[tokio::test]
async fn a_default_store_changed_without_copying_names_the_new_reference() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "instance")
        .await;
    let prefix = SecretRef::parse("bao://secret/dark-factory").unwrap();
    let moved = DefaultSecretStore::for_tests(
        Arc::new(f.fake.clone()),
        GeneratedSecrets::with_prefix(&prefix).unwrap(),
    );

    let error = DataKeys::check(&f.pool, &moved, DataKeyConfig::default())
        .await
        .err()
        .unwrap()
        .to_string();

    assert!(error.contains("data key 1"), "{error}");
    assert!(
        error.contains("bao://secret/dark-factory/df-db-key-1"),
        "{error}"
    );
}

#[tokio::test]
async fn a_store_outage_is_never_discarded() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "instance")
        .await;
    f.fake
        .insert_error(&reference(1), SecretError::Backend("store down".into()));

    let error = f.check(discard(2, &[1])).await.err().unwrap().to_string();

    assert!(error.contains("store down"), "{error}");
    assert!(f.fake.deleted().is_empty());
    assert_eq!(f.counts().await.0, 1);
}

#[tokio::test]
async fn only_a_registered_client_secret_that_does_not_open_refuses_to_start() {
    let f = Fixture::new().await;
    let credential = oauth_credential(&f.pool, "registered").await;
    let new = NewClient {
        auth: TokenEndpointAuth::Basic,
        secret: ClientSecret::Registered(secret("registered-secret")),
        ..public_client(credential)
    };
    let keys = f.keys(1, Algorithm::XChaCha20Poly1305);
    oauth_clients::create(&f.pool, &keys, &new).await.unwrap();
    sqlx::query("DELETE FROM oauth_grants")
        .execute(&f.pool)
        .await
        .unwrap();
    f.fake.insert(&reference(1), hex('d'));

    let error = f
        .check(DataKeyConfig::default())
        .await
        .err()
        .unwrap()
        .to_string();

    assert!(error.contains("data key 1"), "{error}");
    assert!(error.contains("1 OAuth client"), "{error}");
}

#[tokio::test]
async fn another_algorithm_for_the_configured_key_id_names_data_key_id() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "instance")
        .await;

    let error = f
        .check(config(1, Algorithm::Aes256Gcm))
        .await
        .err()
        .unwrap()
        .to_string();

    assert!(error.contains("`dataKey.id`"), "{error}");
}

#[tokio::test]
async fn an_old_key_id_with_two_algorithms_refuses_to_start_naming_the_key_id() {
    let f = Fixture::new().await;
    for (subject, header) in [("a", "xchacha20poly1305"), ("b", "aes-256-gcm")] {
        sqlx::query(
            "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, obtained_at, expires_at)
             VALUES (gen_random_uuid(), $1, $2, '$' || $3 || '$k=1$AAAA$AAAA', now(), now() + interval '1 hour')",
        )
        .bind(f.client.id)
        .bind(subject)
        .bind(header)
        .execute(&f.pool)
        .await
        .unwrap();
    }

    let error = f
        .check(config(3, Algorithm::XChaCha20Poly1305))
        .await
        .err()
        .unwrap()
        .to_string();

    assert!(error.contains("key ID 1"), "{error}");
}

// ---------------------------------------------------------------------------------------------
// Discard

/// Grants sealed with key 1 and key 2, then key 1 lost.
async fn key_1_lost_with_grants_of_both_keys(f: &Fixture) {
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "old")
        .await;
    f.store(&f.keys(2, Algorithm::XChaCha20Poly1305), "new")
        .await;
    f.fake.remove(&reference(1));
}

#[tokio::test]
async fn a_listed_unreadable_key_is_deleted_with_its_grants_and_the_others_stay() {
    let f = Fixture::new().await;
    key_1_lost_with_grants_of_both_keys(&f).await;

    f.check(discard(2, &[1])).await.unwrap();

    assert_eq!(f.fake.deleted(), vec![reference(1)]);
    assert_eq!(f.counts().await.0, 1);
    assert_eq!(f.stored_header("new").await, "xchacha20poly1305$k=2");
}

/// Task 3.5 / design D5: discarding the data key of a grant raises `config_version` of the MCP
/// servers that use its credential and publishes a policy notification.
#[tokio::test]
async fn discarding_a_data_key_raises_the_config_version_of_the_servers_of_the_lost_grant_and_publishes()
 {
    let f = Fixture::new().await;
    key_1_lost_with_grants_of_both_keys(&f).await;
    let principal = df_core::Principal::human(df_core::UserId::new(), "Peter");
    let roles = vec!["board-member".to_owned()];
    let server = crate::mcp_servers::save_mcp_server(
        &f.pool,
        crate::catalog::Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &crate::mcp_servers::McpServerInput {
            name: "docs".into(),
            url: "https://mcp.example.com/mcp".into(),
            credential_ref_id: f.client.credential_ref_id,
            scheme: df_core::mcp::McpCredentialScheme::Bearer,
            private_network: false,
        },
    )
    .await
    .unwrap();
    let notifier = crate::Notifier::start(&f.pool).await.unwrap();
    let mut updates = notifier.subscribe();

    f.check(discard(2, &[1])).await.unwrap();

    let after = crate::mcp_servers::get_mcp_server(&f.pool, server.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.config_version, server.config_version + 1);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if updates.recv().await.unwrap() == crate::Notification::EgressPolicy {
                return;
            }
        }
    })
    .await
    .expect("a policy notification");
}

#[tokio::test]
async fn the_discarded_key_id_cannot_be_the_current_key_and_nothing_is_deleted() {
    let f = Fixture::new().await;
    key_1_lost_with_grants_of_both_keys(&f).await;

    let error = f.check(discard(1, &[1])).await.err().unwrap().to_string();

    assert!(error.contains("`dataKey.id`"), "{error}");
    assert!(f.fake.deleted().is_empty());
    assert_eq!(f.counts().await.0, 2);
}

#[tokio::test]
async fn a_listed_key_that_still_opens_changes_nothing() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "instance")
        .await;

    f.check(discard(2, &[1])).await.unwrap();

    assert!(f.fake.deleted().is_empty());
    assert_eq!(f.counts().await.0, 1);
}

#[tokio::test]
async fn a_refused_delete_stops_the_start_and_keeps_the_rows() {
    let f = Fixture::new().await;
    key_1_lost_with_grants_of_both_keys(&f).await;
    f.fake
        .fail_delete(Some(SecretError::Backend("no permission".into())));

    let error = f.check(discard(2, &[1])).await.err().unwrap().to_string();

    assert!(error.contains("no permission"), "{error}");
    assert_eq!(f.counts().await.0, 2);
}

#[tokio::test]
async fn a_discarded_registered_client_takes_its_grants_and_leaves_the_credential() {
    let f = Fixture::new().await;
    let credential = oauth_credential(&f.pool, "registered").await;
    let new = NewClient {
        auth: TokenEndpointAuth::Basic,
        secret: ClientSecret::Registered(secret("registered-secret")),
        ..public_client(credential)
    };
    let client = oauth_clients::create(&f.pool, &f.keys(1, Algorithm::XChaCha20Poly1305), &new)
        .await
        .unwrap();
    let mut conn = f.pool.acquire().await.unwrap();
    let set = tokens("a", None, Timestamp::now(), HOUR);
    oauth_grants::store(
        &mut conn,
        &f.keys(2, Algorithm::XChaCha20Poly1305),
        client.id,
        "instance",
        &set,
    )
    .await
    .unwrap();
    drop(conn);
    f.fake.remove(&reference(1));

    f.check(discard(2, &[1])).await.unwrap();

    assert!(
        oauth_clients::get(&f.pool, client.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        f.counts().await,
        (0, 1),
        "the other client stays, the grant went with its client"
    );
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM credential_refs WHERE id = $1")
        .bind(credential)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(kept, 1);
}

/// Scenario "Data key discarded": the credential references of the discarded grants and of the
/// deleted clients need authorization, also the one whose client row is gone.
#[tokio::test]
async fn a_discard_marks_the_credentials_of_its_grants_and_of_its_deleted_clients() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "instance")
        .await;
    let registered = oauth_credential(&f.pool, "registered").await;
    let new = NewClient {
        auth: TokenEndpointAuth::Basic,
        secret: ClientSecret::Registered(secret("registered-secret")),
        ..public_client(registered)
    };
    let client = oauth_clients::create(&f.pool, &f.keys(1, Algorithm::XChaCha20Poly1305), &new)
        .await
        .unwrap();
    let untouched = oauth_credential(&f.pool, "untouched").await;
    f.fake.remove(&reference(1));

    f.check(discard(2, &[1])).await.unwrap();

    assert!(
        oauth_clients::get(&f.pool, client.id)
            .await
            .unwrap()
            .is_none()
    );
    let marks: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT name, authorization_needed_reason FROM credential_refs ORDER BY name",
    )
    .fetch_all(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        marks,
        [
            ("docs".to_owned(), Some("key-discarded".to_owned())),
            ("registered".to_owned(), Some("key-discarded".to_owned())),
            ("untouched".to_owned(), None),
        ],
        "{untouched}"
    );
}

#[tokio::test]
async fn a_new_key_is_created_after_a_discard() {
    let f = Fixture::new().await;
    f.store(&f.keys(1, Algorithm::XChaCha20Poly1305), "old")
        .await;
    f.fake.remove(&reference(1));
    let keys = f.check(discard(2, &[1])).await.unwrap();

    f.store(&keys, "again").await;

    assert_eq!(
        f.fake.created().last().unwrap().0.as_str(),
        "k8s://df-db-key-2/key"
    );
    assert_eq!(f.stored_header("again").await, "xchacha20poly1305$k=2");
}

#[tokio::test]
async fn the_setting_warns_at_every_start_while_it_is_set() {
    let f = Fixture::new().await;
    f.store(&f.keys(2, Algorithm::XChaCha20Poly1305), "instance")
        .await;
    let (logs, _guard) = df_telemetry::testing::capture("warn");

    f.check(discard(2, &[1])).await.unwrap();

    let text = logs.text();
    assert_eq!(text.matches("discardUnreadable").count(), 1, "{text}");
    assert!(text.contains("\"key_ids\":\"1\""), "{text}");
    let (quiet, _guard) = df_telemetry::testing::capture("warn");
    f.check(discard(2, &[])).await.unwrap();
    assert!(!quiet.text().contains("discardUnreadable"));
}
