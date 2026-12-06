//! The constraints of `credential_refs`, `oauth_clients` and `oauth_grants` (migration
//! `oauth_grants`), written as raw SQL.

use sqlx::PgPool;
use uuid::Uuid;

use crate::oauth_testing::{SEALED_SHAPE, oauth_credential};

const AUTH_COLUMNS: &str = "issuer, authorization_endpoint, token_endpoint";
const AUTH_VALUES: &str = "'https://auth.example.com', 'https://auth.example.com/authorize', 'https://auth.example.com/token'";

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
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, {AUTH_COLUMNS}, {columns})
         VALUES ($1, $2, 'c', {AUTH_VALUES}, {values})"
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
    let sql = format!(
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, {AUTH_COLUMNS}, token_endpoint_auth)
         VALUES (gen_random_uuid(), $1, 'c', {AUTH_VALUES}, 'none')"
    );
    let sql = sqlx::AssertSqlSafe(sql);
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
    let sql = format!(
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, {AUTH_COLUMNS},
                                    token_endpoint_auth, resource)
         VALUES (gen_random_uuid(), $1, 'c', {AUTH_VALUES}, 'none', $2)"
    );
    for resource in [
        "https://mcp.example.com/mcp#section",
        "ftp://mcp.example.com/mcp",
    ] {
        let error = sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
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
    let sql = format!(
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, {AUTH_COLUMNS},
                                    token_endpoint_auth, client_secret_ref)
         VALUES (gen_random_uuid(), $1, 'c', {AUTH_VALUES}, 'none', 'k8s://s/secret')"
    );
    let sql = sqlx::AssertSqlSafe(sql);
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
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, {AUTH_COLUMNS},
                                    token_endpoint_auth, client_secret_ref, client_secret)
         VALUES (gen_random_uuid(), $1, 'c', {AUTH_VALUES},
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

#[tokio::test]
async fn the_authorization_needed_mark_needs_a_reason_and_a_time_together_and_an_oauth_reference() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let oauth = oauth_credential(&pool, "docs").await;
    let token = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO credential_refs (id, name, secret_ref) VALUES ($1, 'tok', 'k8s://t/token')",
    )
    .bind(token)
    .execute(&pool)
    .await
    .unwrap();
    let cases = [
        // a reason without a time
        (oauth, "authorization_needed_reason = 'refresh-rejected'"),
        // a time without a reason
        (oauth, "authorization_needed_since = now()"),
        // a mark on a token reference
        (
            token,
            "authorization_needed_since = now(), authorization_needed_reason = 'key-discarded'",
        ),
    ];
    for (id, set) in cases {
        let sql = format!("UPDATE credential_refs SET {set} WHERE id = $1");
        let error = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().and_then(|e| e.constraint()),
            Some("credential_refs_authorization_needed"),
            "{set}"
        );
    }
    sqlx::query(
        "UPDATE credential_refs SET authorization_needed_since = now(),
                authorization_needed_reason = 'refresh-rejected' WHERE id = $1",
    )
    .bind(oauth)
    .execute(&pool)
    .await
    .unwrap();
}

/// Client credentials without authorization endpoint, with the given extra columns.
async fn client_credentials(
    pool: &PgPool,
    credential: Uuid,
    columns: &str,
    values: &str,
) -> String {
    let sql = format!(
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, issuer, token_endpoint,
                                    grant_type, {columns})
         VALUES (gen_random_uuid(), $1, 'c', 'https://auth.example.com',
                 'https://auth.example.com/token', 'client_credentials', {values})"
    );
    let error = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(credential)
        .execute(pool)
        .await;
    match error {
        Ok(_) => String::new(),
        Err(error) => error
            .as_database_error()
            .and_then(|e| e.constraint())
            .unwrap_or_default()
            .to_owned(),
    }
}

#[tokio::test]
async fn client_credentials_need_a_resource_a_secret_reference_and_an_authentication_method() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let resource = "'https://mcp.example.com/mcp'";
    let complete = "resource, token_endpoint_auth, client_secret_ref";
    let basic = "'client_secret_basic', 'k8s://s/secret'";
    for (name, columns, values) in [
        (
            "no resource",
            "token_endpoint_auth, client_secret_ref",
            basic.to_owned(),
        ),
        (
            "registered secret instead of a reference",
            "resource, token_endpoint_auth, client_secret",
            format!("{resource}, 'client_secret_basic', '$aes-256-gcm$k=1$AAAA$BBBB'"),
        ),
        (
            "no authentication",
            "resource, token_endpoint_auth",
            format!("{resource}, 'none'"),
        ),
    ] {
        let credential = oauth_credential(&pool, name).await;
        let constraint = client_credentials(&pool, credential, columns, &values).await;
        assert_eq!(
            constraint, "oauth_clients_client_credentials_complete",
            "{name}"
        );
    }
    let credential = oauth_credential(&pool, "complete").await;
    let values = format!("{resource}, {basic}");
    assert_eq!(
        client_credentials(&pool, credential, complete, &values).await,
        ""
    );
}

#[tokio::test]
async fn a_sign_in_client_needs_an_authorization_endpoint() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let sql = "INSERT INTO oauth_clients (id, credential_ref_id, client_id, issuer, token_endpoint,
                                          token_endpoint_auth)
               VALUES (gen_random_uuid(), $1, 'c', 'https://auth.example.com',
                       'https://auth.example.com/token', 'none')";
    let error = sqlx::query(sql)
        .bind(credential)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().and_then(|e| e.constraint()),
        Some("oauth_clients_authorization_endpoint_needed")
    );
}

#[tokio::test]
async fn the_new_authorization_needed_reasons_are_accepted() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    for (name, reason) in [("a", "expired"), ("b", "client-rejected")] {
        let oauth = oauth_credential(&pool, name).await;
        sqlx::query(
            "UPDATE credential_refs SET authorization_needed_since = now(),
                    authorization_needed_reason = $2 WHERE id = $1",
        )
        .bind(oauth)
        .bind(reason)
        .execute(&pool)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn an_unknown_authorization_needed_reason_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let oauth = oauth_credential(&pool, "docs").await;
    let error = sqlx::query(
        "UPDATE credential_refs SET authorization_needed_since = now(),
                authorization_needed_reason = 'because' WHERE id = $1",
    )
    .bind(oauth)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        error.as_database_error().and_then(|e| e.constraint()),
        Some("credential_refs_authorization_needed_reason_check")
    );
}

#[tokio::test]
async fn the_account_of_a_grant_is_a_login() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let client = client(&pool, credential, "token_endpoint_auth", "'none'").await;
    let insert = |account: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, account,
                                           obtained_at, expires_at)
                 VALUES (gen_random_uuid(), $1, $2, $3, $2, now(), now() + interval '1 hour')",
            )
            .bind(client)
            .bind(account)
            .bind(SEALED_SHAPE)
            .execute(&pool)
            .await
        }
    };
    let error = insert("bad login").await.unwrap_err();
    assert_eq!(
        error.as_database_error().and_then(|e| e.constraint()),
        Some("oauth_grants_account_check")
    );
    insert("df-bot").await.unwrap();
}

#[tokio::test]
async fn the_generation_of_a_client_starts_at_zero() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let credential = oauth_credential(&pool, "docs").await;
    let client = client(&pool, credential, "token_endpoint_auth", "'none'").await;
    let generation: i64 = sqlx::query_scalar("SELECT generation FROM oauth_clients WHERE id = $1")
        .bind(client)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(generation, 0);
}
