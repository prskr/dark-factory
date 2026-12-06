//! Board alerts: what needs a board member, listed on every page (`specs/oauth-connect`, "Board
//! alert for credentials that need authorization"). Today the only source is a credential
//! reference marked "authorization needed"; later sources add rows to the same list.

use df_core::AuthorizationNeededReason;
use jiff::Timestamp;
use sqlx::PgPool;
use uuid::Uuid;

use crate::pool::DbError;

/// A credential reference that lost its grant and needs a board member to connect it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialAlert {
    pub credential_id: Uuid,
    pub name: String,
    pub reason: AuthorizationNeededReason,
    pub since: Timestamp,
    /// The credential's client signs in without a person: the next step is to open and save it,
    /// not "Connect again".
    pub client_credentials: bool,
}

/// The open alerts, the oldest first.
pub async fn list(pool: &PgPool) -> Result<Vec<CredentialAlert>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT c.id, c.name, c.authorization_needed_reason AS "reason!",
                  c.authorization_needed_since AS "since!",
                  COALESCE(o.grant_type = 'client_credentials', false) AS "client_credentials!"
           FROM credential_refs c LEFT JOIN oauth_clients o ON o.credential_ref_id = c.id
           WHERE c.authorization_needed_since IS NOT NULL
           ORDER BY c.authorization_needed_since, c.name"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(CredentialAlert {
                credential_id: row.id,
                reason: crate::catalog::parse_reason(&row.reason, row.id)?,
                name: row.name,
                since: row.since.to_jiff(),
                client_credentials: row.client_credentials,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use jiff_sqlx::ToSqlx;

    use super::*;

    async fn oauth_credential(pool: &PgPool, name: &str, mark: Option<(&str, Timestamp)>) {
        let (reason, since) = mark.unzip();
        sqlx::query(
            "INSERT INTO credential_refs (id, name, kind, authorization_needed_reason,
                                          authorization_needed_since)
             VALUES (gen_random_uuid(), $1, 'oauth', $2, $3)",
        )
        .bind(name)
        .bind(reason)
        .bind(since.map(ToSqlx::to_sqlx))
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn two_marked_references_and_one_unmarked_give_two_alerts_ordered_by_time() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let now = Timestamp::now();
        oauth_credential(&pool, "newer", Some(("key-discarded", now))).await;
        oauth_credential(
            &pool,
            "older",
            Some(("refresh-rejected", now - SignedDuration::from_hours(2))),
        )
        .await;
        oauth_credential(&pool, "connected", None).await;

        let alerts = list(&pool).await.unwrap();

        let summary: Vec<_> = alerts.iter().map(|a| (a.name.as_str(), a.reason)).collect();
        assert_eq!(
            summary,
            [
                ("older", AuthorizationNeededReason::RefreshRejected),
                ("newer", AuthorizationNeededReason::KeyDiscarded),
            ]
        );
        assert!(alerts[0].since < alerts[1].since);
    }

    #[tokio::test]
    async fn no_marked_reference_gives_no_alert() {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        oauth_credential(&pool, "connected", None).await;

        assert!(list(&pool).await.unwrap().is_empty());
    }
}
