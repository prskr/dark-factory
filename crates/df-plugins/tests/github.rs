//! The GitHub component, run by the host against a mock GitHub (spec `github-integration`).

mod common;
mod github_openapi;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use df_core::config::{HostRoute, HostWithApiUrl};
use df_core::routing::RoutingTable;
use df_core::testing::{self, FakeCredentialTokens, TokenCall};
use df_core::{
    AuthorRole, CredentialKind, CredentialRef, CredentialRefId, CredentialToken,
    CredentialTokenError, ForgeClient, IntegrationError, IssueState, MintRetry, NewPullRequest,
    PluginConfig, ProjectId, PullRequestUpdate, RateLimit, SecretRef,
};
use df_plugins::{ForgeRouter, HostCredentialTokens};
use serde_json::json;
use wiremock::matchers::{
    body_json, body_partial_json, body_string_contains, header, header_regex, method, path,
    query_param,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PULLS: &str = "/repos/o/r/pulls";
const NODE_ID: &str = "PR_kwDO7";

/// The plugin `github` serving `github.example`, whose API is the mock `server`.
fn client(server: &MockServer, settings: &[(&str, &str)]) -> anyhow::Result<ForgeRouter> {
    let (plugin, config) =
        common::github_client(common::TOKEN, "github.example", &server.uri(), settings)?;
    common::named_router("github", plugin, config, "https://github.example/o/r.git")
}

fn pr(title: &str, draft: bool) -> serde_json::Value {
    json!({
        "number": 7, "node_id": NODE_ID, "html_url": "http://gh/o/r/pull/7", "title": title,
        "body": "body", "state": "open", "draft": draft, "merged_at": null,
        "head": {"ref": "factory/task/DF-1", "sha": "abc123"}, "base": {"ref": "main", "sha": "def"}
    })
}

fn new_draft() -> NewPullRequest {
    NewPullRequest {
        repo: df_core::RepoRef {
            owner: String::new(),
            name: String::new(),
        },
        head: "factory/task/DF-1".into(),
        base: "main".into(),
        title: "DF-1: Fix login".into(),
        body: "body".into(),
        draft: true,
    }
}

fn ready() -> PullRequestUpdate {
    PullRequestUpdate {
        draft: Some(false),
        ..Default::default()
    }
}

/// A mocked response of the REST operation `operation_id`, checked against GitHub's description.
fn github_response(
    operation_id: &str,
    status: u16,
    body: serde_json::Value,
) -> anyhow::Result<ResponseTemplate> {
    github_openapi::validate_response(operation_id, status, &body)?;
    Ok(ResponseTemplate::new(status).set_body_json(body))
}

/// Every REST request the mock received matches an operation of GitHub's description.
async fn assert_requests_match_the_extract(server: &MockServer) {
    let errors: Vec<String> = server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() != "/graphql")
        .filter_map(|request| github_openapi::validate_received(request).err())
        .map(|err| format!("{err:#}"))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

async fn mount_comment(server: &MockServer) -> anyhow::Result<()> {
    Mock::given(method("POST"))
        .and(path("/repos/o/r/issues/7/comments"))
        .and(body_json(json!({"body": "hello"})))
        .respond_with(github_response(
            "issues/create-comment",
            201,
            json!({"id": 55, "html_url": "http://c/55"}),
        )?)
        .expect(1)
        .mount(server)
        .await;
    Ok(())
}

#[tokio::test]
async fn title_prefix_lifecycle_marks_drafts_in_the_title() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(PULLS))
        .and(body_json(json!({
            "title": "WIP: DF-1: Fix login", "body": "body",
            "head": "factory/task/DF-1", "base": "main"
        })))
        .respond_with(github_response(
            "pulls/create",
            201,
            pr("WIP: DF-1: Fix login", false),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(PULLS))
        .and(query_param("state", "open"))
        .and(query_param("head", "o:factory/task/DF-1"))
        .and(query_param("base", "main"))
        .and(query_param("per_page", "100"))
        .respond_with(github_response(
            "pulls/list",
            200,
            json!([pr("WIP: DF-1: Fix login", false)]),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{PULLS}/7")))
        .respond_with(github_response(
            "pulls/get",
            200,
            pr("WIP: DF-1: Fix login", false),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("{PULLS}/7")))
        .and(body_json(json!({"title": "DF-1: Fix login"})))
        .respond_with(github_response(
            "pulls/update",
            200,
            pr("DF-1: Fix login", false),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    mount_comment(&server).await?;

    let client = client(&server, &[("draft-mode", "title-prefix")])?;
    let project = ProjectId::new();
    let created = client.create_pull_request(&project, new_draft()).await?;
    assert!(created.draft);
    assert_eq!(created.title, "DF-1: Fix login");
    let found = client
        .find_open_pull_request(&project, "factory/task/DF-1", "main")
        .await?
        .expect("open pull request");
    assert_eq!((found.id.number, found.draft), (7, true));
    let updated = client.update_pull_request(&project, 7, ready()).await?;
    assert!(!updated.draft);
    let comment = client.add_issue_comment(&project, 7, "hello").await?;
    assert_eq!(comment.id, "55");
    assert_requests_match_the_extract(&server).await;
    Ok(())
}

#[tokio::test]
async fn native_lifecycle_uses_the_draft_flag_and_graphql() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(PULLS))
        .and(body_json(json!({
            "title": "DF-1: Fix login", "body": "body",
            "head": "factory/task/DF-1", "base": "main", "draft": true
        })))
        .respond_with(github_response(
            "pulls/create",
            201,
            pr("DF-1: Fix login", true),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(PULLS))
        .and(query_param("head", "o:factory/task/DF-1"))
        .respond_with(github_response(
            "pulls/list",
            200,
            json!([pr("DF-1: Fix login", true)]),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{PULLS}/7")))
        .respond_with(github_response(
            "pulls/get",
            200,
            pr("DF-1: Fix login", true),
        )?)
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("markPullRequestReadyForReview"))
        .and(body_partial_json(json!({"variables": {"id": NODE_ID}})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {}})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{PULLS}/7")))
        .respond_with(github_response(
            "pulls/get",
            200,
            pr("DF-1: Fix login", false),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .respond_with(github_response(
            "pulls/update",
            200,
            pr("DF-1: Fix login", false),
        )?)
        .expect(0)
        .mount(&server)
        .await;
    mount_comment(&server).await?;

    let client = client(&server, &[])?;
    let project = ProjectId::new();
    let created = client.create_pull_request(&project, new_draft()).await?;
    assert!(created.draft);
    let found = client
        .find_open_pull_request(&project, "factory/task/DF-1", "main")
        .await?
        .expect("open pull request");
    assert!(found.draft);
    let updated = client.update_pull_request(&project, 7, ready()).await?;
    assert!(!updated.draft);
    client.add_issue_comment(&project, 7, "hello").await?;
    assert_requests_match_the_extract(&server).await;
    Ok(())
}

#[tokio::test]
async fn every_request_carries_the_github_headers_and_the_host_injected_token() -> anyhow::Result<()>
{
    let server = MockServer::start().await;
    let token = format!("Bearer {}", common::TOKEN);
    Mock::given(method("POST"))
        .and(path(PULLS))
        .and(header_regex("user-agent", "^dark-factory-github-plugin/"))
        .and(header("accept", "application/vnd.github+json"))
        .and(header("x-github-api-version", "2026-03-10"))
        .and(header("authorization", token.as_str()))
        .and(header("content-type", "application/json"))
        .respond_with(github_response(
            "pulls/create",
            201,
            pr("WIP: DF-1: Fix login", false),
        )?)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{PULLS}/7")))
        .respond_with(github_response(
            "pulls/get",
            200,
            pr("WIP: DF-1: Fix login", false),
        )?)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .respond_with(github_response(
            "pulls/update",
            200,
            pr("DF-1: Fix login", false),
        )?)
        .mount(&server)
        .await;
    mount_comment(&server).await?;

    let client = client(&server, &[("draft-mode", "title-prefix")])?;
    let project = ProjectId::new();
    client.create_pull_request(&project, new_draft()).await?;
    client.update_pull_request(&project, 7, ready()).await?;
    client.add_issue_comment(&project, 7, "hello").await?;

    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(requests.len(), 4);
    for request in &requests {
        let get = |name: &str| {
            request
                .headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string()
        };
        assert!(
            get("user-agent").starts_with("dark-factory-github-plugin/"),
            "{} {}",
            request.method,
            request.url
        );
        assert_eq!(get("accept"), "application/vnd.github+json");
        assert_eq!(get("x-github-api-version"), "2026-03-10");
        assert_eq!(get("authorization"), token);
    }
    assert_requests_match_the_extract(&server).await;
    Ok(())
}

#[tokio::test]
async fn whoami_is_the_viewer_and_author_roles_follow_the_permission() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("viewer"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data": {"viewer": {"login": "df-bot"}}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/collaborators/alice/permission"))
        .respond_with(github_response(
            "repos/get-collaborator-permission-level",
            200,
            json!({"permission": "write", "role_name": "write", "user": null}),
        )?)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/collaborators/mallory/permission"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"message": "Not Found"})))
        .mount(&server)
        .await;

    let router = client(&server, &[])?;
    let project = ProjectId::new();
    assert_eq!(router.whoami(&project).await?, "df-bot");
    assert_eq!(
        router.author_role(&project, "DF-Bot").await?,
        AuthorRole::Bot
    );
    assert_eq!(
        router.author_role(&project, "alice").await?,
        AuthorRole::Member
    );
    assert_eq!(
        router.author_role(&project, "mallory").await?,
        AuthorRole::Outside
    );
    assert_requests_match_the_extract(&server).await;
    Ok(())
}

#[tokio::test]
async fn closed_issue_with_a_null_body_is_read_with_its_labels() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/issues/9"))
        .respond_with(github_response(
            "issues/get",
            200,
            json!({
                "number": 9, "title": "Login fails", "body": null, "state": "closed",
                "html_url": "https://github.example/o/r/issues/9",
                "labels": [{"name": "bug"}, {"name": "factory"}]
            }),
        )?)
        .expect(1)
        .mount(&server)
        .await;

    let issue = client(&server, &[])?
        .get_issue(&ProjectId::new(), 9)
        .await?;

    assert_eq!(issue.id.number, 9);
    assert_eq!(issue.title, "Login fails");
    assert_eq!(issue.body, "");
    assert_eq!(issue.state, IssueState::Closed);
    assert_eq!(issue.labels, ["bug", "factory"]);
    assert_eq!(issue.url, "https://github.example/o/r/issues/9");
    assert_requests_match_the_extract(&server).await;
    Ok(())
}

#[tokio::test]
async fn rate_limit_with_a_distant_reset_is_returned_without_a_retry() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    let reset = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 600;
    Mock::given(method("POST"))
        .respond_with(
            github_response(
                "issues/create-comment",
                403,
                json!({"message": "API rate limit exceeded"}),
            )?
            .insert_header("x-ratelimit-remaining", "0")
            .insert_header("x-ratelimit-reset", reset.to_string().as_str()),
        )
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server, &[])?
        .add_issue_comment(&ProjectId::new(), 7, "hello")
        .await
        .unwrap_err();
    // Above the host's 30 s retry cap; the first call may spend a while compiling the component.
    assert!(
        matches!(
            err,
            IntegrationError::RateLimited(RateLimit { retry_after_seconds: Some(s), .. })
                if (31..=600).contains(&s)
        ),
        "{err:?}"
    );
    assert_eq!(
        server.received_requests().await.unwrap_or_default().len(),
        1
    );
    assert_requests_match_the_extract(&server).await;
    Ok(())
}

// GitHub App credentials: tokens come from the `CredentialTokens` seam.

fn expiring(value: &str) -> CredentialToken {
    CredentialToken {
        expires_at: Some(jiff::Timestamp::now() + jiff::SignedDuration::from_mins(60)),
        git_username: Some("x-access-token"),
        bot_login: Some("dark-factory-acme[bot]".into()),
        ..testing::fixed_token(value)
    }
}

fn unavailable(seconds: u32) -> CredentialTokenError {
    CredentialTokenError::Mint {
        credential: "gh-app".into(),
        reason: "HTTP 503: GitHub is unavailable".into(),
        retry: Some(MintRetry::Unavailable {
            retry_after_seconds: Some(seconds),
        }),
    }
}

/// A router for a GitHub App credential, and the credential and fake behind it.
fn app_router(
    server: &MockServer,
    api_url: &str,
) -> anyhow::Result<(ForgeRouter, CredentialRef, FakeCredentialTokens)> {
    let credential = common::github_app_credential(api_url);
    let tokens = FakeCredentialTokens::new();
    // The waits of the retry policy are skipped; the tests that check them own their sleeper.
    let router = common::github_router_with_tokens(
        Arc::new(tokens.clone()),
        common::RecordingSleeper::new(None),
        credential.clone(),
        &server.uri(),
        BTreeMap::new(),
    )?;
    Ok((router, credential, tokens))
}

async fn mount_pull(server: &MockServer, authorization: &str, status: u16) -> anyhow::Result<()> {
    let response = if status == 200 {
        github_response("pulls/get", 200, pr("DF-1: Fix login", false))?
    } else {
        ResponseTemplate::new(status).set_body_json(json!({"message": "denied"}))
    };
    Mock::given(method("GET"))
        .and(path(format!("{PULLS}/7")))
        .and(header("authorization", authorization))
        .respond_with(response)
        .mount(server)
        .await;
    Ok(())
}

// Scenario "Minted token".
#[tokio::test]
async fn minted_token_is_the_authorization_the_mock_sees() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    mount_pull(&server, "Bearer ghs_minted", 200).await?;
    let (router, credential, tokens) = app_router(&server, &server.uri())?;
    tokens.push(credential.id, Ok(expiring("ghs_minted")));

    router.get_pull_request(&ProjectId::new(), 7).await?;

    assert_eq!(tokens.token_calls(credential.id), 1);
    Ok(())
}

// Scenario "Credential for another forge".
#[tokio::test]
async fn github_app_for_another_api_url_fails_before_any_token_is_asked() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    let (router, credential, tokens) = app_router(&server, "https://api.github.com")?;
    tokens.push(credential.id, Ok(expiring("ghs_minted")));

    let err = router
        .get_pull_request(&ProjectId::new(), 7)
        .await
        .unwrap_err();

    let IntegrationError::Config(message) = &err else {
        panic!("{err:?}");
    };
    for part in ["gh-app", "https://api.github.com", server.uri().as_str()] {
        assert!(message.contains(part), "{message}");
    }
    assert_eq!(tokens.token_calls(credential.id), 0);
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
    Ok(())
}

// Scenario "Mint answered with 503": the token is fetched inside each attempt.
#[tokio::test]
async fn call_waits_out_each_pause_after_a_failed_mint_and_succeeds() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    mount_pull(&server, "Bearer ghs_minted", 200).await?;
    let credential = common::github_app_credential(&server.uri());
    let tokens = FakeCredentialTokens::new();
    let sleeper = common::RecordingSleeper::new(None);
    let router = common::github_router_with_tokens(
        Arc::new(tokens.clone()),
        sleeper.clone(),
        credential.clone(),
        &server.uri(),
        BTreeMap::new(),
    )?;
    tokens.push(credential.id, Err(unavailable(5)));
    tokens.push(credential.id, Err(unavailable(7)));
    tokens.push(credential.id, Ok(expiring("ghs_minted")));

    router.get_pull_request(&ProjectId::new(), 7).await?;

    assert_eq!(
        sleeper.waits(),
        [
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(7)
        ]
    );
    assert_eq!(tokens.token_calls(credential.id), 3);
    Ok(())
}

/// A mock GitHub that answers `GET /app`, the mint with `503` (no `retry-after`) `failures`
/// times and then with the token `ghs_minted`, and the pull request read with that token.
async fn mount_mint(server: &MockServer, failures: u64) -> anyhow::Result<()> {
    Mock::given(method("GET"))
        .and(path("/app"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"slug": "dark-factory-acme"})),
        )
        .mount(server)
        .await;
    let mint = || path("/app/installations/678/access_tokens");
    if failures > 0 {
        Mock::given(method("POST"))
            .and(mint())
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(failures)
            .mount(server)
            .await;
    }
    Mock::given(method("POST"))
        .and(mint())
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "token": "ghs_minted",
            "expires_at": (jiff::Timestamp::now() + jiff::SignedDuration::from_mins(60)).to_string(),
        })))
        .mount(server)
        .await;
    mount_pull(server, "Bearer ghs_minted", 200).await
}

/// A router whose token implementation is the real one, on a clock that the retry waits move.
fn minting_router(
    server: &MockServer,
    sleeper: Arc<common::RecordingSleeper>,
    clock: Arc<common::TestClock>,
) -> anyhow::Result<(ForgeRouter, String)> {
    let pem = df_plugins_test_key();
    let credential = common::github_app_credential(&server.uri());
    let secrets = testing::FakeSecretStore::new();
    let key_ref = credential
        .secret_ref()
        .ok_or_else(|| anyhow::anyhow!("a GitHub App credential has a private key reference"))?;
    secrets.insert(key_ref, pem.clone());
    let tokens = HostCredentialTokens::with_clock(Arc::new(secrets), routing_for(server), clock)?;
    let router = common::github_router_with_tokens(
        Arc::new(tokens),
        sleeper,
        credential,
        &server.uri(),
        BTreeMap::new(),
    )?;
    Ok((router, pem))
}

// Scenarios "Mint answered with 503" and "Recovery within a call", with the real token
// implementation and a mock mint endpoint that answers two plain 503s (no `retry-after`).
#[tokio::test]
async fn call_waits_out_the_pause_of_two_plain_503s_and_succeeds_with_the_third_mint()
-> anyhow::Result<()> {
    let server = MockServer::start().await;
    mount_mint(&server, 2).await?;
    let clock = common::TestClock::new();
    let sleeper = common::RecordingSleeper::new(Some(clock.clone()));
    let (router, _) = minting_router(&server, sleeper.clone(), clock)?;

    router.get_pull_request(&ProjectId::new(), 7).await?;

    let mints = server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .count();
    assert_eq!(mints, 3);
    // The pause after a failed mint without `retry-after` is 5 s; each retry waits it out.
    assert_eq!(
        sleeper.waits(),
        [
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5)
        ]
    );
    Ok(())
}

// Scenario "Token not persisted": the log of a plugin call at `trace` level holds neither the
// token, the JWT nor the private key.
#[tokio::test]
async fn trace_log_of_a_plugin_call_with_a_minted_token_holds_no_token_jwt_or_key()
-> anyhow::Result<()> {
    let (captured, _guard) = df_telemetry::testing::capture("trace");
    let server = MockServer::start().await;
    mount_mint(&server, 0).await?;
    let clock = common::TestClock::new();
    let (router, pem) = minting_router(&server, common::RecordingSleeper::new(None), clock)?;

    router.get_pull_request(&ProjectId::new(), 7).await?;

    let requests = server.received_requests().await.unwrap_or_default();
    let jwt = requests
        .iter()
        .find(|r| r.method.as_str() == "POST")
        .and_then(|r| r.headers.get("authorization"))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned)
        .expect("the mint request carries the JWT");
    let log = captured.text();
    assert!(!log.is_empty());
    let key_body = pem.lines().nth(1).expect("a PEM body line");
    for secret in ["ghs_minted", jwt.as_str(), key_body] {
        assert!(!log.contains(secret), "a secret reached the log");
    }
    Ok(())
}

fn routing_for(server: &MockServer) -> RoutingTable {
    let mut config = PluginConfig::new("/github.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: "github.example".into(),
        api_url: server.uri(),
    })];
    RoutingTable::from_plugins_allowing_plain_http(&BTreeMap::from([(
        "github".to_string(),
        config,
    )]))
    .expect("a valid table")
}

/// A 2048-bit RSA key as PKCS#1 PEM.
fn df_plugins_test_key() -> String {
    use rsa::pkcs1::EncodeRsaPrivateKey;
    rsa::PrivateKey::new(&mut getrandom::SysRng, 2048)
        .expect("a generated key")
        .to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
        .expect("a PEM key")
        .to_string()
}

// Scenario "Revoked GitHub App token".
#[tokio::test]
async fn revoked_token_is_rejected_once_and_the_call_runs_again_with_the_new_one()
-> anyhow::Result<()> {
    let server = MockServer::start().await;
    mount_pull(&server, "Bearer ghs_old", 401).await?;
    mount_pull(&server, "Bearer ghs_new", 200).await?;
    let (router, credential, tokens) = app_router(&server, &server.uri())?;
    tokens.push(credential.id, Ok(expiring("ghs_old")));
    tokens.push(credential.id, Ok(expiring("ghs_new")));

    router.get_pull_request(&ProjectId::new(), 7).await?;

    assert_eq!(
        tokens.calls(),
        [
            TokenCall::Token(credential.id),
            TokenCall::Reject {
                credential: credential.id,
                was_current: true
            },
            TokenCall::Token(credential.id),
        ]
    );
    Ok(())
}

// Scenario "Still unauthorized".
#[tokio::test]
async fn second_unauthorized_answer_fails_without_a_third_attempt() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    mount_pull(&server, "Bearer ghs_old", 401).await?;
    mount_pull(&server, "Bearer ghs_new", 401).await?;
    let (router, credential, tokens) = app_router(&server, &server.uri())?;
    tokens.push(credential.id, Ok(expiring("ghs_old")));
    tokens.push(credential.id, Ok(expiring("ghs_new")));

    let err = router
        .get_pull_request(&ProjectId::new(), 7)
        .await
        .unwrap_err();

    assert!(matches!(err, IntegrationError::Unauthorized(_)), "{err:?}");
    assert_eq!(
        server.received_requests().await.unwrap_or_default().len(),
        2
    );
    assert_eq!(tokens.reject_calls(credential.id), 1);
    Ok(())
}

// Scenario "Missing permission".
#[tokio::test]
async fn forbidden_answer_keeps_the_token_and_makes_one_attempt() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    mount_pull(&server, "Bearer ghs_old", 403).await?;
    let (router, credential, tokens) = app_router(&server, &server.uri())?;
    tokens.push(credential.id, Ok(expiring("ghs_old")));

    let err = router
        .get_pull_request(&ProjectId::new(), 7)
        .await
        .unwrap_err();

    assert!(matches!(err, IntegrationError::Unauthorized(_)), "{err:?}");
    assert_eq!(
        server.received_requests().await.unwrap_or_default().len(),
        1
    );
    assert_eq!(tokens.reject_calls(credential.id), 0);
    Ok(())
}

// Scenario "Fixed token rejected".
#[tokio::test]
async fn fixed_token_rejected_with_401_is_not_replaced() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    mount_pull(&server, "Bearer fixed", 401).await?;
    let credential = CredentialRef {
        id: CredentialRefId::new(),
        name: "forge".into(),
        kind: CredentialKind::Token {
            secret_ref: SecretRef::parse("k8s://forge/token")?,
        },
    };
    let tokens = FakeCredentialTokens::new();
    tokens.push_fixed(credential.id, "fixed");
    let router = common::github_router_with_tokens(
        Arc::new(tokens.clone()),
        common::RecordingSleeper::new(None),
        credential.clone(),
        &server.uri(),
        BTreeMap::new(),
    )?;

    let err = router
        .get_pull_request(&ProjectId::new(), 7)
        .await
        .unwrap_err();

    assert!(matches!(err, IntegrationError::Unauthorized(_)), "{err:?}");
    assert_eq!(
        server.received_requests().await.unwrap_or_default().len(),
        1
    );
    assert_eq!(tokens.reject_calls(credential.id), 0);
    Ok(())
}

// Scenario "GitHub App bot": the host sets `bot-login`, so `whoami` needs no request.
#[tokio::test]
async fn whoami_returns_the_host_set_bot_login_without_a_request() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    let (router, credential, tokens) = app_router(&server, &server.uri())?;
    tokens.push(credential.id, Ok(expiring("ghs_minted")));

    let login = router.whoami(&ProjectId::new()).await?;

    assert_eq!(login, "dark-factory-acme[bot]");
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
    Ok(())
}
