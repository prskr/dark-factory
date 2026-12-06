//! Credential kinds in the catalog: reading, auditing and the checks against the consumers that
//! accept only tokens (`specs/configuration-management`, `specs/credential-tokens`).

use df_core::{ApiUrl, CredentialKind, Principal, SecretRef, UserId};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Actor, CredentialRefInput, get_credential_ref, save_credential_ref};
use crate::model_providers::save_model_provider;
use crate::pool::DbError;

fn token(name: &str) -> CredentialRefInput {
    CredentialRefInput {
        name: name.into(),
        kind: CredentialKind::Token {
            secret_ref: SecretRef::parse("k8s://claude/token").unwrap(),
        },
    }
}

fn github_app(name: &str) -> CredentialRefInput {
    CredentialRefInput {
        name: name.into(),
        kind: CredentialKind::GitHubApp {
            secret_ref: SecretRef::parse("k8s://gh-app/private-key").unwrap(),
            app_id: 12345,
            installation_id: 678,
            api_url: ApiUrl::parse("https://api.github.com").unwrap(),
        },
    }
}

struct Fixture {
    pool: PgPool,
    principal: Principal,
    roles: Vec<String>,
}

impl Fixture {
    async fn new() -> Self {
        Self {
            pool: df_test_postgres::migrated_pool(&crate::MIGRATOR).await,
            principal: Principal::human(UserId::new(), "Peter"),
            roles: vec!["board-member".into()],
        }
    }

    fn actor(&self) -> Actor<'_> {
        Actor {
            principal: &self.principal,
            roles: &self.roles,
        }
    }

    async fn save(&self, id: Option<Uuid>, input: &CredentialRefInput) -> Result<Uuid, DbError> {
        save_credential_ref(&self.pool, self.actor(), id, input)
            .await
            .map(|saved| saved.id.as_uuid())
    }

    async fn provider_using(&self, credential: Uuid) {
        self.assign("anthropic", credential).await.unwrap();
    }

    /// A model provider `name` that uses `credential`.
    async fn assign(&self, name: &str, credential: Uuid) -> Result<(), DbError> {
        let input = crate::model_providers::tests::input(name, credential);
        save_model_provider(&self.pool, self.actor(), None, &input)
            .await
            .map(|_saved| ())
    }
}

#[tokio::test]
async fn github_app_reference_reads_back_with_all_five_values_and_no_value_column() {
    let fixture = Fixture::new().await;
    let id = fixture.save(None, &github_app("gh-app")).await.unwrap();

    let read = get_credential_ref(&fixture.pool, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.kind, github_app("gh-app").kind);
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns
         WHERE table_name = 'credential_refs' AND column_name ~ 'token|value|key_material'",
    )
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    assert!(columns.is_empty(), "{columns:?}");
}

#[tokio::test]
async fn audit_entry_of_a_github_app_reference_holds_kind_ids_url_and_secret_reference() {
    let fixture = Fixture::new().await;
    fixture.save(None, &github_app("gh-app")).await.unwrap();

    let details: serde_json::Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'credential_ref.create'")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(
        details["after"],
        serde_json::json!({
            "name": "gh-app",
            "kind": "github-app",
            "secret_ref": "k8s://gh-app/private-key",
            "app_id": 12345,
            "installation_id": 678,
            "api_url": "https://api.github.com"
        })
    );
}

fn oauth(name: &str) -> CredentialRefInput {
    CredentialRefInput {
        name: name.into(),
        kind: CredentialKind::OAuth {
            issuer: None,
            resource: None,
        },
    }
}

#[tokio::test]
async fn an_oauth_reference_round_trips_with_no_secret_reference() {
    let fixture = Fixture::new().await;
    let id = fixture.save(None, &oauth("docs-mcp")).await.unwrap();

    let read = get_credential_ref(&fixture.pool, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        read.kind,
        CredentialKind::OAuth {
            issuer: None,
            resource: None
        }
    );
    assert_eq!(read.secret_ref(), None);
    let listed = super::list_credential_refs(&fixture.pool).await.unwrap();
    assert_eq!(listed.len(), 1);
    let details: serde_json::Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'credential_ref.create'")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(
        details["after"],
        serde_json::json!({"name": "docs-mcp", "kind": "oauth"})
    );
}

#[tokio::test]
async fn an_oauth_reference_cannot_change_to_another_kind() {
    let fixture = Fixture::new().await;
    let id = fixture.save(None, &oauth("docs-mcp")).await.unwrap();

    let error = fixture
        .save(Some(id), &token("docs-mcp"))
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::CredentialKind(m) if m == super::KIND_FIXED),
        "{error}"
    );
}

#[tokio::test]
async fn a_token_reference_cannot_change_to_oauth() {
    let fixture = Fixture::new().await;
    let id = fixture.save(None, &token("forgejo-bot")).await.unwrap();

    let error = fixture
        .save(Some(id), &oauth("forgejo-bot"))
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::CredentialKind(m) if m == super::KIND_FIXED),
        "{error}"
    );
}

#[tokio::test]
async fn a_row_of_kind_oauth_with_a_secret_reference_is_invalid_data_naming_the_id() {
    let fixture = Fixture::new().await;
    let row = super::CredentialRow {
        id: Uuid::now_v7(),
        name: "x".into(),
        kind: "oauth".into(),
        secret_ref: Some("k8s://s/k".into()),
        github_app_id: None,
        github_installation_id: None,
        github_api_url: None,
        oauth_issuer: None,
        oauth_resource: None,
    };
    let id = row.id;
    let error = super::credential_ref(row).unwrap_err();
    assert!(
        matches!(&error, DbError::InvalidData(m) if m.contains(&id.to_string())),
        "{error}"
    );
    let _ = fixture;
}

#[tokio::test]
async fn kind_change_of_a_reference_used_by_a_model_provider_names_the_provider() {
    let fixture = Fixture::new().await;
    let id = fixture.save(None, &token("claude-key")).await.unwrap();
    fixture.provider_using(id).await;

    let err = fixture
        .save(Some(id), &github_app("claude-key"))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, DbError::CredentialKind(m)
            if m == "Model provider anthropic uses this reference and accepts only tokens."),
        "{err:?}"
    );
    let kept = get_credential_ref(&fixture.pool, id)
        .await
        .unwrap()
        .unwrap();
    assert!(kept.kind.is_token());
}

#[tokio::test]
async fn model_provider_refuses_a_github_app_reference() {
    let fixture = Fixture::new().await;
    let id = fixture.save(None, &github_app("gh-app")).await.unwrap();

    let input = crate::model_providers::tests::input("anthropic", id);
    let err = save_model_provider(&fixture.pool, fixture.actor(), None, &input)
        .await
        .unwrap_err();
    assert!(matches!(err, DbError::CredentialKind(_)), "{err:?}");
}

// Scenario "Kind change and assignment at once", through the two df-db functions.
#[tokio::test]
async fn a_kind_change_after_an_assignment_fails_and_an_assignment_after_a_kind_change_fails() {
    let fixture = Fixture::new().await;

    let assigned_first = fixture.save(None, &token("assigned-first")).await.unwrap();
    fixture.assign("p-first", assigned_first).await.unwrap();
    let change = fixture
        .save(Some(assigned_first), &github_app("assigned-first"))
        .await;
    assert!(
        matches!(change, Err(DbError::CredentialKind(_))),
        "{change:?}"
    );

    let changed_first = fixture.save(None, &token("changed-first")).await.unwrap();
    fixture
        .save(Some(changed_first), &github_app("changed-first"))
        .await
        .unwrap();
    let assignment = fixture.assign("p-second", changed_first).await;
    assert!(
        matches!(assignment, Err(DbError::CredentialKind(_))),
        "{assignment:?}"
    );
}

// The row lock decides: the assignment queues behind a kind change in progress and then sees the
// new kind.
#[tokio::test]
async fn an_assignment_queues_behind_a_kind_change_holding_the_row_lock_and_then_fails() {
    let fixture = Fixture::new().await;
    let id = fixture.save(None, &token("claude-key")).await.unwrap();

    let mut change = fixture.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM credential_refs WHERE id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *change)
        .await
        .unwrap();
    let assignment = {
        let pool = fixture.pool.clone();
        let (principal, roles) = (fixture.principal.clone(), fixture.roles.clone());
        tokio::spawn(async move {
            let actor = Actor {
                principal: &principal,
                roles: &roles,
            };
            let input = crate::model_providers::tests::input("anthropic", id);
            save_model_provider(&pool, actor, None, &input).await
        })
    };
    df_test_postgres::wait_for_lock_wait(&fixture.pool).await;
    sqlx::query(
        "UPDATE credential_refs SET kind = 'github-app', github_app_id = 1,
             github_installation_id = 2, github_api_url = 'https://api.github.com'
         WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *change)
    .await
    .unwrap();
    change.commit().await.unwrap();

    let err = assignment.await.unwrap().unwrap_err();
    assert!(matches!(err, DbError::CredentialKind(_)), "{err:?}");
    let users: i64 =
        sqlx::query_scalar("SELECT count(*) FROM model_providers WHERE credential_ref_id = $1")
            .bind(id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(
        users, 0,
        "claude-key is a GitHub App reference used by a provider"
    );
}

#[tokio::test]
async fn a_kind_change_and_an_assignment_started_together_never_both_succeed() {
    let fixture = Fixture::new().await;
    for round in 0..10 {
        let name = format!("credential-{round}");
        let id = fixture.save(None, &token(&name)).await.unwrap();

        let (kind, provider) = (github_app(&name), format!("provider-{round}"));
        let (change, assignment) =
            tokio::join!(fixture.save(Some(id), &kind), fixture.assign(&provider, id));

        let succeeded = usize::from(change.is_ok()) + usize::from(assignment.is_ok());
        assert_eq!(succeeded, 1, "round {round}: {change:?} / {assignment:?}");
    }
}
