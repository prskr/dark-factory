//! The migration `credential_secret_ref`: `secret_name` and `secret_key` become one secret
//! reference (`specs/secret-store`, design D5).

use sqlx::PgPool;

const VERSION: i64 = 20_261_201_000_001;

/// A database migrated to just before `credential_secret_ref`, with one credential reference per
/// `(name, secret_name, secret_key)`.
async fn before(rows: &[(&str, &str, &str)]) -> PgPool {
    let pool = df_test_postgres::empty_pool().await;
    let previous = crate::MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .filter(|version| *version < VERSION)
        .max()
        .unwrap();
    crate::MIGRATOR.run_to(previous, &pool).await.unwrap();
    for (name, secret_name, secret_key) in rows {
        sqlx::query(
            "INSERT INTO credential_refs (id, name, secret_name, secret_key) VALUES ($1, $2, $3, $4)",
        )
        .bind(uuid::Uuid::now_v7())
        .bind(name)
        .bind(secret_name)
        .bind(secret_key)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool
}

async fn columns(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns \
         WHERE table_name = 'credential_refs' AND column_name LIKE 'secret%' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn existing_rows_become_kubernetes_references_and_the_old_columns_are_gone() {
    let pool = before(&[("claude", "claude", "token")]).await;
    crate::MIGRATOR.run(&pool).await.unwrap();

    let secret_ref: String =
        sqlx::query_scalar("SELECT secret_ref FROM credential_refs WHERE name = 'claude'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(secret_ref, "k8s://claude/token");
    assert_eq!(columns(&pool).await, ["secret_ref"]);
}

#[tokio::test]
async fn a_dot_key_stops_the_migration_naming_the_credential_reference() {
    let pool = before(&[("fine", "a", "b"), ("broken", "claude", "..")]).await;

    let err = crate::MIGRATOR.run(&pool).await.unwrap_err().to_string();
    assert!(err.contains("broken"), "{err}");
    assert!(!err.contains("fine"), "{err}");
    assert_eq!(columns(&pool).await, ["secret_key", "secret_name"]);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM credential_refs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 2);
}
