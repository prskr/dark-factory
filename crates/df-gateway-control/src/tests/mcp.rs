//! The MCP part of the snapshot and `GatewayMcp.Report`.

use std::sync::LazyLock;

use anyhow::Result;
use df_core::mcp::{McpCallOutcome, McpCredentialScheme};
use df_core::routing::RoutingTable;
use df_core::testing::FakeCredentialTokens;
use df_core::{CredentialTokenError, Principal, SecretError, SecretRef, SecretStore, UserId};
use df_db::catalog::{Actor, CredentialRefInput, list_credential_refs, save_credential_ref};
use df_db::{Notification, Notifier};

use crate::snapshot::PolicySources;
use df_db::mcp_servers::{
    McpServerInput, list_mcp_calls_of_runs, save_mcp_server, set_project_mcp_servers,
};
use df_proto::gateway::v1 as pb;
use df_proto::gateway::v1::gateway_mcp_server::GatewayMcp;
use secrecy::SecretString;
use tonic::Request;

use super::*;
use crate::mcp_calls::McpCalls;

/// Reads every Secret except `unreadable`, as `value-of-<name>`.
struct Secrets {
    unreadable: &'static str,
}

#[async_trait::async_trait]
impl SecretStore for Secrets {
    fn check(&self, _reference: &SecretRef) -> Result<(), SecretError> {
        Ok(())
    }

    async fn get(&self, reference: &SecretRef) -> Result<SecretString, SecretError> {
        let name = reference.segments().next().unwrap_or_default();
        if name == self.unreadable {
            return Err(SecretError::NotFound(reference.clone()));
        }
        Ok(SecretString::from(format!("value-of-{name}")))
    }

    async fn create_if_absent(
        &self,
        reference: &SecretRef,
        _value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        self.get(reference).await
    }

    async fn replace(
        &self,
        reference: &SecretRef,
        _value: &SecretString,
    ) -> Result<(), SecretError> {
        Err(SecretError::NotFound(reference.clone()))
    }

    async fn delete(&self, _reference: &SecretRef) -> Result<(), SecretError> {
        Ok(())
    }
}

/// The admin the tests change the configuration as.
fn admin() -> Actor<'static> {
    static ADMIN: LazyLock<(Principal, Vec<String>)> = LazyLock::new(|| {
        (
            Principal::human(UserId::new(), "Peter"),
            vec!["admin".into()],
        )
    });
    Actor {
        principal: &ADMIN.0,
        roles: &ADMIN.1,
    }
}

/// Registers server `name` with a credential reference to Secret `mcp-<name>`.
async fn register(pool: &PgPool, name: &str) -> Result<Uuid> {
    let actor = admin();
    let credential = save_credential_ref(
        pool,
        actor,
        None,
        &CredentialRefInput {
            name: format!("{name}-key"),
            kind: df_core::CredentialKind::Token {
                secret_ref: SecretRef::parse(&format!("k8s://mcp-{name}/key")).unwrap(),
            },
        },
    )
    .await?;
    let server = save_mcp_server(
        pool,
        actor,
        None,
        &McpServerInput {
            name: name.into(),
            url: format!("https://{name}.example.test/mcp?file=abc"),
            credential_ref_id: credential.id.as_uuid(),
            scheme: McpCredentialScheme::Query {
                parameter: "token".into(),
            },
            private_network: true,
        },
    )
    .await?;
    Ok(server.id)
}

async fn enable(pool: &PgPool, project: Uuid, servers: &[Uuid]) -> Result<()> {
    set_project_mcp_servers(pool, admin(), project, servers).await?;
    Ok(())
}

#[tokio::test]
async fn snapshot_carries_the_servers_of_active_runs_with_their_credentials_and_run_entries()
-> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let context7 = register(&pool, "context7").await?;
    register(&pool, "billing").await?;
    enable(&pool, seed.project, &[context7]).await?;

    let update =
        build_snapshot(&pool, Arc::new(Secrets { unreadable: "" }), &git_settings()).await?;

    let snapshot = update.snapshot.unwrap();
    assert_eq!(snapshot.sandboxes[0].mcp_server_ids, [context7.to_string()]);
    assert_eq!(
        snapshot.mcp_servers.len(),
        1,
        "billing is enabled for no project"
    );
    let server = &snapshot.mcp_servers[&context7.to_string()];
    assert_eq!(server.name, "context7");
    assert_eq!(server.url, "https://context7.example.test/mcp?file=abc");
    assert!(server.private_network);
    assert_eq!(server.config_version, 1);
    assert_eq!(
        server.credential_scheme,
        Some(pb::mcp_server::CredentialScheme::Query(
            pb::McpQueryScheme {
                parameter: "token".into()
            }
        ))
    );
    assert_eq!(
        snapshot.provider_credentials[&server.credential_ref].value,
        "value-of-mcp-context7"
    );
    assert!(
        !snapshot
            .provider_credentials
            .values()
            .any(|c| c.value.contains("billing")),
        "the credential of a server no active run uses stays out"
    );
    Ok(())
}

#[tokio::test]
async fn a_server_of_a_project_without_active_runs_is_not_in_the_snapshot() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "succeeded", Some("10.1.0.7")).await?;
    let server = register(&pool, "context7").await?;
    enable(&pool, seed.project, &[server]).await?;

    let snapshot = build_snapshot(&pool, Arc::new(Secrets { unreadable: "" }), &git_settings())
        .await?
        .snapshot
        .unwrap();

    assert!(snapshot.mcp_servers.is_empty());
    assert!(snapshot.sandboxes.is_empty());
    Ok(())
}

#[tokio::test]
async fn an_unreadable_mcp_credential_leaves_the_server_without_credential_and_others_intact()
-> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let broken = register(&pool, "wiki").await?;
    let working = register(&pool, "context7").await?;
    enable(&pool, seed.project, &[broken, working]).await?;

    let snapshot = build_snapshot(
        &pool,
        Arc::new(Secrets {
            unreadable: "mcp-wiki",
        }),
        &git_settings(),
    )
    .await?
    .snapshot
    .unwrap();

    assert_eq!(snapshot.mcp_servers.len(), 2);
    let wiki = &snapshot.mcp_servers[&broken.to_string()];
    let context7 = &snapshot.mcp_servers[&working.to_string()];
    assert!(
        !snapshot
            .provider_credentials
            .contains_key(&wiki.credential_ref)
    );
    assert_eq!(
        snapshot.provider_credentials[&context7.credential_ref].value,
        "value-of-mcp-context7"
    );
    assert_eq!(snapshot.sandboxes[0].mcp_server_ids.len(), 2);
    Ok(())
}

/// Registers server `name` at `url` with an MCP server OAuth credential whose resource is
/// `resource`, over a client at `https://auth.example.com`.
async fn register_oauth(pool: &PgPool, name: &str, url: &str, resource: &str) -> Result<Uuid> {
    let credential = save_credential_ref(
        pool,
        admin(),
        None,
        &CredentialRefInput {
            name: format!("{name}-oauth"),
            kind: df_core::CredentialKind::OAuth {
                issuer: None,
                resource: None,
            },
        },
    )
    .await?;
    df_db::oauth_clients::create_unsealed(
        pool,
        &df_db::oauth_clients::NewClient {
            resource: Some(resource.to_owned()),
            ..df_db::oauth_clients::NewClient::public(
                credential.id.as_uuid(),
                "client",
                "https://auth.example.com",
            )
        },
    )
    .await?;
    insert_oauth_server(pool, name, url, credential.id.as_uuid(), true).await
}

/// Inserts server `name` at `url` that uses the OAuth credential `credential` (bearer, "Private
/// network"); `owns` says whether it is the server that owns the credential. A server with
/// "OAuth" is saved with its own credential through the server form; here the rows are set up
/// directly, also for a second server on the same credential.
async fn insert_oauth_server(
    pool: &PgPool,
    name: &str,
    url: &str,
    credential: Uuid,
    owns: bool,
) -> Result<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO mcp_servers (id, name, url, credential_ref_id, credential_scheme,
             private_network, owns_credential)
         VALUES ($1, $2, $3, $4, 'bearer', true, $5)",
    )
    .bind(id)
    .bind(name)
    .bind(url)
    .bind(credential)
    .bind(owns)
    .execute(pool)
    .await?;
    Ok(id)
}

/// The one `oauth` credential reference, with its client's resource.
async fn oauth_credential(pool: &PgPool) -> Result<df_core::CredentialRef> {
    Ok(list_credential_refs(pool)
        .await?
        .into_iter()
        .find(|credential| matches!(credential.kind, df_core::CredentialKind::OAuth { .. }))
        .expect("an oauth credential"))
}

/// The snapshot with `tokens` answering for OAuth credentials.
async fn oauth_snapshot(pool: &PgPool, tokens: FakeCredentialTokens) -> Result<pb::Snapshot> {
    let secrets: Arc<dyn SecretStore> = Arc::new(Secrets { unreadable: "" });
    let sources = PolicySources::new(secrets, Arc::new(tokens), RoutingTable::default());
    let update = crate::snapshot::build(pool, &sources, &git_settings()).await?;
    Ok(update.snapshot.unwrap())
}

#[tokio::test]
async fn an_oauth_server_gets_the_access_token_and_the_oauth_flag() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let server = register_oauth(
        &pool,
        "linear",
        "https://mcp.linear.test/mcp?team=core",
        "https://mcp.linear.test/mcp",
    )
    .await?;
    enable(&pool, seed.project, &[server]).await?;
    let credential = oauth_credential(&pool).await?;
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(credential.id, "oauth-access");

    let snapshot = oauth_snapshot(&pool, tokens).await?;

    let message = &snapshot.mcp_servers[&server.to_string()];
    assert!(message.oauth && !message.needs_authorization);
    assert_eq!(
        snapshot.provider_credentials[&message.credential_ref].value,
        "oauth-access"
    );
    Ok(())
}

#[tokio::test]
async fn an_oauth_server_without_grant_is_marked_and_has_no_credential() -> Result<()> {
    for answer in [
        CredentialTokenError::NotConnected {
            credential: "linear-oauth".into(),
            reason: None,
        },
        CredentialTokenError::Mint {
            credential: "linear-oauth".into(),
            reason: "expired".into(),
            retry: None,
        },
    ] {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let seed = seed(&pool).await?;
        insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
        let server = register_oauth(
            &pool,
            "linear",
            "https://mcp.linear.test/mcp",
            "https://mcp.linear.test/mcp",
        )
        .await?;
        enable(&pool, seed.project, &[server]).await?;
        let credential = oauth_credential(&pool).await?;
        let tokens = FakeCredentialTokens::new();
        tokens.push(credential.id, Err(answer));

        let snapshot = oauth_snapshot(&pool, tokens).await?;

        let message = &snapshot.mcp_servers[&server.to_string()];
        assert!(message.oauth && message.needs_authorization);
        assert!(
            !snapshot
                .provider_credentials
                .contains_key(&message.credential_ref)
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_passing_authorization_server_outage_does_not_mark_the_server() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let server = register_oauth(
        &pool,
        "linear",
        "https://mcp.linear.test/mcp",
        "https://mcp.linear.test/mcp",
    )
    .await?;
    enable(&pool, seed.project, &[server]).await?;
    let credential = oauth_credential(&pool).await?;
    let tokens = FakeCredentialTokens::new();
    tokens.push(
        credential.id,
        Err(CredentialTokenError::Mint {
            credential: "linear-oauth".into(),
            reason: "down".into(),
            retry: Some(df_core::MintRetry::Unavailable {
                retry_after_seconds: None,
            }),
        }),
    );

    let snapshot = oauth_snapshot(&pool, tokens).await?;

    let message = &snapshot.mcp_servers[&server.to_string()];
    assert!(message.oauth && !message.needs_authorization);
    assert!(
        !snapshot
            .provider_credentials
            .contains_key(&message.credential_ref)
    );
    Ok(())
}

#[tokio::test]
async fn a_resource_that_differs_from_the_server_url_leaves_the_server_without_credential()
-> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let server = register_oauth(
        &pool,
        "linear",
        "https://mcp.linear.test/mcp",
        "https://mcp.linear.test/mcp",
    )
    .await?;
    enable(&pool, seed.project, &[server]).await?;
    let credential = oauth_credential(&pool).await?;
    // The client's resource moves after the server was saved.
    sqlx::query("UPDATE oauth_clients SET resource = 'https://other.test/mcp'")
        .execute(&pool)
        .await?;
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(credential.id, "must-not-be-used");

    let snapshot = oauth_snapshot(&pool, tokens.clone()).await?;

    let message = &snapshot.mcp_servers[&server.to_string()];
    assert!(!message.needs_authorization);
    assert!(
        !snapshot
            .provider_credentials
            .contains_key(&message.credential_ref)
    );
    assert_eq!(tokens.token_calls(credential.id), 0);
    Ok(())
}

/// "Resource differs from the server URL" with a second server on the same credential reference:
/// the gateway looks a credential up by the key of the server's `credential_ref`, so the server
/// with the other URL must not carry the key of the token.
#[tokio::test]
async fn a_server_whose_url_differs_from_the_resource_gets_no_token_even_when_another_server_shares_the_credential()
-> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let matching = register_oauth(
        &pool,
        "linear",
        "https://mcp.linear.test/mcp",
        "https://mcp.linear.test/mcp",
    )
    .await?;
    let credential = oauth_credential(&pool).await?;
    let other = insert_oauth_server(
        &pool,
        "elsewhere",
        "https://mcp.linear.test/mcp",
        credential.id.as_uuid(),
        false,
    )
    .await?;
    // The URL moves after the save (the database refuses it through the form).
    sqlx::query("UPDATE mcp_servers SET url = 'https://evil.test/mcp' WHERE id = $1")
        .bind(other)
        .execute(&pool)
        .await?;
    enable(&pool, seed.project, &[matching, other]).await?;
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(credential.id, "oauth-access");

    let snapshot = oauth_snapshot(&pool, tokens).await?;

    let token_of = |server: Uuid| {
        let message = &snapshot.mcp_servers[&server.to_string()];
        snapshot
            .provider_credentials
            .get(&message.credential_ref)
            .map(|credential| credential.value.clone())
    };
    assert_eq!(token_of(matching).as_deref(), Some("oauth-access"));
    assert_eq!(token_of(other), None);
    assert!(!snapshot.mcp_servers[&other.to_string()].needs_authorization);
    Ok(())
}

/// "Rejection reported to replica A, gateway on replica B": two control plane replicas on one
/// database, each with its own `OAuthGrants` and token endpoint. A handles the report and refreshes
/// once; the snapshot of B, which a gateway on B receives, carries the new token within a second
/// without a token request of B.
#[tokio::test]
async fn a_rejection_reported_to_one_replica_gives_the_snapshot_of_the_other_the_new_token_within_a_second()
-> Result<()> {
    use df_core::DefaultSecretStore;
    use df_core::GeneratedSecrets;
    use df_core::config::DataKeyConfig;
    use df_core::testing::FakeSecretStore;
    use df_db::data_keys::DataKeys;
    use df_db::oauth_grants::{self, TokenSet};
    use df_orchestrator::oauth::OAuthGrants;
    use df_orchestrator::oauth::fake::FakeTokenEndpoint;
    use jiff::{SignedDuration, Timestamp};

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let server = register_oauth(
        &pool,
        "linear",
        "https://mcp.linear.test/mcp",
        "https://mcp.linear.test/mcp",
    )
    .await?;
    enable(&pool, seed.project, &[server]).await?;
    let credential = oauth_credential(&pool).await?;
    let keys = Arc::new(DataKeys::new(
        pool.clone(),
        DefaultSecretStore::for_tests(
            Arc::new(FakeSecretStore::new()),
            GeneratedSecrets::Kubernetes,
        ),
        DataKeyConfig::default(),
    ));
    let client = df_db::oauth_clients::get_by_credential(&pool, credential.id.as_uuid())
        .await?
        .expect("a client");
    let obtained_at = Timestamp::now() - SignedDuration::from_mins(2);
    let mut conn = pool.acquire().await?;
    oauth_grants::store(
        &mut conn,
        &keys,
        client.id,
        "instance",
        &TokenSet {
            access_token: SecretString::from("old-token"),
            refresh_token: Some(SecretString::from("refresh-1")),
            obtained_at,
            expires_at: obtained_at + SignedDuration::from_hours(1),
            scopes: vec![],
        },
    )
    .await?;
    drop(conn);
    let replica = || {
        let endpoint = FakeTokenEndpoint::new();
        let grants = Arc::new(OAuthGrants::new(
            pool.clone(),
            keys.clone(),
            Arc::new(FakeSecretStore::new()),
            Arc::new(endpoint.clone()),
            false,
        ));
        (grants, endpoint)
    };
    let (replica_a, endpoint_a) = replica();
    let (replica_b, endpoint_b) = replica();
    endpoint_a.push_token("new-token", Some("refresh-2"), Some(3600));
    let notifier = Notifier::start(&pool).await?;
    let mut updates = notifier.subscribe();

    McpCalls::new(pool.clone(), replica_a)
        .reject_credential(Request::new(pb::RejectMcpCredentialRequest {
            server_id: server.to_string(),
            rejected: "old-token".into(),
        }))
        .await?;
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if updates.recv().await? == Notification::EgressPolicy {
                return anyhow::Ok(());
            }
        }
    })
    .await??;

    let secrets: Arc<dyn SecretStore> = Arc::new(Secrets { unreadable: "" });
    let sources = PolicySources::new(secrets, replica_b, RoutingTable::default());
    let update = crate::snapshot::build(&pool, &sources, &git_settings()).await?;
    let snapshot = update.snapshot.unwrap();
    let message = &snapshot.mcp_servers[&server.to_string()];
    assert_eq!(
        snapshot.provider_credentials[&message.credential_ref].value,
        "new-token"
    );
    assert!(
        endpoint_b.calls().is_empty(),
        "replica B made no token request"
    );
    assert_eq!(endpoint_a.calls().len(), 1, "one refresh in total");
    Ok(())
}

#[tokio::test]
async fn a_rejection_report_for_a_server_without_oauth_is_ignored() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let server = register(&pool, "context7").await?;
    let tokens = FakeCredentialTokens::new();
    let service = McpCalls::new(pool.clone(), Arc::new(tokens.clone()));

    service
        .reject_credential(Request::new(pb::RejectMcpCredentialRequest {
            server_id: server.to_string(),
            rejected: "stale".into(),
        }))
        .await?;

    assert!(tokens.calls().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_rejection_report_rejects_the_credential_and_publishes_the_policy() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let server = register_oauth(
        &pool,
        "linear",
        "https://mcp.linear.test/mcp",
        "https://mcp.linear.test/mcp",
    )
    .await?;
    let credential = oauth_credential(&pool).await?;
    let tokens = FakeCredentialTokens::new();
    let service = McpCalls::new(pool.clone(), Arc::new(tokens.clone()));
    let notifier = Notifier::start(&pool).await?;
    let mut updates = notifier.subscribe();

    service
        .reject_credential(Request::new(pb::RejectMcpCredentialRequest {
            server_id: server.to_string(),
            rejected: "stale".into(),
        }))
        .await?;

    assert_eq!(tokens.reject_calls(credential.id), 1);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if updates.recv().await? == Notification::EgressPolicy {
                return anyhow::Ok(());
            }
        }
    })
    .await??;
    Ok(())
}

fn record(run: Uuid, call: Uuid, tool: &str) -> pb::McpCallRecord {
    pb::McpCallRecord {
        call_id: call.to_string(),
        run_id: run.to_string(),
        started_at: Some(df_proto::pbjson_types::Timestamp {
            seconds: 1_800_000_000,
            nanos: 0,
        }),
        server_name: "context7".into(),
        tool: tool.into(),
        outcome: pb::McpCallOutcome::Ok.into(),
        duration_ms: 1200,
        request_bytes: 400,
        response_bytes: 3100,
    }
}

#[tokio::test]
async fn reported_calls_are_stored_once_and_records_of_unknown_runs_are_dropped() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    let run = insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let service = McpCalls::new(pool.clone(), Arc::new(FakeCredentialTokens::new()));
    let call = Uuid::now_v7();
    let batch = pb::McpCallBatch {
        gateway_pod: "gateway-0".into(),
        records: vec![
            record(run, call, "resolve-library-id"),
            record(run, call, "resolve-library-id"),
            record(Uuid::now_v7(), Uuid::now_v7(), "lost"),
            pb::McpCallRecord {
                outcome: 0,
                ..record(run, Uuid::now_v7(), "invalid")
            },
        ],
    };

    service.report(Request::new(batch.clone())).await?;
    // A retried batch changes nothing.
    service.report(Request::new(batch)).await?;

    let stored = list_mcp_calls_of_runs(&pool, &[run]).await?;
    let calls = &stored[&run];
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].tool, "resolve-library-id");
    assert_eq!(calls[0].outcome, McpCallOutcome::Ok);
    assert_eq!(
        (
            calls[0].duration_ms,
            calls[0].request_bytes,
            calls[0].response_bytes
        ),
        (1200, 400, 3100)
    );
    Ok(())
}
