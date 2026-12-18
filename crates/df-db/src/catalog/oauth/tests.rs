//! Saving `oauth` credential references with their OAuth client, and the "authorization needed"
//! mark (`specs/forgejo-integration`, `specs/configuration-management`).

use df_core::testing::FakeSecretStore;
use df_core::{ApiUrl, AuthorizationNeededReason, Principal, SecretRef, UserId};
use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    OAuthCredentialInput, clear_authorization_needed, credential_of_client,
    mark_authorization_needed, save_oauth_credential,
};
use crate::catalog::Actor;
use crate::oauth_clients::{self, StoredSecret, TokenEndpointAuth};
use crate::oauth_grants;
use crate::oauth_testing::{keys, tokens};
use crate::pool::DbError;

const GIT: &str = "https://git.example.org";

fn input(name: &str, issuer: &str, client_id: &str, secret: Option<&str>) -> OAuthCredentialInput {
    OAuthCredentialInput {
        new_id: None,
        name: name.into(),
        issuer: ApiUrl::parse(issuer).unwrap(),
        client_id: client_id.into(),
        client_secret_ref: secret.map(|s| SecretRef::parse(s).unwrap()),
        authorization_endpoint: format!("{issuer}/login/oauth/authorize"),
        token_endpoint: format!("{issuer}/login/oauth/access_token"),
        scopes: vec!["read:user".into(), "write:repository".into()],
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

    async fn save(
        &self,
        id: Option<Uuid>,
        input: &OAuthCredentialInput,
        fits: impl Fn(&str) -> bool,
    ) -> Result<Uuid, DbError> {
        let actor = Actor {
            principal: &self.principal,
            roles: &self.roles,
        };
        save_oauth_credential(&self.pool, actor, id, input, fits)
            .await
            .map(|saved| saved.id.as_uuid())
    }

    async fn client(&self, credential: Uuid) -> oauth_clients::Client {
        oauth_clients::get_by_credential(&self.pool, credential)
            .await
            .unwrap()
            .unwrap()
    }

    /// Stores a grant for the client of `credential`.
    async fn connect(&self, credential: Uuid) {
        let client = self.client(credential).await;
        let keys = keys(&self.pool, &FakeSecretStore::new());
        let tokens = tokens(
            "access",
            Some("refresh"),
            Timestamp::now(),
            SignedDuration::from_hours(1),
        );
        let mut conn = self.pool.acquire().await.unwrap();
        oauth_grants::store(&mut conn, &keys, client.id, "instance", &tokens)
            .await
            .unwrap();
    }

    async fn has_grant(&self, credential: Uuid) -> bool {
        let client = self.client(credential).await;
        oauth_grants::find(&self.pool, client.id, "instance")
            .await
            .unwrap()
            .is_some()
    }

    async fn mark(&self, credential: Uuid) {
        let mut conn = self.pool.acquire().await.unwrap();
        mark_authorization_needed(
            &mut conn,
            credential,
            AuthorizationNeededReason::RefreshRejected,
            Timestamp::now(),
        )
        .await
        .unwrap();
    }

    async fn marked(&self, credential: Uuid) -> bool {
        sqlx::query_scalar::<_, bool>(
            "SELECT authorization_needed_since IS NOT NULL FROM credential_refs WHERE id = $1",
        )
        .bind(credential)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn a_new_oauth_credential_stores_its_endpoints_scopes_and_client_authentication() {
    let f = Fixture::new().await;

    let id = f
        .save(
            None,
            &input(
                "forgejo-app",
                GIT,
                "abc",
                Some("k8s://forgejo-oauth/secret"),
            ),
            |_| true,
        )
        .await
        .unwrap();

    let client = f.client(id).await;
    assert_eq!(client.issuer.as_str(), GIT);
    assert_eq!(
        client.authorization_endpoint.as_deref(),
        Some("https://git.example.org/login/oauth/authorize")
    );
    assert_eq!(
        client.token_endpoint,
        "https://git.example.org/login/oauth/access_token"
    );
    assert_eq!(client.scopes, ["read:user", "write:repository"]);
    assert_eq!(client.auth, TokenEndpointAuth::Post);
    assert_eq!(
        client.secret,
        StoredSecret::Reference(SecretRef::parse("k8s://forgejo-oauth/secret").unwrap())
    );
    assert!(!f.has_grant(id).await);
}

#[tokio::test]
async fn an_oauth_credential_without_client_secret_is_a_public_client() {
    let f = Fixture::new().await;

    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();

    let client = f.client(id).await;
    assert_eq!(client.auth, TokenEndpointAuth::None);
    assert_eq!(client.secret, StoredSecret::None);
}

#[tokio::test]
async fn the_audit_entry_of_an_oauth_credential_has_the_client_id_and_the_reference_but_no_value() {
    let f = Fixture::new().await;

    f.save(
        None,
        &input(
            "forgejo-app",
            GIT,
            "abc",
            Some("k8s://forgejo-oauth/secret"),
        ),
        |_| true,
    )
    .await
    .unwrap();

    let details: serde_json::Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'credential_ref.create'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(
        details["after"],
        serde_json::json!({
            "name": "forgejo-app",
            "kind": "oauth",
            "issuer": GIT,
            "client_id": "abc",
            "client_secret_ref": "k8s://forgejo-oauth/secret"
        })
    );
}

#[tokio::test]
async fn a_new_client_id_deletes_the_grant_clears_the_mark_and_bumps_the_generation() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    f.connect(id).await;
    f.mark(id).await;
    let generation = f.client(id).await.generation;

    f.save(Some(id), &input("forgejo-app", GIT, "other", None), |_| {
        true
    })
    .await
    .unwrap();

    assert!(!f.has_grant(id).await);
    assert!(!f.marked(id).await);
    assert_eq!(f.client(id).await.generation, generation + 1);
    assert_eq!(f.client(id).await.client_id, "other");
}

#[tokio::test]
async fn a_new_client_secret_reference_keeps_the_grant_and_the_generation() {
    let f = Fixture::new().await;
    let id = f
        .save(
            None,
            &input(
                "forgejo-app",
                GIT,
                "abc",
                Some("k8s://forgejo-oauth/secret"),
            ),
            |_| true,
        )
        .await
        .unwrap();
    f.connect(id).await;
    let generation = f.client(id).await.generation;

    f.save(
        Some(id),
        &input("forgejo-app", GIT, "abc", Some("k8s://forgejo-oauth/new")),
        |_| true,
    )
    .await
    .unwrap();

    assert!(f.has_grant(id).await);
    assert_eq!(f.client(id).await.generation, generation);
    assert_eq!(
        f.client(id).await.secret,
        StoredSecret::Reference(SecretRef::parse("k8s://forgejo-oauth/new").unwrap())
    );
}

#[tokio::test]
async fn a_new_issuer_is_refused_while_a_project_is_on_another_forge() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    f.connect(id).await;
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, forge_credential_id)
         VALUES (gen_random_uuid(), 'WEB', 'web', 'https://git.example.org/o/r.git', 'img:latest', $1)",
    )
    .bind(id)
    .execute(&f.pool)
    .await
    .unwrap();

    let error = f
        .save(
            Some(id),
            &input("forgejo-app", "https://codeberg.org", "abc", None),
            |repo_url| repo_url.starts_with("https://codeberg.org/"),
        )
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::ProjectOnAnotherForge(key) if key == "WEB"),
        "{error:?}"
    );
    assert_eq!(f.client(id).await.issuer.as_str(), GIT);
    assert!(f.has_grant(id).await, "nothing changed");
}

#[tokio::test]
async fn a_new_issuer_is_saved_when_its_projects_are_on_a_route_with_it() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    f.connect(id).await;
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, forge_credential_id)
         VALUES (gen_random_uuid(), 'WEB', 'web', 'https://forge.example.org/o/r.git', 'img:latest', $1)",
    )
    .bind(id)
    .execute(&f.pool)
    .await
    .unwrap();

    f.save(
        Some(id),
        &input("forgejo-app", "https://forge.example.org", "abc", None),
        |repo_url| repo_url.starts_with("https://forge.example.org/"),
    )
    .await
    .unwrap();

    assert_eq!(
        f.client(id).await.issuer.as_str(),
        "https://forge.example.org"
    );
    assert!(!f.has_grant(id).await);
}

#[tokio::test]
async fn marking_sets_the_reason_and_time_once_and_clearing_removes_them() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    let mut conn = f.pool.acquire().await.unwrap();
    let first = Timestamp::now();

    let marked = mark_authorization_needed(
        &mut conn,
        id,
        AuthorizationNeededReason::RefreshRejected,
        first,
    )
    .await
    .unwrap();
    let again = mark_authorization_needed(
        &mut conn,
        id,
        AuthorizationNeededReason::KeyDiscarded,
        first + SignedDuration::from_secs(60),
    )
    .await
    .unwrap();

    assert_eq!(marked.as_deref(), Some("forgejo-app"));
    assert_eq!(again, None, "the second call does not mark twice");
    let reason: String =
        sqlx::query_scalar("SELECT authorization_needed_reason FROM credential_refs WHERE id = $1")
            .bind(id)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(reason, "refresh-rejected");
    clear_authorization_needed(&mut conn, id).await.unwrap();
    assert!(!f.marked(id).await);
}

fn actor(f: &Fixture) -> Actor<'_> {
    Actor {
        principal: &f.principal,
        roles: &f.roles,
    }
}

#[tokio::test]
async fn a_disconnect_deletes_the_grant_clears_the_mark_bumps_the_generation_and_is_audited() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    f.connect(id).await;
    let client = f.client(id).await;
    sqlx::query("UPDATE oauth_grants SET account = 'df-bot' WHERE oauth_client_id = $1")
        .bind(client.id)
        .execute(&f.pool)
        .await
        .unwrap();
    f.mark(id).await;

    super::disconnect_oauth_credential(&f.pool, actor(&f), id)
        .await
        .unwrap();

    assert!(!f.has_grant(id).await);
    assert!(!f.marked(id).await);
    assert_eq!(f.client(id).await.generation, client.generation + 1);
    let details: serde_json::Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'credential_ref.disconnect'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(details["account"], "df-bot");
}

#[tokio::test]
async fn the_state_of_an_oauth_credential_has_its_account_expiry_and_mark() {
    let f = Fixture::new().await;
    let connected = f
        .save(None, &input("connected", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    f.connect(connected).await;
    sqlx::query("UPDATE oauth_grants SET account = 'df-bot'")
        .execute(&f.pool)
        .await
        .unwrap();
    let lost = f
        .save(None, &input("lost", GIT, "def", None), |_| true)
        .await
        .unwrap();
    f.mark(lost).await;

    let states = super::oauth_states(&f.pool).await.unwrap();

    let of = |id| states.iter().find(|s| s.credential_id == id).unwrap();
    assert!(of(connected).connected);
    assert_eq!(of(connected).account.as_deref(), Some("df-bot"));
    assert!(of(connected).token_expires_at.is_some());
    assert!(!of(lost).connected);
    assert_eq!(
        of(lost).needs_authorization.map(|(reason, _)| reason),
        Some(AuthorizationNeededReason::RefreshRejected)
    );
}

fn project(key: &str, credential: Uuid, repo_url: &str) -> crate::catalog::ProjectInput {
    crate::catalog::ProjectInput {
        key: key.into(),
        name: key.into(),
        repo_url: repo_url.into(),
        issue_tracker_url: None,
        image: "img:latest".into(),
        base_branch: "main".into(),
        adapter_command: vec![],
        forge_credential_id: Some(credential),
        webhook_wake: df_core::webhooks::WebhookWake::default(),
        branch_rewrite_policy: df_core::RewritePolicy::default(),
        agent_branch_globs: vec![],
        subtask_merge: df_core::SubtaskMerge::default(),
        continuation_summary: df_core::ContinuationSummary::default(),
    }
}

#[tokio::test]
async fn a_project_save_is_refused_when_the_credential_does_not_fit_at_save_time() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    let input = project("WEB", id, "https://codeberg.org/o/r.git");

    let refused =
        crate::catalog::save_project_checked(&f.pool, actor(&f), None, &input, &|_, _| false)
            .await
            .unwrap_err();
    let saved =
        crate::catalog::save_project_checked(&f.pool, actor(&f), None, &input, &|kind, url| {
            url.starts_with("https://codeberg.org/") && kind.kind_name().as_str() == "oauth"
        })
        .await;

    assert!(
        matches!(refused, DbError::CredentialOnAnotherForge),
        "{refused:?}"
    );
    assert!(saved.is_ok());
}

/// What a connect started now would keep in the session.
async fn pending(f: &Fixture, credential: Uuid) -> df_core::oauth_connect::PendingConnect {
    let client = f.client(credential).await;
    df_core::oauth_connect::PendingConnect {
        state: "state".into(),
        verifier: "verifier".into(),
        credential_id: credential,
        client_id: client.client_id,
        issuer: client.issuer,
        generation: client.generation,
        started_at: Timestamp::now(),
        return_to: None,
    }
}

async fn store(
    f: &Fixture,
    pending: &df_core::oauth_connect::PendingConnect,
) -> Result<Uuid, DbError> {
    let tokens = tokens(
        "gto_access",
        Some("refresh"),
        Timestamp::now(),
        SignedDuration::from_hours(1),
    );
    super::store_connected(
        &f.pool,
        &keys(&f.pool, &FakeSecretStore::new()),
        actor(f),
        pending,
        &tokens,
        Some("df-bot"),
    )
    .await
}

#[tokio::test]
async fn a_stored_connect_keeps_the_grant_with_its_account_clears_the_mark_and_writes_its_audit_entry()
 {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    f.mark(id).await;

    store(&f, &pending(&f, id).await).await.unwrap();

    assert!(f.has_grant(id).await);
    assert!(!f.marked(id).await);
    let account: Option<String> = sqlx::query_scalar("SELECT account FROM oauth_grants")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(account.as_deref(), Some("df-bot"));
    let (resource, details): (String, serde_json::Value) = sqlx::query_as(
        "SELECT resource_id, details FROM audit_log WHERE action = 'credential_ref.connect'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(resource, "forgejo-app");
    assert_eq!(details["account"], "df-bot");
    assert!(!details.to_string().contains("gto_access"));
}

#[tokio::test]
async fn a_connect_of_a_changed_credential_stores_no_grant_and_no_audit_entry() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    let started = pending(&f, id).await;
    let mut conn = f.pool.acquire().await.unwrap();
    oauth_clients::forget_grants(&mut conn, f.client(id).await.id)
        .await
        .unwrap();
    drop(conn);

    let error = store(&f, &started).await.unwrap_err();

    assert!(matches!(error, DbError::CredentialChanged), "{error}");
    assert!(!f.has_grant(id).await);
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'credential_ref.connect'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(audited, 0);
}

#[tokio::test]
async fn a_connect_after_an_issuer_edit_stores_no_grant() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    let started = pending(&f, id).await;
    sqlx::query("UPDATE oauth_clients SET issuer = 'https://other.example.com'")
        .execute(&f.pool)
        .await
        .unwrap();

    let error = store(&f, &started).await.unwrap_err();

    assert!(matches!(error, DbError::CredentialChanged), "{error}");
    assert!(!f.has_grant(id).await);
}

#[tokio::test]
async fn a_connect_of_a_deleted_credential_stores_no_grant() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    let started = pending(&f, id).await;
    sqlx::query("DELETE FROM credential_refs WHERE id = $1")
        .bind(id)
        .execute(&f.pool)
        .await
        .unwrap();

    let error = store(&f, &started).await.unwrap_err();

    assert!(matches!(error, DbError::CredentialChanged), "{error}");
}

#[tokio::test]
async fn a_grant_stored_before_a_disconnect_is_deleted_by_it() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    store(&f, &pending(&f, id).await).await.unwrap();

    let mut conn = f.pool.acquire().await.unwrap();
    oauth_clients::forget_grants(&mut conn, f.client(id).await.id)
        .await
        .unwrap();
    drop(conn);

    assert!(!f.has_grant(id).await);
}

#[tokio::test]
async fn a_connect_started_after_a_disconnect_stores_its_grant() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    let mut conn = f.pool.acquire().await.unwrap();
    oauth_clients::forget_grants(&mut conn, f.client(id).await.id)
        .await
        .unwrap();
    drop(conn);

    store(&f, &pending(&f, id).await).await.unwrap();

    assert!(f.has_grant(id).await);
}

#[tokio::test]
async fn the_credential_of_a_client_is_found_by_the_client_id_of_the_row() {
    let f = Fixture::new().await;
    let id = f
        .save(None, &input("forgejo-app", GIT, "abc", None), |_| true)
        .await
        .unwrap();
    let client = f.client(id).await;
    let mut conn = f.pool.acquire().await.unwrap();

    assert_eq!(
        credential_of_client(&mut conn, client.id).await.unwrap(),
        Some(id)
    );
    assert_eq!(
        credential_of_client(&mut conn, Uuid::now_v7())
            .await
            .unwrap(),
        None
    );
}

#[test]
fn a_database_error_of_the_oauth_store_survives_the_conversion_as_the_same_error() {
    let invalid = DbError::from(oauth_clients::OAuthStoreError::Db(
        DbError::InvalidIdentifier("grants".into()),
    ));
    let missing = DbError::from(oauth_clients::OAuthStoreError::from(
        sqlx::Error::RowNotFound,
    ));

    assert!(matches!(invalid, DbError::InvalidIdentifier(name) if name == "grants"));
    assert!(matches!(missing, DbError::Sqlx(sqlx::Error::RowNotFound)));
}
