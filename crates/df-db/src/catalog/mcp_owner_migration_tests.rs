//! The migration `mcp_server_owns_credential` (`mcp-oauth-server-form`, design D10).

use sqlx::PgPool;
use uuid::Uuid;

const VERSION: i64 = 20_261_207_000_001;
const SEALED: &str = "$xchacha20poly1305$k=1$AAAA$BBBB";

async fn before() -> PgPool {
    let pool = df_test_postgres::empty_pool().await;
    let previous = crate::MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .filter(|version| *version < VERSION)
        .max()
        .unwrap();
    crate::MIGRATOR.run_to(previous, &pool).await.unwrap();
    pool
}

/// An `oauth` credential reference with a client; `resource` makes it an MCP server one.
async fn oauth_credential(
    pool: &PgPool,
    name: &str,
    resource: Option<&str>,
    registered_automatically: bool,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO credential_refs (id, name, kind) VALUES ($1, $2, 'oauth')")
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    let client = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO oauth_clients (id, credential_ref_id, client_id, issuer, authorization_endpoint,
             token_endpoint, resource, token_endpoint_auth, registered_automatically,
             block_private_addresses)
         VALUES ($1, $2, 'c', 'https://auth.example.com', 'https://auth.example.com/authorize',
                 'https://auth.example.com/token', $3, 'none', $4, false)",
    )
    .bind(client)
    .bind(id)
    .bind(resource)
    .bind(registered_automatically)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, obtained_at, expires_at)
         VALUES ($1, $2, 'instance', $3, now(), now() + interval '1 hour')",
    )
    .bind(Uuid::now_v7())
    .bind(client)
    .bind(SEALED)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn token_credential(pool: &PgPool, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO credential_refs (id, name, kind, secret_ref) VALUES ($1, $2, 'token', 'k8s://a/b')")
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn server(pool: &PgPool, name: &str, credential: Uuid, private_network: bool) {
    sqlx::query(
        "INSERT INTO mcp_servers (id, name, url, credential_ref_id, credential_scheme, private_network)
         VALUES ($1, $2, 'https://mcp.example.com/mcp', $3, 'bearer', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(name)
    .bind(credential)
    .bind(private_network)
    .execute(pool)
    .await
    .unwrap();
}

async fn owns(pool: &PgPool, name: &str) -> bool {
    sqlx::query_scalar("SELECT owns_credential FROM mcp_servers WHERE name = $1")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn grants(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM oauth_grants")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_oauth_server_becomes_the_owner_the_second_server_of_a_reference_and_token_servers_do_not()
 {
    let pool = before().await;
    let shared = oauth_credential(
        &pool,
        "shared-oauth",
        Some("https://mcp.example.com/mcp"),
        false,
    )
    .await;
    server(&pool, "first", shared, false).await;
    // `created_at` has the transaction's time; the oldest server owns.
    sqlx::query(
        "UPDATE mcp_servers SET created_at = created_at - interval '1 day' WHERE name = 'first'",
    )
    .execute(&pool)
    .await
    .unwrap();
    server(&pool, "second", shared, false).await;
    let token = token_credential(&pool, "key").await;
    server(&pool, "plain", token, false).await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    assert!(owns(&pool, "first").await);
    assert!(!owns(&pool, "second").await);
    assert!(!owns(&pool, "plain").await);
}

#[tokio::test]
async fn the_switch_of_the_server_becomes_the_block_of_its_owned_client() {
    let pool = before().await;
    for (name, private_network) in [("open", true), ("closed", false)] {
        let credential = oauth_credential(
            &pool,
            &format!("{name}-oauth"),
            Some("https://mcp.example.com/mcp"),
            false,
        )
        .await;
        server(&pool, name, credential, private_network).await;
    }

    crate::MIGRATOR.run(&pool).await.unwrap();

    let blocked: Vec<(String, bool)> = sqlx::query_as(
        "SELECT c.name, o.block_private_addresses FROM oauth_clients o
         JOIN credential_refs c ON c.id = o.credential_ref_id ORDER BY c.name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        blocked,
        [
            ("closed-oauth".to_owned(), true),
            ("open-oauth".to_owned(), false)
        ]
    );
}

#[tokio::test]
async fn an_automatic_client_and_its_grant_are_gone_and_a_registered_client_stays() {
    let pool = before().await;
    oauth_credential(&pool, "auto-oauth", Some("https://a.example.com/mcp"), true).await;
    oauth_credential(&pool, "own-oauth", Some("https://b.example.com/mcp"), false).await;

    crate::MIGRATOR.run(&pool).await.unwrap();

    let left: Vec<String> = sqlx::query_scalar(
        "SELECT c.name FROM oauth_clients o JOIN credential_refs c ON c.id = o.credential_ref_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(left, ["own-oauth"]);
    assert_eq!(grants(&pool).await, 1);
}
