//! The constraints of `credential_refs`, `oauth_clients` and `oauth_grants` (migration
//! `oauth_grants`), written as raw SQL.

use sqlx::PgPool;
use uuid::Uuid;

use crate::oauth_testing::{SEALED_SHAPE, oauth_credential};

/// The name of the constraint a statement violated.
async fn violated(pool: &PgPool, sql: &'static str) -> String {
    let error = sqlx::query(sql)
        .execute(pool)
        .await
        .expect_err("the database accepted it");
    error
        .as_database_error()
        .and_then(|e| e.constraint())
        .unwrap_or_default()
        .to_owned()
}

async fn client(pool: &PgPool, credential: Uuid, columns: &str, values: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, token_endpoint, {columns})
         VALUES ($1, $2, 'c', 'https://auth.example.com/token', {values})"
    )))
    .bind(id)
    .bind(credential)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn grant(pool: &PgPool, client: Uuid, subject: &str, refresh: &str) {
    sqlx::query(
        "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, refresh_token,
                                   obtained_at, expires_at)
         VALUES ($1, $2, $3, $4, NULLIF($5, ''), now(), now() + interval '1 hour')",
    )
    .bind(Uuid::now_v7())
    .bind(client)
    .bind(subject)
    .bind(SEALED_SHAPE)
    .bind(refresh)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_plaintext_access_token_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let client = client(&pool, credential, "token_endpoint_auth", "'none'").await;
    let sql = "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, obtained_at, expires_at)
               VALUES (gen_random_uuid(), $1, 'instance', 'gho_abc', now(), now() + interval '1 hour')";
    let error = sqlx::query(sql)
        .bind(client)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().constraint(),
        Some("oauth_grants_access_token_sealed")
    );
}

#[tokio::test]
async fn a_client_on_a_token_credential_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let token = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO credential_refs (id, name, secret_ref) VALUES ($1, 'tok', 'k8s://t/token')",
    )
    .bind(token)
    .execute(&pool)
    .await
    .unwrap();
    let sql = "INSERT INTO oauth_clients (id, credential_ref_id, client_id, token_endpoint, token_endpoint_auth)
               VALUES (gen_random_uuid(), $1, 'c', 'https://auth.example.com/token', 'none')";
    let error = sqlx::query(sql)
        .bind(token)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().constraint(),
        Some("oauth_clients_owner")
    );
}

#[tokio::test]
async fn a_resource_with_a_fragment_or_without_an_http_scheme_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let sql = "INSERT INTO oauth_clients (id, credential_ref_id, client_id, token_endpoint,
                                          token_endpoint_auth, resource)
               VALUES (gen_random_uuid(), $1, 'c', 'https://auth.example.com/token', 'none', $2)";
    for resource in [
        "https://mcp.example.com/mcp#section",
        "ftp://mcp.example.com/mcp",
    ] {
        let error = sqlx::query(sql)
            .bind(credential)
            .bind(resource)
            .execute(&pool)
            .await
            .unwrap_err();
        let constraint = error
            .as_database_error()
            .and_then(|e| e.constraint())
            .unwrap_or_default()
            .to_owned();
        assert_eq!(constraint, "oauth_clients_resource_check", "{resource}");
    }
}

#[tokio::test]
async fn a_secret_reference_without_authentication_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let sql = "INSERT INTO oauth_clients (id, credential_ref_id, client_id, token_endpoint,
                                          token_endpoint_auth, client_secret_ref)
               VALUES (gen_random_uuid(), $1, 'c', 'https://auth.example.com/token', 'none', 'k8s://s/secret')";
    let error = sqlx::query(sql)
        .bind(credential)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().constraint(),
        Some("oauth_clients_auth")
    );
}

#[tokio::test]
async fn a_secret_reference_and_a_registered_secret_together_are_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let sql = format!(
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, token_endpoint,
                                    token_endpoint_auth, client_secret_ref, client_secret)
         VALUES (gen_random_uuid(), $1, 'c', 'https://auth.example.com/token',
                 'client_secret_basic', 'k8s://s/secret', '{SEALED_SHAPE}')"
    );
    let error = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(credential)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().constraint(),
        Some("oauth_clients_auth")
    );
}

#[tokio::test]
async fn the_credential_kind_check_keeps_every_condition_of_every_kind() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let cases = [
        // an `oauth` reference has no secret reference
        "INSERT INTO credential_refs (id, name, kind, secret_ref) VALUES (gen_random_uuid(), 'a', 'oauth', 'k8s://s/k')",
        // neither `oauth` nor `token` has an API URL
        "INSERT INTO credential_refs (id, name, kind, github_api_url) VALUES (gen_random_uuid(), 'b', 'oauth', 'https://api.github.com')",
        "INSERT INTO credential_refs (id, name, kind, secret_ref, github_api_url) VALUES (gen_random_uuid(), 'c', 'token', 'k8s://s/k', 'https://api.github.com')",
        // a GitHub App has one
        "INSERT INTO credential_refs (id, name, kind, secret_ref, github_app_id, github_installation_id)
         VALUES (gen_random_uuid(), 'd', 'github-app', 'k8s://s/k', 1, 2)",
        // a token has a secret reference
        "INSERT INTO credential_refs (id, name, kind, secret_ref) VALUES (gen_random_uuid(), 'e', 'token', NULL)",
    ];
    for sql in cases {
        assert_eq!(violated(&pool, sql).await, "credential_refs_kind", "{sql}");
    }
}

#[tokio::test]
async fn the_two_tokens_of_a_grant_use_one_key() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let client = client(&pool, credential, "token_endpoint_auth", "'none'").await;
    let sql = format!(
        "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, refresh_token, obtained_at, expires_at)
         VALUES (gen_random_uuid(), $1, 'instance', '{SEALED_SHAPE}', '$xchacha20poly1305$k=2$AAAA$AAAA',
                 now(), now() + interval '1 hour')"
    );
    let error = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(client)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().constraint(),
        Some("oauth_grants_one_key")
    );
}

#[tokio::test]
async fn a_grant_expires_after_it_was_obtained() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let client = client(&pool, credential, "token_endpoint_auth", "'none'").await;
    let sql = format!(
        "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, obtained_at, expires_at)
         VALUES (gen_random_uuid(), $1, 'instance', '{SEALED_SHAPE}', now(), now())"
    );
    let error = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(client)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().constraint(),
        Some("oauth_grants_lifetime")
    );
}

#[tokio::test]
async fn deleting_the_credential_reference_deletes_its_client_and_grants() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let client = client(&pool, credential, "token_endpoint_auth", "'none'").await;
    grant(&pool, client, "a", "").await;
    grant(&pool, client, "b", SEALED_SHAPE).await;

    sqlx::query("DELETE FROM credential_refs WHERE id = $1")
        .bind(credential)
        .execute(&pool)
        .await
        .unwrap();

    let remaining: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM oauth_clients) + (SELECT count(*) FROM oauth_grants)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0);
}
