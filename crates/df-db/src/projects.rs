//! Project lookups for the forge integration.

use df_core::{CredentialRef, ProjectId};
use sqlx::PgPool;

use crate::catalog::{CredentialRow, credential_ref};
use crate::pool::DbError;

pub mod sidecars;

/// A project's repository and the credential its forge token is read with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeTarget {
    pub repo_url: String,
    /// `None` if the project has no (complete) forge credential.
    pub credential: Option<CredentialRef>,
}

/// Reads the forge details of `project`; `None` if the project does not exist.
pub async fn forge_target(
    pool: &PgPool,
    project: &ProjectId,
) -> Result<Option<ForgeTarget>, DbError> {
    let row = sqlx::query!(
        r#"SELECT p.repo_url, c.id AS credential_id, c.name AS credential_name,
                c.kind AS credential_kind, c.secret_ref, c.github_app_id,
                c.github_installation_id, c.github_api_url, o.issuer AS "oauth_issuer?",
                o.resource AS "oauth_resource?"
         FROM projects p LEFT JOIN credential_refs c ON c.id = p.forge_credential_id
              LEFT JOIN oauth_clients o ON o.credential_ref_id = c.id
         WHERE p.id = $1"#,
        project.as_uuid()
    )
    .fetch_optional(pool)
    .await?;
    row.map(|row| {
        Ok(ForgeTarget {
            repo_url: row.repo_url,
            credential: CredentialRow::joined(
                row.credential_id,
                row.credential_name,
                row.credential_kind,
                row.secret_ref,
                (
                    row.github_app_id,
                    row.github_installation_id,
                    row.github_api_url,
                ),
                (row.oauth_issuer, row.oauth_resource),
            )
            .map(credential_ref)
            .transpose()?,
        })
    })
    .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    async fn insert_project(pool: &PgPool, key: &str, credential: Option<Uuid>) -> ProjectId {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO projects (id, key, name, repo_url, image, forge_credential_id) \
             VALUES ($1, $2, $2, 'https://git.example.org/o/r.git', 'img:latest', $3)",
        )
        .bind(id)
        .bind(key)
        .bind(credential)
        .execute(pool)
        .await
        .unwrap();
        ProjectId::from_uuid(id)
    }

    // Needs a PostgreSQL container (testcontainers).
    #[tokio::test]
    async fn forge_target_is_found_with_and_without_credential() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let credential = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO credential_refs (id, name, secret_ref) \
             VALUES ($1, 'forge', 'k8s://forge-token/token')",
        )
        .bind(credential)
        .execute(&pool)
        .await
        .unwrap();

        let with = insert_project(&pool, "WITH", Some(credential)).await;
        let target = forge_target(&pool, &with).await.unwrap().unwrap();
        assert_eq!(target.repo_url, "https://git.example.org/o/r.git");
        let c = target.credential.unwrap();
        assert_eq!(c.secret_ref().unwrap().as_str(), "k8s://forge-token/token");

        let without = insert_project(&pool, "WITHOUT", None).await;
        let target = forge_target(&pool, &without).await.unwrap().unwrap();
        assert!(target.credential.is_none());

        assert!(
            forge_target(&pool, &ProjectId::new())
                .await
                .unwrap()
                .is_none()
        );
    }
}
