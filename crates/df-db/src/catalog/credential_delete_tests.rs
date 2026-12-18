//! Deleting credential references (`specs/configuration-management`, "Deleting a credential
//! reference", "Credential reference owned by an MCP server").

use df_core::mcp::McpCredentialScheme;
use df_core::webhooks::WebhookWake;
use df_core::{CredentialKind, Principal, RewritePolicy, SecretRef, SubtaskMerge, UserId};
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    Actor, CredentialRefInput, ProjectInput, delete_credential_ref, save_credential_ref,
    save_project,
};
use crate::mcp_servers::{McpServerInput, save_mcp_server};
use crate::model_providers::save_model_provider;
use crate::pool::DbError;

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
            roles: vec!["board-member".into(), "admin".into()],
        }
    }

    fn actor(&self) -> Actor<'_> {
        Actor {
            principal: &self.principal,
            roles: &self.roles,
        }
    }

    async fn credential(&self, name: &str) -> Uuid {
        save_credential_ref(
            &self.pool,
            self.actor(),
            None,
            &CredentialRefInput {
                name: name.into(),
                kind: CredentialKind::Token {
                    secret_ref: SecretRef::parse("k8s://a/b").unwrap(),
                },
            },
        )
        .await
        .unwrap()
        .id
        .as_uuid()
    }

    async fn project(&self, key: &str, credential: Uuid) {
        save_project(
            &self.pool,
            self.actor(),
            None,
            &ProjectInput {
                key: key.into(),
                name: "Dark Factory".into(),
                repo_url: "https://git.example.org/o/r.git".into(),
                issue_tracker_url: None,
                image: "img:latest".into(),
                base_branch: "main".into(),
                adapter_command: Vec::new(),
                forge_credential_id: Some(credential),
                webhook_wake: WebhookWake::Members,
                branch_rewrite_policy: RewritePolicy::default(),
                agent_branch_globs: df_core::default_agent_branch_globs(),
                subtask_merge: SubtaskMerge::default(),
                continuation_summary: df_core::ContinuationSummary::default(),
            },
        )
        .await
        .unwrap();
    }

    async fn delete(&self, id: Uuid) -> Result<(), DbError> {
        delete_credential_ref(&self.pool, self.actor(), id).await
    }

    async fn names(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT name FROM credential_refs ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
}

fn refusal(error: DbError) -> String {
    match error {
        DbError::CredentialInUse(text) => text,
        other => panic!("not a refusal: {other:?}"),
    }
}

/// Scenario "Delete an unused reference": gone and audited with the name and the kind.
#[tokio::test]
async fn an_unused_reference_is_deleted_and_audited() {
    let f = Fixture::new().await;
    let id = f.credential("old-key").await;

    f.delete(id).await.unwrap();

    assert!(f.names().await.is_empty());
    let (resource, details): (String, serde_json::Value) = sqlx::query_as(
        "SELECT resource_id, details FROM audit_log WHERE action = 'credential_ref.delete'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(resource, "old-key");
    assert_eq!(details["kind"], "token");
    assert_eq!(details["name"], "old-key");
}

/// Scenario "Delete a used reference": the project and the model provider are named.
#[tokio::test]
async fn a_reference_a_project_and_a_model_provider_use_is_refused_naming_both() {
    let f = Fixture::new().await;
    let id = f.credential("forge-bot").await;
    f.project("DF", id).await;
    save_model_provider(
        &f.pool,
        f.actor(),
        None,
        &crate::model_providers::tests::input("anthropic", id),
    )
    .await
    .unwrap();

    let error = f.delete(id).await.unwrap_err();

    assert_eq!(
        refusal(error),
        "Credential reference forge-bot is used by project DF and model provider anthropic."
    );
    assert_eq!(f.names().await, ["forge-bot"]);
}

/// Scenario "Delete a used credential reference": the MCP server is named.
#[tokio::test]
async fn a_reference_an_mcp_server_uses_is_refused_naming_the_server() {
    let f = Fixture::new().await;
    let id = f.credential("context7-key").await;
    save_mcp_server(
        &f.pool,
        f.actor(),
        None,
        &McpServerInput {
            name: "context7".into(),
            url: "https://mcp.context7.com/mcp".into(),
            credential_ref_id: id,
            scheme: McpCredentialScheme::Bearer,
            private_network: false,
        },
    )
    .await
    .unwrap();

    let error = f.delete(id).await.unwrap_err();

    assert_eq!(
        refusal(error),
        "MCP server context7 uses this credential reference."
    );
    assert_eq!(f.names().await, ["context7-key"]);
}

/// Several servers that share a token reference are named with the plural verb.
#[tokio::test]
async fn a_reference_several_mcp_servers_use_is_refused_naming_all_of_them() {
    let f = Fixture::new().await;
    let id = f.credential("shared-key").await;
    for name in ["alpha", "beta"] {
        save_mcp_server(
            &f.pool,
            f.actor(),
            None,
            &McpServerInput {
                name: name.into(),
                url: format!("https://{name}.example.com/mcp"),
                credential_ref_id: id,
                scheme: McpCredentialScheme::Bearer,
                private_network: false,
            },
        )
        .await
        .unwrap();
    }

    let error = f.delete(id).await.unwrap_err();

    assert_eq!(
        refusal(error),
        "MCP servers alpha, beta use this credential reference."
    );
}

/// Scenario "Delete a connected OAuth reference": the client and the grant go with it.
#[tokio::test]
async fn a_connected_oauth_reference_takes_its_client_and_grant_with_it() {
    let f = Fixture::new().await;
    let id = crate::oauth_testing::oauth_credential(&f.pool, "forgejo-old").await;
    crate::oauth_clients::create_unsealed(
        &f.pool,
        &crate::oauth_clients::NewClient::public(id, "abc", "https://git.example.org"),
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO oauth_grants (id, oauth_client_id, subject, access_token, obtained_at, expires_at)
         SELECT $1, o.id, 'instance', $2, now(), now() + interval '1 hour' FROM oauth_clients o",
    )
    .bind(Uuid::now_v7())
    .bind(crate::oauth_testing::SEALED_SHAPE)
    .execute(&f.pool)
    .await
    .unwrap();

    f.delete(id).await.unwrap();

    let rows: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM oauth_clients) + (SELECT count(*) FROM oauth_grants)",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(rows, 0);
}

/// Scenario "Delete an owned reference": refused naming the server.
#[tokio::test]
async fn an_owned_reference_is_refused_naming_its_server() {
    let f = Fixture::new().await;
    let server = crate::mcp_servers::save_oauth_mcp_server(
        &f.pool,
        &crate::oauth_testing::keys(&f.pool, &df_core::testing::FakeSecretStore::new()),
        f.actor(),
        None,
        &McpServerInput {
            name: "linear".into(),
            url: "https://mcp.linear.app/mcp".into(),
            credential_ref_id: Uuid::nil(),
            scheme: McpCredentialScheme::Bearer,
            private_network: false,
        },
        super::OwnedOAuth {
            new_credential_id: Uuid::now_v7(),
            client: super::McpOAuthInput {
                resource: "https://mcp.linear.app/mcp".into(),
                issuer: "https://auth.linear.app".into(),
                authorization_endpoint: Some("https://auth.linear.app/authorize".into()),
                token_endpoint: "https://auth.linear.app/token".into(),
                client_id: "df".into(),
                scopes: Vec::new(),
                grant_type: crate::oauth_clients::GrantType::AuthorizationCode,
                auth: crate::oauth_clients::TokenEndpointAuth::None,
                secret: super::McpClientSecret::None,
                block_private_addresses: true,
                registered_automatically: false,
            },
            expected_generation: None,
            tokens: None,
        },
    )
    .await
    .unwrap();

    let error = f.delete(server.input.credential_ref_id).await.unwrap_err();

    assert_eq!(
        refusal(error),
        "Credential reference linear-oauth belongs to MCP server linear. Delete the MCP server instead."
    );
    assert_eq!(f.names().await, ["linear-oauth"]);
}

/// "A concurrent assignment": an assignment that holds its share lock on the reference while the
/// delete waits is a user by the time the delete checks.
#[tokio::test]
async fn an_assignment_that_commits_while_the_delete_waits_makes_it_refuse() {
    let f = Fixture::new().await;
    let id = f.credential("forge-bot").await;
    let mut assignment = f.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM credential_refs WHERE id = $1 FOR SHARE")
        .bind(id)
        .execute(&mut *assignment)
        .await
        .unwrap();
    let pool = f.pool.clone();
    let principal = f.principal.clone();
    let roles = f.roles.clone();
    let delete = tokio::spawn(async move {
        let actor = Actor {
            principal: &principal,
            roles: &roles,
        };
        delete_credential_ref(&pool, actor, id).await
    });
    df_test_postgres::wait_for_lock_wait(&f.pool).await;
    sqlx::query("INSERT INTO projects (id, key, name, repo_url, image, base_branch, forge_credential_id) VALUES ($1, 'DF', 'DF', 'https://git.example.org/o/r.git', 'img', 'main', $2)")
        .bind(Uuid::now_v7())
        .bind(id)
        .execute(&mut *assignment)
        .await
        .unwrap();
    assignment.commit().await.unwrap();

    let error = delete.await.unwrap().unwrap_err();

    assert_eq!(
        refusal(error),
        "Credential reference forge-bot is used by project DF."
    );
    assert_eq!(f.names().await, ["forge-bot"]);
}
