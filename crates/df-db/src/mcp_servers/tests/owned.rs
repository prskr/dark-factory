//! A server with "OAuth" and its owned credential reference (`mcp-oauth-server-form`,
//! `specs/mcp-servers`, design D2 to D4).

use df_core::AuthorizationNeededReason;
use df_core::testing::FakeSecretStore;
use jiff::{SignedDuration, Timestamp};

use super::*;
use crate::catalog::{McpClientSecret, McpOAuthInput, OwnedOAuth, mark_authorization_needed};
use crate::data_keys::DataKeys;
use crate::oauth_clients::{self, GrantType, StoredSecret, TokenEndpointAuth};
use crate::oauth_grants;
use crate::oauth_testing::{keys, tokens};

const LINEAR: &str = "https://mcp.linear.app/mcp";

struct Fixture {
    pool: PgPool,
    keys: DataKeys,
    principal: Principal,
    roles: Vec<String>,
}

impl Fixture {
    async fn new() -> Self {
        let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
        let (principal, roles) = actor();
        Self {
            keys: keys(&pool, &FakeSecretStore::new()),
            pool,
            principal,
            roles,
        }
    }

    fn actor(&self) -> Actor<'_> {
        Actor {
            principal: &self.principal,
            roles: &self.roles,
        }
    }

    /// Saves `name` with "OAuth": the client of `client`, as the form's discovery produced it.
    async fn save(
        &self,
        id: Option<Uuid>,
        name: &str,
        url: &str,
        private_network: bool,
        owned: OwnedOAuth<'_>,
    ) -> Result<McpServerRecord, DbError> {
        let server = McpServerInput {
            private_network,
            ..oauth_input(name, url, Uuid::nil())
        };
        save_oauth_mcp_server(&self.pool, &self.keys, self.actor(), id, &server, owned).await
    }

    /// Creates `name` with a sign-in client without a secret.
    async fn create(&self, name: &str, url: &str) -> McpServerRecord {
        self.save(None, name, url, false, owned(sign_in(url), None))
            .await
            .unwrap()
    }

    async fn client(&self, server: &McpServerRecord) -> oauth_clients::Client {
        oauth_clients::get_by_credential(&self.pool, server.input.credential_ref_id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn grant(&self, server: &McpServerRecord) -> bool {
        let client = self.client(server).await;
        oauth_grants::find(&self.pool, client.id, "instance")
            .await
            .unwrap()
            .is_some()
    }

    async fn marked(&self, server: &McpServerRecord) -> bool {
        sqlx::query_scalar::<_, bool>(
            "SELECT authorization_needed_since IS NOT NULL FROM credential_refs WHERE id = $1",
        )
        .bind(server.input.credential_ref_id)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn server(&self, server: &McpServerRecord) -> McpServerRecord {
        get_mcp_server(&self.pool, server.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn connect(&self, server: &McpServerRecord) {
        let client = self.client(server).await;
        let pending = df_core::oauth_connect::PendingConnect {
            state: "state".into(),
            verifier: "verifier".into(),
            credential_id: server.input.credential_ref_id,
            client_id: client.client_id,
            issuer: client.issuer,
            generation: client.generation,
            started_at: Timestamp::now(),
            return_to: None,
        };
        crate::catalog::store_connected(
            &self.pool,
            &self.keys,
            self.actor(),
            &pending,
            &tokens(
                "access",
                Some("refresh"),
                Timestamp::now(),
                SignedDuration::from_hours(1),
            ),
            None,
        )
        .await
        .unwrap();
    }

    async fn count(&self, table: &str) -> i64 {
        // The tables of the tests below, never a request value.
        let sql: &'static str = match table {
            "credential_refs" => "SELECT count(*) FROM credential_refs",
            "oauth_clients" => "SELECT count(*) FROM oauth_clients",
            "oauth_grants" => "SELECT count(*) FROM oauth_grants",
            _ => "SELECT count(*) FROM mcp_servers",
        };
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }
}

fn sign_in(resource: &str) -> McpOAuthInput {
    McpOAuthInput {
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

fn client_credentials(resource: &str) -> McpOAuthInput {
    McpOAuthInput {
        authorization_endpoint: None,
        grant_type: GrantType::ClientCredentials,
        auth: TokenEndpointAuth::Basic,
        secret: McpClientSecret::Reference(SecretRef::parse("k8s://agw/secret").unwrap()),
        ..sign_in(resource)
    }
}

fn owned(client: McpOAuthInput, expected_generation: Option<i64>) -> OwnedOAuth<'static> {
    OwnedOAuth {
        new_credential_id: Uuid::now_v7(),
        client,
        expected_generation,
        tokens: None,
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

/// Scenario "Create an OAuth server" (database part).
#[tokio::test]
async fn an_oauth_server_is_stored_with_its_own_credential_reference_and_audited() {
    let f = Fixture::new().await;

    let saved = f.create("linear", LINEAR).await;

    assert!(saved.owns_credential);
    assert_eq!(saved.input.scheme, McpCredentialScheme::Bearer);
    assert_eq!(saved.config_version, 1);
    let client = f.client(&saved).await;
    assert_eq!(client.resource.as_deref(), Some(LINEAR));
    assert_eq!(client.issuer, "https://auth.linear.app/");
    assert_eq!(client.client_id, "df-client");
    assert!(!f.grant(&saved).await);
    let name: String = sqlx::query_scalar("SELECT name FROM credential_refs WHERE id = $1")
        .bind(saved.input.credential_ref_id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(name, "linear-oauth");
    let details: serde_json::Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'mcp_server.create' AND resource_id = 'linear'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(details["after"]["owned_credential"], "linear-oauth");
    let owner = owner_of(&f.pool, saved.input.credential_ref_id)
        .await
        .unwrap();
    assert_eq!(
        owner,
        Some(Owner {
            id: saved.id,
            name: "linear".into()
        })
    );
}

/// "Registration returns a client secret": sealed on save, never in the audit entry.
#[tokio::test]
async fn a_registered_client_secret_is_stored_sealed_and_opens_again() {
    let f = Fixture::new().await;
    let registered = McpOAuthInput {
        auth: TokenEndpointAuth::Basic,
        secret: McpClientSecret::Registered("s3cr3t-value".into()),
        registered_automatically: true,
        ..sign_in(LINEAR)
    };

    let saved = f
        .save(None, "linear", LINEAR, false, owned(registered, None))
        .await
        .unwrap();

    let client = f.client(&saved).await;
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

/// Scenario "Name taken": a credential reference of that name exists; nothing is stored.
#[tokio::test]
async fn a_taken_credential_name_is_a_name_conflict_and_stores_nothing() {
    let f = Fixture::new().await;
    credential(&f.pool, f.actor(), "linear-oauth").await;

    let error = f
        .save(None, "linear", LINEAR, false, owned(sign_in(LINEAR), None))
        .await
        .unwrap_err();

    assert_eq!(
        conflict(error),
        McpServerConflict::Name(
            "A credential reference named `linear-oauth` already exists.".into()
        )
    );
    assert_eq!(f.count("mcp_servers").await, 0);
    assert_eq!(f.count("oauth_clients").await, 0);
    assert_eq!(f.count("credential_refs").await, 1);
}

/// Scenario "Delete an OAuth server".
#[tokio::test]
async fn deleting_an_oauth_server_deletes_its_credential_client_and_grant() {
    let f = Fixture::new().await;
    let saved = f.create("linear", LINEAR).await;
    f.connect(&saved).await;
    assert_eq!(f.count("oauth_grants").await, 1);

    delete_mcp_server(&f.pool, f.actor(), saved.id)
        .await
        .unwrap();

    for table in [
        "mcp_servers",
        "credential_refs",
        "oauth_clients",
        "oauth_grants",
    ] {
        assert_eq!(f.count(table).await, 0, "{table}");
    }
    let details: serde_json::Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'mcp_server.delete'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(details["owned_credential"], "linear-oauth");
}

/// Scenario "Switch to a token".
#[tokio::test]
async fn switching_to_a_token_deletes_the_owned_credential_in_the_same_save() {
    let f = Fixture::new().await;
    let saved = f.create("linear", LINEAR).await;
    f.connect(&saved).await;
    let key = credential(&f.pool, f.actor(), "linear-key").await;

    let switched = save_mcp_server(
        &f.pool,
        f.actor(),
        Some(saved.id),
        &oauth_input("linear", LINEAR, key),
    )
    .await
    .unwrap();

    assert!(!switched.owns_credential);
    assert_eq!(switched.input.credential_ref_id, key);
    assert_eq!(f.count("oauth_clients").await, 0);
    assert_eq!(f.count("oauth_grants").await, 0);
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM credential_refs")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    assert_eq!(names, ["linear-key"]);
}

/// A token server that switches to "OAuth" gets its credential reference.
#[tokio::test]
async fn a_token_server_switched_to_oauth_gets_an_owned_credential() {
    let f = Fixture::new().await;
    let key = credential(&f.pool, f.actor(), "linear-key").await;
    let token_server = save_mcp_server(
        &f.pool,
        f.actor(),
        None,
        &oauth_input("linear", LINEAR, key),
    )
    .await
    .unwrap();

    let saved = f
        .save(
            Some(token_server.id),
            "linear",
            LINEAR,
            false,
            owned(sign_in(LINEAR), None),
        )
        .await
        .unwrap();

    assert!(saved.owns_credential);
    assert_ne!(saved.input.credential_ref_id, key);
    assert_eq!(saved.config_version, token_server.config_version + 1);
}

/// Scenarios "Discovery fails" and "a concurrent change of the owned client aborts the save": a
/// save decided on an older client changes nothing.
#[tokio::test]
async fn a_save_decided_on_an_older_client_is_aborted_and_changes_nothing() {
    let f = Fixture::new().await;
    let saved = f.create("linear", LINEAR).await;
    let generation = f.client(&saved).await.generation;
    // Another save replaces the client first.
    let other = McpOAuthInput {
        client_id: "other".into(),
        ..sign_in(LINEAR)
    };
    f.save(
        Some(saved.id),
        "linear",
        LINEAR,
        false,
        owned(other, Some(generation)),
    )
    .await
    .unwrap();

    let error = f
        .save(
            Some(saved.id),
            "linear",
            LINEAR,
            true,
            owned(sign_in(LINEAR), Some(generation)),
        )
        .await
        .unwrap_err();

    assert_eq!(
        conflict(error),
        McpServerConflict::Changed("The MCP server changed meanwhile. Save again.".into())
    );
    let client = f.client(&saved).await;
    assert_eq!(client.client_id, "other");
    assert!(!f.server(&saved).await.input.private_network);
}

/// Scenario "Other scopes": the client is replaced, the grant and the mark go.
#[tokio::test]
async fn other_scopes_replace_the_client_delete_the_grant_and_clear_the_mark() {
    let f = Fixture::new().await;
    let saved = f.create("linear", LINEAR).await;
    f.connect(&saved).await;
    let mut conn = f.pool.acquire().await.unwrap();
    mark_authorization_needed(
        &mut conn,
        saved.input.credential_ref_id,
        AuthorizationNeededReason::RefreshRejected,
        Timestamp::now(),
    )
    .await
    .unwrap();
    drop(conn);
    let version = f.server(&saved).await.config_version;
    let generation = f.client(&saved).await.generation;
    let changed = McpOAuthInput {
        scopes: vec!["read".into(), "write".into()],
        ..sign_in(LINEAR)
    };

    let after = f
        .save(
            Some(saved.id),
            "linear",
            LINEAR,
            false,
            owned(changed, Some(generation)),
        )
        .await
        .unwrap();

    let client = f.client(&after).await;
    assert_eq!(client.scopes, ["read", "write"]);
    assert_eq!(client.generation, generation + 1);
    assert!(!f.grant(&after).await);
    assert!(!f.marked(&after).await);
    assert_eq!(after.config_version, version + 1);
}

/// Scenario "New host": another resource replaces the client and deletes the grant.
#[tokio::test]
async fn a_new_canonical_url_replaces_the_client_and_deletes_the_grant() {
    let f = Fixture::new().await;
    let saved = f.create("linear", LINEAR).await;
    f.connect(&saved).await;
    let generation = f.client(&saved).await.generation;
    let new_url = "https://mcp2.linear.app/mcp";

    let after = f
        .save(
            Some(saved.id),
            "linear",
            new_url,
            false,
            owned(sign_in(new_url), Some(generation)),
        )
        .await
        .unwrap();

    assert_eq!(f.client(&after).await.resource.as_deref(), Some(new_url));
    assert!(!f.grant(&after).await);
}

/// Scenarios "Query parameter added" and "Only the client secret reference": the client and the
/// grant stay; "Private network" is written to the client in the same save.
#[tokio::test]
async fn a_secret_reference_the_switch_or_a_query_keep_the_grant_and_the_switch_blocks_the_client()
{
    let f = Fixture::new().await;
    let first = McpOAuthInput {
        auth: TokenEndpointAuth::Basic,
        secret: McpClientSecret::Reference(SecretRef::parse("k8s://a/b").unwrap()),
        ..sign_in(LINEAR)
    };
    let saved = f
        .save(None, "linear", LINEAR, true, owned(first, None))
        .await
        .unwrap();
    f.connect(&saved).await;
    let version = f.server(&saved).await.config_version;
    let generation = f.client(&saved).await.generation;
    let second = McpOAuthInput {
        auth: TokenEndpointAuth::Post,
        secret: McpClientSecret::Reference(SecretRef::parse("k8s://c/d").unwrap()),
        block_private_addresses: true,
        ..sign_in(LINEAR)
    };
    let with_query = format!("{LINEAR}?team=core");

    let after = f
        .save(
            Some(saved.id),
            "linear",
            &with_query,
            false,
            owned(second, Some(generation)),
        )
        .await
        .unwrap();

    let client = f.client(&after).await;
    assert!(f.grant(&after).await);
    assert_eq!(client.generation, generation);
    assert_eq!(client.auth, TokenEndpointAuth::Post);
    assert!(
        client.block_private_addresses,
        "the save's switch (off) blocks the control plane's requests"
    );
    assert_eq!(after.input.url, with_query);
    assert_eq!(after.config_version, version + 1);
}

/// Scenario "Client missing": an owned reference without a client gets one.
#[tokio::test]
async fn an_owned_credential_without_a_client_gets_one_on_the_next_save() {
    let f = Fixture::new().await;
    let saved = f.create("linear", LINEAR).await;
    sqlx::query("DELETE FROM oauth_clients")
        .execute(&f.pool)
        .await
        .unwrap();

    let after = f
        .save(
            Some(saved.id),
            "linear",
            LINEAR,
            false,
            owned(sign_in(LINEAR), None),
        )
        .await
        .unwrap();

    assert_eq!(after.input.credential_ref_id, saved.input.credential_ref_id);
    assert_eq!(f.client(&after).await.resource.as_deref(), Some(LINEAR));
}

/// Scenarios "Create with client credentials" and "Save again after a refusal": the first token
/// is stored with the client, the mark is cleared and `config_version` is raised.
#[tokio::test]
async fn saving_client_credentials_stores_the_grant_clears_the_mark_and_raises_the_version() {
    let f = Fixture::new().await;
    let tokens = token_set();
    let saved = f
        .save(
            None,
            "agw",
            LINEAR,
            false,
            OwnedOAuth {
                tokens: Some(&tokens),
                ..owned(client_credentials(LINEAR), None)
            },
        )
        .await
        .unwrap();
    assert!(f.grant(&saved).await);
    let mut conn = f.pool.acquire().await.unwrap();
    mark_authorization_needed(
        &mut conn,
        saved.input.credential_ref_id,
        AuthorizationNeededReason::ClientRejected,
        Timestamp::now(),
    )
    .await
    .unwrap();
    drop(conn);
    let notifier = crate::Notifier::start(&f.pool).await.unwrap();
    let mut updates = notifier.subscribe();
    let version = f.server(&saved).await.config_version;
    let generation = f.client(&saved).await.generation;

    let again = f
        .save(
            Some(saved.id),
            "agw",
            LINEAR,
            false,
            OwnedOAuth {
                tokens: Some(&tokens),
                ..owned(client_credentials(LINEAR), Some(generation))
            },
        )
        .await
        .unwrap();

    assert!(f.grant(&again).await);
    assert!(!f.marked(&again).await);
    assert_eq!(again.config_version, version + 1);
    let announced = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if updates.recv().await.unwrap() == Notification::EgressPolicy {
                return true;
            }
        }
    })
    .await;
    assert_eq!(announced, Ok(true));
}

/// Scenario "Refresh after the switch is turned off": the save that turns "Private network" off
/// blocks the control plane's requests of the owned client.
#[tokio::test]
async fn turning_private_network_off_blocks_the_requests_of_the_owned_client() {
    let f = Fixture::new().await;
    let open = McpOAuthInput {
        block_private_addresses: false,
        ..sign_in(LINEAR)
    };
    let saved = f
        .save(None, "wiki", LINEAR, true, owned(open, None))
        .await
        .unwrap();
    assert!(!f.client(&saved).await.block_private_addresses);
    let generation = f.client(&saved).await.generation;

    let closed = f
        .save(
            Some(saved.id),
            "wiki",
            LINEAR,
            false,
            owned(sign_in(LINEAR), Some(generation)),
        )
        .await
        .unwrap();

    assert!(f.client(&closed).await.block_private_addresses);
}

/// Connect and disconnect of the owned credential raise `config_version` and publish; scenario
/// "Authorization needed" and the two other states of the list.
#[tokio::test]
async fn connect_disconnect_and_the_connection_state_follow_the_owned_credential() {
    let f = Fixture::new().await;
    let linear = f.create("linear", LINEAR).await;
    let notion = f.create("notion", "https://mcp.notion.com/mcp").await;
    let sentry = f.create("sentry", "https://mcp.sentry.dev/mcp").await;
    let notifier = crate::Notifier::start(&f.pool).await.unwrap();
    let mut updates = notifier.subscribe();
    let version = notion.config_version;

    f.connect(&notion).await;
    let mut conn = f.pool.acquire().await.unwrap();
    mark_authorization_needed(
        &mut conn,
        linear.input.credential_ref_id,
        AuthorizationNeededReason::Expired,
        Timestamp::now(),
    )
    .await
    .unwrap();
    drop(conn);

    assert_eq!(f.server(&notion).await.config_version, version + 1);
    let states = connection_states(&f.pool).await.unwrap();
    assert_eq!(
        states[&linear.id].state,
        ConnectionState::AuthorizationNeeded(AuthorizationNeededReason::Expired)
    );
    assert_eq!(states[&notion.id].state, ConnectionState::Connected);
    assert_eq!(states[&sentry.id].state, ConnectionState::NotConnected);
    assert_eq!(
        states[&sentry.id].credential_id,
        sentry.input.credential_ref_id
    );
    crate::catalog::disconnect_oauth_credential(&f.pool, f.actor(), notion.input.credential_ref_id)
        .await
        .unwrap();
    assert_eq!(f.server(&notion).await.config_version, version + 2);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if updates.recv().await.unwrap() == Notification::EgressPolicy {
                return;
            }
        }
    })
    .await
    .expect("a policy notification");
}

/// The credential of an unowned MCP server OAuth reference has no owner.
#[tokio::test]
async fn a_reference_no_server_owns_has_no_owner() {
    let f = Fixture::new().await;
    let notion = oauth_credential(
        &f.pool,
        f.actor(),
        "notion-oauth",
        "https://mcp.notion.com/mcp",
    )
    .await;

    assert_eq!(owner_of(&f.pool, notion).await.unwrap(), None);
}
