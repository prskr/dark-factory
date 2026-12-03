//! The migration `credential_kind`: every credential reference gets a kind, and the constraint
//! `credential_refs_kind` ties the GitHub App columns to it (`specs/credential-tokens`).

use sqlx::PgPool;

const VERSION: i64 = 20_261_202_000_001;

async fn before_kind_migration() -> PgPool {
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

async fn insert(
    pool: &PgPool,
    name: &str,
    kind: &str,
    app: Option<i64>,
    installation: Option<i64>,
    api_url: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO credential_refs
            (id, name, secret_ref, kind, github_app_id, github_installation_id, github_api_url)
         VALUES ($1, $2, 'k8s://s/k', $3, $4, $5, $6)",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(name)
    .bind(kind)
    .bind(app)
    .bind(installation)
    .bind(api_url)
    .execute(pool)
    .await
    .map(|_done| ())
}

#[tokio::test]
async fn existing_reference_becomes_a_token_without_github_columns() {
    let pool = before_kind_migration().await;
    sqlx::query("INSERT INTO credential_refs (id, name, secret_ref) VALUES ($1, 'forge-bot', 'k8s://forge-bot/token')")
        .bind(uuid::Uuid::now_v7())
        .execute(&pool)
        .await
        .unwrap();
    crate::MIGRATOR.run(&pool).await.unwrap();

    let row: (String, String, Option<i64>, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT kind, secret_ref, github_app_id, github_installation_id, github_api_url
         FROM credential_refs WHERE name = 'forge-bot'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        row,
        (
            "token".into(),
            "k8s://forge-bot/token".into(),
            None,
            None,
            None
        )
    );
}

#[tokio::test]
async fn kind_constraint_accepts_complete_rows_and_rejects_incomplete_ones() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let url = Some("https://api.github.com");

    insert(&pool, "token", "token", None, None, None)
        .await
        .unwrap();
    insert(&pool, "app", "github-app", Some(1), Some(2), url)
        .await
        .unwrap();

    let rejected = [
        ("no-app-id", "github-app", None, Some(2), url),
        ("no-installation", "github-app", Some(1), None, url),
        ("no-url", "github-app", Some(1), Some(2), None),
        ("zero-app-id", "github-app", Some(0), Some(2), url),
        ("zero-installation", "github-app", Some(1), Some(0), url),
        ("bad-url", "github-app", Some(1), Some(2), Some("ftp://x")),
        ("token-with-app-id", "token", Some(1), None, None),
        ("unknown-kind", "oauth", None, None, None),
    ];
    for (name, kind, app, installation, api_url) in rejected {
        let err = insert(&pool, name, kind, app, installation, api_url)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("credential_refs_kind"), "{name}: {err}");
    }
}
