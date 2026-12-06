//! Saving MCP server OAuth credential references (`specs/configuration-management`, "MCP server
//! OAuth in the credential form", "Editing an MCP server OAuth credential reference", "Private
//! network of an MCP server OAuth credential reference").

use df_core::mcp::McpCredentialScheme;
use df_core::testing::FakeSecretStore;
use df_core::{AuthorizationNeededReason, Principal, SecretRef, UserId};
use jiff::{SignedDuration, Timestamp};
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    ADMIN_ROLE, McpClientSecret, McpOAuthInput, McpOAuthRefusal, save_mcp_oauth_credential,
    store_client_credentials_grant,
};
use crate::catalog::{
    Actor, CredentialRefInput, KIND_FIXED, OAuthCredentialInput, mark_authorization_needed,
    save_credential_ref, save_oauth_credential,
};
use crate::data_keys::DataKeys;
use crate::mcp_servers::{McpServerInput, get_mcp_server, save_mcp_server};
use crate::oauth_clients::{self, GrantType, StoredSecret, TokenEndpointAuth};
use crate::oauth_grants;
use crate::oauth_testing::{keys, tokens};
use crate::pool::DbError;

const LINEAR: &str = "https://mcp.linear.app/mcp";
const LINEAR_2: &str = "https://mcp2.linear.app/mcp";

struct Fixture {
    pool: PgPool,
    keys: DataKeys,
    principal: Principal,
    admin: Vec<String>,
    member: Vec<String>,
}

impl Fixture {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        Self {
            keys: keys(&pool, &FakeSecretStore::new()),
            pool,
            principal: Principal::human(UserId::new(), "Peter"),
            admin: vec!["board-member".into(), ADMIN_ROLE.into()],
            member: vec!["board-member".into()],
        }
    }

    fn admin(&self) -> Actor<'_> {
        Actor {
            principal: &self.principal,
            roles: &self.admin,
        }
    }

    fn member(&self) -> Actor<'_> {
        Actor {
            principal: &self.principal,
            roles: &self.member,
        }
    }

    async fn save(
        &self,
        actor: Actor<'_>,
        id: Option<Uuid>,
        input: McpOAuthInput,
    ) -> Result<Uuid, DbError> {
        save_mcp_oauth_credential(&self.pool, &self.keys, actor, id, input)
            .await
            .map(|saved| saved.id.as_uuid())
    }

    async fn client(&self, credential: Uuid) -> oauth_clients::Client {
        oauth_clients::get_by_credential(&self.pool, credential)
            .await
            .unwrap()
            .unwrap()
    }

    async fn grant(&self, credential: Uuid) -> bool {
        let client = self.client(credential).await;
        oauth_grants::find(&self.pool, client.id, "instance")
            .await
            .unwrap()
            .is_some()
    }

    async fn connect(&self, credential: Uuid, account: Option<&str>) {
        let client = self.client(credential).await;
        let pending = df_core::oauth_connect::PendingConnect {
            state: "state".into(),
            verifier: "verifier".into(),
            credential_id: credential,
            client_id: client.client_id,
            issuer: client.issuer,
            generation: client.generation,
            started_at: Timestamp::now(),
        };
        crate::catalog::store_connected(
            &self.pool,
            &self.keys,
            self.admin(),
            &pending,
            &tokens(
                "access",
                Some("refresh"),
                Timestamp::now(),
                SignedDuration::from_hours(1),
            ),
            account,
        )
        .await
        .unwrap();
    }

    async fn server(&self, name: &str, url: &str, credential: Uuid) -> Result<Uuid, DbError> {
        save_mcp_server(
            &self.pool,
            self.admin(),
            None,
            &McpServerInput {
                name: name.into(),
                url: url.into(),
                credential_ref_id: credential,
                scheme: McpCredentialScheme::Bearer,
                private_network: false,
            },
        )
        .await
        .map(|saved| saved.id)
    }

    async fn config_version(&self, server: Uuid) -> i64 {
        get_mcp_server(&self.pool, server)
            .await
            .unwrap()
            .unwrap()
            .config_version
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

fn input(name: &str, resource: &str) -> McpOAuthInput {
    McpOAuthInput {
        name: name.into(),
        resource: resource.into(),
        issuer: "https://auth.linear.app/".into(),
        authorization_endpoint: Some("https://auth.linear.app/authorize".into()),
        token_endpoint: "https://auth.linear.app/token".into(),
        client_id: "df-client".into(),
        scopes: vec!["read".into()],
        grant_type: GrantType::AuthorizationCode,
        auth: TokenEndpointAuth::None,
        secret: McpClientSecret::None,
        block_private_addresses: true,
        registered_automatically: false,
    }
}

fn client_credentials(name: &str, resource: &str) -> McpOAuthInput {
    McpOAuthInput {
        authorization_endpoint: None,
        grant_type: GrantType::ClientCredentials,
        auth: TokenEndpointAuth::Basic,
        secret: McpClientSecret::Reference(SecretRef::parse("k8s://agw/secret").unwrap()),
        ..input(name, resource)
    }
}

fn token_set() -> oauth_grants::TokenSet {
    tokens(
        "cc-access",
        None,
        Timestamp::now(),
        SignedDuration::from_mins(5),
    )
}

/// Scenario "Create".
#[tokio::test]
async fn a_new_mcp_oauth_credential_stores_its_client_with_the_resource_and_issuer_as_written() {
    let f = Fixture::new().await;

    let id = f
        .save(f.member(), None, input("linear-oauth", LINEAR))
        .await
        .unwrap();

    let client = f.client(id).await;
    assert_eq!(client.resource.as_deref(), Some(LINEAR));
    assert_eq!(client.issuer, "https://auth.linear.app/");
    assert_eq!(client.client_id, "df-client");
    assert!(client.block_private_addresses);
    assert!(!f.grant(id).await);
    assert!(!f.marked(id).await);
}

/// "Registration returns a client secret": a secret of the registration is sealed on save.
#[tokio::test]
async fn a_registered_client_secret_is_stored_sealed_and_opens_again() {
    let f = Fixture::new().await;
    let mut registered = input("linear-oauth", LINEAR);
    registered.auth = TokenEndpointAuth::Basic;
    registered.secret = McpClientSecret::Registered("s3cr3t-value".into());

    let id = f.save(f.member(), None, registered).await.unwrap();

    let client = f.client(id).await;
    let StoredSecret::Registered(sealed) = &client.secret else {
        panic!("a sealed secret, got {:?}", client.secret);
    };
    assert!(!sealed.contains("s3cr3t-value"));
    let opened = oauth_clients::open_secret(&f.keys, &client).await.unwrap();
    assert_eq!(
        secrecy::ExposeSecret::expose_secret(&opened.unwrap()),
        "s3cr3t-value"
    );
    let audit: Vec<String> = sqlx::query_scalar("SELECT details::text FROM audit_log")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    assert!(audit.iter().all(|entry| !entry.contains("s3cr3t-value")));
}

/// "Edit": a new client secret reference or "Private network" keeps the grant and the generation.
#[tokio::test]
async fn another_secret_reference_or_private_network_keeps_the_grant() {
    let f = Fixture::new().await;
    let mut first = input("linear-oauth", LINEAR);
    first.auth = TokenEndpointAuth::Basic;
    first.secret = McpClientSecret::Reference(SecretRef::parse("k8s://a/b").unwrap());
    let id = f.save(f.admin(), None, first).await.unwrap();
    f.connect(id, None).await;
    let generation = f.client(id).await.generation;

    let mut second = input("linear-oauth", LINEAR);
    second.auth = TokenEndpointAuth::Post;
    second.secret = McpClientSecret::Reference(SecretRef::parse("k8s://c/d").unwrap());
    second.block_private_addresses = false;
    f.save(f.admin(), Some(id), second).await.unwrap();

    let client = f.client(id).await;
    assert!(f.grant(id).await);
    assert_eq!(client.generation, generation);
    assert_eq!(client.auth, TokenEndpointAuth::Post);
    assert!(!client.block_private_addresses);
}

/// Scenario "Discovery again on edit": another scope replaces the client and deletes the grant
/// without a board alert.
#[tokio::test]
async fn another_client_or_scopes_replace_the_client_and_delete_the_grant() {
    let f = Fixture::new().await;
    let id = f
        .save(f.member(), None, input("linear-oauth", LINEAR))
        .await
        .unwrap();
    f.connect(id, None).await;
    let generation = f.client(id).await.generation;
    let mut conn = f.pool.acquire().await.unwrap();
    mark_authorization_needed(
        &mut conn,
        id,
        AuthorizationNeededReason::RefreshRejected,
        Timestamp::now(),
    )
    .await
    .unwrap();
    drop(conn);

    let mut changed = input("linear-oauth", LINEAR);
    changed.scopes = vec!["read".into(), "write".into()];
    changed.client_id = "new-client".into();
    f.save(f.member(), Some(id), changed).await.unwrap();

    let client = f.client(id).await;
    assert_eq!(client.client_id, "new-client");
    assert_eq!(client.generation, generation + 1);
    assert!(!f.grant(id).await);
    assert!(!f.marked(id).await);
}

/// Scenario "New URL of a used credential".
#[tokio::test]
async fn the_canonical_url_of_a_used_credential_cannot_change() {
    let f = Fixture::new().await;
    let id = f
        .save(f.member(), None, input("linear-oauth", LINEAR))
        .await
        .unwrap();
    f.server("linear", LINEAR, id).await.unwrap();

    let error = f
        .save(f.member(), Some(id), input("linear-oauth", LINEAR_2))
        .await
        .unwrap_err();

    assert!(
        matches!(&error, DbError::McpOAuth(McpOAuthRefusal::UrlOfUsedCredential(server)) if server == "linear"),
        "{error:?}"
    );
    assert_eq!(f.client(id).await.resource.as_deref(), Some(LINEAR));
    // The same canonical URL (a trailing slash) is another spelling, not another URL.
    f.save(
        f.member(),
        Some(id),
        input("linear-oauth", "https://mcp.linear.app/mcp/"),
    )
    .await
    .unwrap();
}

/// Scenario "URL edit and server assignment at once": exactly one of the saves succeeds.
#[tokio::test]
async fn a_url_edit_and_a_server_assignment_at_once_let_exactly_one_win() {
    let f = Fixture::new().await;
    for round in 0..6 {
        let id = f
            .save(f.member(), None, input(&format!("linear-{round}"), LINEAR))
            .await
            .unwrap();

        let server_name = format!("linear{round}");
        let (edit, assign) = tokio::join!(
            f.save(
                f.member(),
                Some(id),
                input(&format!("linear-{round}"), LINEAR_2)
            ),
            f.server(&server_name, LINEAR, id),
        );

        assert!(edit.is_ok() ^ assign.is_ok(), "{edit:?} / {assign:?}");
        let resource = f.client(id).await.resource.unwrap();
        if assign.is_ok() {
            assert_eq!(resource, LINEAR);
        }
    }
}

/// Scenarios "OAuth to token" (database part), "Forgejo OAuth to MCP server OAuth".
#[tokio::test]
async fn the_kind_is_fixed_between_forgejo_and_mcp_and_to_token() {
    let f = Fixture::new().await;
    let mcp = f
        .save(f.member(), None, input("linear-oauth", LINEAR))
        .await
        .unwrap();
    let forgejo = save_oauth_credential(
        &f.pool,
        f.member(),
        None,
        &OAuthCredentialInput {
            name: "forgejo-app".into(),
            issuer: df_core::ApiUrl::parse("https://git.example.org").unwrap(),
            client_id: "abc".into(),
            client_secret_ref: None,
            authorization_endpoint: "https://git.example.org/authorize".into(),
            token_endpoint: "https://git.example.org/token".into(),
            scopes: vec![],
        },
        |_| true,
    )
    .await
    .unwrap()
    .id
    .as_uuid();

    let to_mcp = f
        .save(f.member(), Some(forgejo), input("forgejo-app", LINEAR))
        .await;
    let to_forgejo = save_oauth_credential(
        &f.pool,
        f.member(),
        Some(mcp),
        &OAuthCredentialInput {
            name: "linear-oauth".into(),
            issuer: df_core::ApiUrl::parse("https://git.example.org").unwrap(),
            client_id: "abc".into(),
            client_secret_ref: None,
            authorization_endpoint: "https://git.example.org/authorize".into(),
            token_endpoint: "https://git.example.org/token".into(),
            scopes: vec![],
        },
        |_| true,
    )
    .await;
    let to_token = save_credential_ref(
        &f.pool,
        f.member(),
        Some(mcp),
        &CredentialRefInput {
            name: "linear-oauth".into(),
            kind: df_core::CredentialKind::Token {
                secret_ref: SecretRef::parse("k8s://a/b").unwrap(),
            },
        },
    )
    .await;

    for result in [to_mcp.map(drop), to_forgejo.map(drop), to_token.map(drop)] {
        assert!(
            matches!(result, Err(DbError::CredentialKind(ref text)) if text == KIND_FIXED),
            "{result:?}"
        );
    }
    assert!(f.client(forgejo).await.resource.is_none());
    assert_eq!(f.client(mcp).await.resource.as_deref(), Some(LINEAR));
}

/// Scenarios "Board member without admin" (database part), "Board member edits another field" and
/// "Board member changes the URL of a private-network credential".
#[tokio::test]
async fn only_admins_turn_private_network_on_or_change_the_url_while_it_is_on() {
    let f = Fixture::new().await;
    let mut private = input("wiki-oauth", LINEAR);
    private.block_private_addresses = false;

    let refused = f.save(f.member(), None, private).await;
    assert!(
        matches!(
            refused,
            Err(DbError::McpOAuth(McpOAuthRefusal::PrivateNetwork))
        ),
        "{refused:?}"
    );
    let mut private = input("wiki-oauth", LINEAR);
    private.block_private_addresses = false;
    let id = f.save(f.admin(), None, private).await.unwrap();

    let mut scopes = input("wiki-oauth", LINEAR);
    scopes.block_private_addresses = false;
    scopes.scopes = vec!["other".into()];
    f.save(f.member(), Some(id), scopes).await.unwrap();
    assert!(!f.client(id).await.block_private_addresses);

    let mut url = input("wiki-oauth", LINEAR_2);
    url.block_private_addresses = false;
    let refused = f.save(f.member(), Some(id), url).await;
    assert!(
        matches!(
            refused,
            Err(DbError::McpOAuth(McpOAuthRefusal::UrlWhilePrivate))
        ),
        "{refused:?}"
    );
    assert_eq!(f.client(id).await.resource.as_deref(), Some(LINEAR));

    let switch_off = f
        .save(f.member(), Some(id), input("wiki-oauth", LINEAR))
        .await;
    assert!(
        matches!(
            switch_off,
            Err(DbError::McpOAuth(McpOAuthRefusal::PrivateNetwork))
        ),
        "{switch_off:?}"
    );
}

/// Scenarios "Create with client credentials" (database part) and "Save again after a
/// refusal": the grant is stored with the client, the mark is cleared and the servers using it
/// change and publish.
#[tokio::test]
async fn saving_client_credentials_stores_the_grant_clears_the_mark_and_touches_the_servers() {
    let f = Fixture::new().await;
    let id = store_client_credentials_grant(
        &f.pool,
        &f.keys,
        f.member(),
        None,
        client_credentials("agw-oauth", LINEAR),
        &token_set(),
    )
    .await
    .unwrap()
    .id
    .as_uuid();
    assert!(f.grant(id).await);
    let server = f.server("agw", LINEAR, id).await.unwrap();
    let mut conn = f.pool.acquire().await.unwrap();
    mark_authorization_needed(
        &mut conn,
        id,
        AuthorizationNeededReason::ClientRejected,
        Timestamp::now(),
    )
    .await
    .unwrap();
    drop(conn);
    let version = f.config_version(server).await;
    let notifier = crate::Notifier::start(&f.pool).await.unwrap();
    let mut updates = notifier.subscribe();

    store_client_credentials_grant(
        &f.pool,
        &f.keys,
        f.member(),
        Some(id),
        client_credentials("agw-oauth", LINEAR),
        &token_set(),
    )
    .await
    .unwrap();

    assert!(f.grant(id).await);
    assert!(!f.marked(id).await);
    assert_eq!(f.config_version(server).await, version + 1);
    let announced = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if updates.recv().await.unwrap() == crate::Notification::EgressPolicy {
                return true;
            }
        }
    })
    .await;
    assert_eq!(announced, Ok(true));
}

/// Task 3.5: connect, disconnect and a lost grant increase `config_version` of the servers that
/// use the credential; a grant stored without account reads back with none.
#[tokio::test]
async fn connect_and_disconnect_increase_the_config_version_of_the_servers_of_a_credential() {
    let f = Fixture::new().await;
    let id = f
        .save(f.member(), None, input("linear-oauth", LINEAR))
        .await
        .unwrap();
    let server = f.server("linear", LINEAR, id).await.unwrap();
    let notifier = crate::Notifier::start(&f.pool).await.unwrap();
    let mut updates = notifier.subscribe();
    let version = f.config_version(server).await;

    f.connect(id, None).await;
    assert_eq!(f.config_version(server).await, version + 1);
    let states = crate::catalog::oauth_states(&f.pool).await.unwrap();
    let state = states.iter().find(|s| s.credential_id == id).unwrap();
    assert!(state.connected);
    assert_eq!(state.account, None);

    crate::catalog::disconnect_oauth_credential(&f.pool, f.admin(), id)
        .await
        .unwrap();
    assert_eq!(f.config_version(server).await, version + 2);

    let mut seen = 0;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while seen < 2 {
            if updates.recv().await.unwrap() == crate::Notification::EgressPolicy {
                seen += 1;
            }
        }
    })
    .await
    .expect("a policy notification for the connect and one for the disconnect");
}
