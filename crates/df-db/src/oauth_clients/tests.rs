use df_core::SecretRef;
use df_core::sealed::Algorithm;
use df_core::testing::FakeSecretStore;
use secrecy::ExposeSecret;

use super::*;
use crate::data_keys::DataKeys;
use crate::oauth_testing::{config, default_store, keys, oauth_credential, public_client, secret};

async fn stored_columns(pool: &PgPool, id: Uuid) -> (Option<String>, Option<String>) {
    sqlx::query_as("SELECT client_secret_ref, client_secret FROM oauth_clients WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_issuer_with_a_trailing_slash_and_the_new_columns_read_back_as_written() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "mcp").await;
    let new = NewClient {
        issuer: "https://tenant.idp.example/".to_owned(),
        resource: Some("https://mcp.example.com/mcp/".to_owned()),
        block_private_addresses: true,
        ..public_client(credential)
    };

    let created = create_unsealed(&pool, &new).await.unwrap();

    let read = get_by_credential(&pool, credential).await.unwrap().unwrap();
    assert_eq!(read, created);
    assert_eq!(read.issuer, "https://tenant.idp.example/");
    assert_eq!(
        read.resource.as_deref(),
        Some("https://mcp.example.com/mcp/")
    );
    assert!(read.block_private_addresses);
    assert_eq!(read.grant_type, GrantType::AuthorizationCode);
}

#[tokio::test]
async fn an_operators_client_secret_stays_in_the_secret_store() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fake = FakeSecretStore::new();
    let credential = oauth_credential(&pool, "forgejo-app").await;
    let reference = SecretRef::parse("k8s://forgejo-app/client-secret").unwrap();
    let new = NewClient {
        auth: TokenEndpointAuth::Basic,
        secret: ClientSecret::Reference(reference.clone()),
        ..public_client(credential)
    };

    let client = create(&pool, &keys(&pool, &fake), &new).await.unwrap();

    assert_eq!(client.secret, StoredSecret::Reference(reference));
    let (stored_ref, sealed) = stored_columns(&pool, client.id).await;
    assert_eq!(
        stored_ref.as_deref(),
        Some("k8s://forgejo-app/client-secret")
    );
    assert_eq!(sealed, None);
    assert!(fake.calls().is_empty(), "no data key is needed");
}

#[tokio::test]
async fn a_registered_client_secret_is_encrypted_and_opens_to_the_secret() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fake = FakeSecretStore::new();
    let keys = keys(&pool, &fake);
    let credential = oauth_credential(&pool, "docs").await;
    let new = NewClient {
        auth: TokenEndpointAuth::Post,
        secret: ClientSecret::Registered(secret("s3cr3t-value")),
        ..public_client(credential)
    };

    let client = create(&pool, &keys, &new).await.unwrap();

    let (stored_ref, sealed) = stored_columns(&pool, client.id).await;
    let sealed = sealed.unwrap();
    assert_eq!(stored_ref, None);
    assert!(sealed.starts_with("$xchacha20poly1305$k=1$"), "{sealed}");
    assert!(!sealed.contains("s3cr3t-value"));
    let opened = open_secret(&keys, &client).await.unwrap().unwrap();
    assert_eq!(opened.expose_secret(), "s3cr3t-value");
    assert_eq!(
        fake.created().len(),
        1,
        "the first sealed value created data key 1"
    );
}

#[tokio::test]
async fn resource_and_endpoint_read_back_by_id_and_by_credential() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fake = FakeSecretStore::new();
    let credential = oauth_credential(&pool, "docs").await;
    let created = create(&pool, &keys(&pool, &fake), &public_client(credential))
        .await
        .unwrap();

    assert_eq!(
        created.resource.as_deref(),
        Some("https://mcp.example.com/mcp")
    );
    assert_eq!(get(&pool, created.id).await.unwrap().unwrap(), created);
    assert_eq!(
        get_by_credential(&pool, credential).await.unwrap().unwrap(),
        created
    );
    assert!(
        get_by_credential(&pool, Uuid::now_v7())
            .await
            .unwrap()
            .is_none()
    );
    let summaries = summaries(&pool).await.unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].credential_ref_id, credential);
}

#[tokio::test]
async fn resealing_moves_a_registered_client_secret_to_the_current_key() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fake = FakeSecretStore::new();
    let credential = oauth_credential(&pool, "docs").await;
    let new = NewClient {
        auth: TokenEndpointAuth::Basic,
        secret: ClientSecret::Registered(secret("s3cr3t-value")),
        ..public_client(credential)
    };
    let client = create(&pool, &keys(&pool, &fake), &new).await.unwrap();

    let rotated = DataKeys::new(
        pool.clone(),
        default_store(&fake),
        config(2, Algorithm::XChaCha20Poly1305),
    );
    let mut tx = pool.begin().await.unwrap();
    assert!(
        reseal_client_secret(&mut tx, &rotated, client.id)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    let again = {
        let mut tx = pool.begin().await.unwrap();
        reseal_client_secret(&mut tx, &rotated, client.id)
            .await
            .unwrap()
    };

    let (_, sealed) = stored_columns(&pool, client.id).await;
    assert!(sealed.unwrap().starts_with("$xchacha20poly1305$k=2$"));
    assert!(!again, "a value on the current key stays");
    let moved = get(&pool, client.id).await.unwrap().unwrap();
    let opened = open_secret(&rotated, &moved).await.unwrap().unwrap();
    assert_eq!(opened.expose_secret(), "s3cr3t-value");
}

#[tokio::test]
async fn deleting_a_client_reports_whether_it_existed() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let fake = FakeSecretStore::new();
    let credential = oauth_credential(&pool, "docs").await;
    let client = create(&pool, &keys(&pool, &fake), &public_client(credential))
        .await
        .unwrap();
    assert!(delete(&pool, client.id).await.unwrap());
    assert!(!delete(&pool, client.id).await.unwrap());
}
