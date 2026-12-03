//! The GitHub App minter against a mock GitHub (`specs/credential-tokens`).

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use df_core::config::{HostRoute, HostWithApiUrl};
use df_core::testing::FakeSecretStore;
use df_core::{ApiUrl, CredentialRefId, PluginConfig, SecretRef};
use jiff::{SignedDuration, Timestamp};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::SystemClock;
use super::super::jwt::tests::pkcs1_pem;
use super::*;

const BODY_MARKER: &str = "marker-7c1e-body";

fn key_ref() -> SecretRef {
    SecretRef::parse("k8s://gh-app/private-key").unwrap()
}

fn credential(api_url: &str) -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: "gh-app".into(),
        kind: CredentialKind::GitHubApp {
            secret_ref: key_ref(),
            app_id: 12345,
            installation_id: 678,
            api_url: ApiUrl::parse(api_url).unwrap(),
        },
    }
}

fn routes(plugin: &str, api_url: &str) -> RoutingTable {
    let mut config = PluginConfig::new("/p.wasm");
    config.hosts = vec![HostRoute::WithApiUrl(HostWithApiUrl {
        host: "git.example.org".into(),
        api_url: api_url.into(),
    })];
    RoutingTable::from_plugins_allowing_plain_http(&BTreeMap::from([(plugin.to_owned(), config)]))
        .unwrap()
}

fn minter_with(routes: RoutingTable, key: &str) -> GitHubAppMinter {
    let secrets = FakeSecretStore::new();
    secrets.insert(&key_ref(), key);
    GitHubAppMinter::new(Arc::new(secrets), routes, Arc::new(SystemClock)).unwrap()
}

fn minter(server: &MockServer) -> GitHubAppMinter {
    minter_with(routes("github", &server.uri()), &pkcs1_pem())
}

fn expires_in_an_hour() -> String {
    (Timestamp::now() + SignedDuration::from_mins(60)).to_string()
}

async fn mock_app(server: &MockServer, prefix: &str, slug: &str) {
    Mock::given(method("GET"))
        .and(path(format!("{prefix}/app")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({ "slug": slug })))
        .mount(server)
        .await;
}

async fn mock_token(server: &MockServer, prefix: &str) {
    Mock::given(method("POST"))
        .and(path(format!(
            "{prefix}/app/installations/678/access_tokens"
        )))
        .respond_with(ResponseTemplate::new(201).set_body_json(
            serde_json::json!({ "token": "ghs_installation", "expires_at": expires_in_an_hour() }),
        ))
        .mount(server)
        .await;
}

async fn mock_token_answer(server: &MockServer, answer: ResponseTemplate) {
    mock_app(server, "", "dark-factory-acme").await;
    Mock::given(method("POST"))
        .and(path("/app/installations/678/access_tokens"))
        .respond_with(answer)
        .mount(server)
        .await;
}

async fn request_count(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

async fn mint_error(server: &MockServer) -> CredentialTokenError {
    let Err(error) = minter(server).mint(&credential(&server.uri())).await else {
        panic!("the mint succeeded");
    };
    error
}

fn retry_of(error: &CredentialTokenError) -> Option<MintRetry> {
    match error {
        CredentialTokenError::Mint { retry, .. } => *retry,
        other => panic!("not a mint error: {other:?}"),
    }
}

#[tokio::test]
async fn mint_sends_the_app_jwt_to_the_installation_path_and_reads_the_bot_login() {
    let server = MockServer::start().await;
    mock_app(&server, "", "dark-factory-acme").await;
    mock_token(&server, "").await;

    let minted = minter(&server)
        .mint(&credential(&server.uri()))
        .await
        .unwrap();

    assert_eq!(minted.token.expose_secret(), "ghs_installation");
    assert_eq!(minted.bot_login, "dark-factory-acme[bot]");
    let requests = server.received_requests().await.unwrap();
    let post = requests
        .iter()
        .find(|r| r.method.as_str() == "POST")
        .unwrap();
    let auth = post.headers.get("authorization").unwrap().to_str().unwrap();
    let jwt = auth.strip_prefix("Bearer ").unwrap();
    let claims = URL_SAFE_NO_PAD
        .decode(jwt.split('.').nth(1).unwrap())
        .unwrap();
    let claims: serde_json::Value = serde_json::from_slice(&claims).unwrap();
    assert_eq!(claims["iss"], "12345");
    assert_eq!(
        requests.iter().filter(|r| r.url.path() == "/app").count(),
        1
    );
}

#[tokio::test]
async fn enterprise_server_api_url_keeps_its_path_prefix() {
    let server = MockServer::start().await;
    mock_app(&server, "/api/v3", "dark-factory-acme").await;
    mock_token(&server, "/api/v3").await;
    let api_url = format!("{}/api/v3", server.uri());

    let minted = minter_with(routes("github", &api_url), &pkcs1_pem())
        .mint(&credential(&api_url))
        .await
        .unwrap();

    assert_eq!(minted.token.expose_secret(), "ghs_installation");
}

#[tokio::test]
async fn api_url_that_is_not_a_route_gets_no_request() {
    let server = MockServer::start().await;
    mock_app(&server, "", "dark-factory-acme").await;
    mock_token(&server, "").await;
    // Production tables refuse `http://` routes, so an `http://` credential matches none.
    let tables = [
        RoutingTable::default(),
        routes("forgejo", &server.uri()),
        routes("github", "https://api.github.com"),
    ];

    for table in tables {
        let error = minter_with(table, &pkcs1_pem())
            .mint(&credential(&server.uri()))
            .await
            .err()
            .unwrap();
        assert!(
            matches!(&error, CredentialTokenError::Invalid { credential, .. } if credential == "gh-app"),
            "{error:?}"
        );
    }
    assert_eq!(request_count(&server).await, 0);
}

#[tokio::test]
async fn missing_or_malformed_slug_is_a_mint_error() {
    for body in [
        serde_json::json!({}),
        serde_json::json!({ "slug": "Not A Slug" }),
        serde_json::json!({ "slug": "" }),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/app"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        let error = mint_error(&server).await;
        assert!(error.to_string().contains("unexpected App slug"), "{error}");
        assert_eq!(retry_of(&error), None);
    }
}

#[tokio::test]
async fn uninstalled_app_names_the_credential_and_the_installation_without_retry() {
    let server = MockServer::start().await;
    mock_token_answer(
        &server,
        ResponseTemplate::new(404).set_body_string(BODY_MARKER),
    )
    .await;

    let error = mint_error(&server).await;

    let text = error.to_string();
    assert!(
        text.contains("`gh-app`") && text.contains("HTTP 404") && text.contains("678"),
        "{text}"
    );
    assert!(!text.contains(BODY_MARKER));
    assert_eq!(retry_of(&error), None);
}

#[tokio::test]
async fn forbidden_with_retry_after_is_a_rate_limit_of_that_many_seconds() {
    let server = MockServer::start().await;
    mock_token_answer(
        &server,
        ResponseTemplate::new(403).insert_header("retry-after", "20"),
    )
    .await;
    assert_eq!(
        retry_of(&mint_error(&server).await),
        Some(MintRetry::RateLimited {
            retry_after_seconds: Some(20)
        })
    );
}

#[tokio::test]
async fn forbidden_without_rate_limit_signs_is_a_missing_permission_without_retry() {
    let server = MockServer::start().await;
    mock_token_answer(
        &server,
        ResponseTemplate::new(403)
            .insert_header("x-ratelimit-remaining", "4999")
            .set_body_string(BODY_MARKER),
    )
    .await;

    let error = mint_error(&server).await;

    assert!(
        error
            .to_string()
            .contains("may not create tokens for this installation")
    );
    assert!(!error.to_string().contains(BODY_MARKER));
    assert_eq!(retry_of(&error), None);
}

#[tokio::test]
async fn forbidden_with_exhausted_limit_waits_until_the_reset() {
    let server = MockServer::start().await;
    let reset = (Timestamp::now() + SignedDuration::from_secs(30)).as_second();
    mock_token_answer(
        &server,
        ResponseTemplate::new(403)
            .insert_header("x-ratelimit-remaining", "0")
            .insert_header("x-ratelimit-reset", reset.to_string().as_str()),
    )
    .await;

    let retry = retry_of(&mint_error(&server).await);

    assert!(
        matches!(retry, Some(MintRetry::RateLimited { retry_after_seconds: Some(s) }) if (27..=30).contains(&s)),
        "{retry:?}"
    );
}

#[tokio::test]
async fn forbidden_naming_a_secondary_rate_limit_waits_60_seconds() {
    let server = MockServer::start().await;
    mock_token_answer(
        &server,
        ResponseTemplate::new(403).set_body_json(
            serde_json::json!({ "message": "You have exceeded a secondary rate limit." }),
        ),
    )
    .await;
    assert_eq!(
        retry_of(&mint_error(&server).await),
        Some(MintRetry::RateLimited {
            retry_after_seconds: Some(60)
        })
    );
}

#[tokio::test]
async fn other_statuses_map_to_errors_that_never_contain_the_body() {
    let cases = [
        (401, "App ID or the private key was rejected", None),
        (422, "GitHub rejected the request", None),
        (418, "unexpected HTTP status", None),
        (
            429,
            "limits the requests",
            Some(MintRetry::RateLimited {
                retry_after_seconds: Some(60),
            }),
        ),
        (
            503,
            "GitHub is unavailable",
            Some(MintRetry::Unavailable {
                retry_after_seconds: None,
            }),
        ),
    ];
    for (status, reason, retry) in cases {
        let server = MockServer::start().await;
        mock_token_answer(
            &server,
            ResponseTemplate::new(status).set_body_string(BODY_MARKER),
        )
        .await;

        let error = mint_error(&server).await;

        let text = error.to_string();
        assert!(
            text.contains("`gh-app`") && text.contains(&format!("HTTP {status}")),
            "{text}"
        );
        assert!(
            text.contains(reason) && !text.contains(BODY_MARKER),
            "{text}"
        );
        assert_eq!(retry_of(&error), retry, "{status}");
    }
}

#[tokio::test]
async fn a_mint_that_gets_no_answer_times_out_as_unavailable() {
    // A server that accepts and never answers: only the client's timeout can end the request.
    // The timeout is a short real one because reqwest's timer does not follow a paused clock.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_url = format!("http://{}", listener.local_addr().unwrap());
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _peer)) = listener.accept().await {
            held.push(socket);
        }
    });
    let secrets = FakeSecretStore::new();
    secrets.insert(&key_ref(), pkcs1_pem());
    let minter = GitHubAppMinter::with_timeout(
        Arc::new(secrets),
        routes("github", &api_url),
        Arc::new(SystemClock),
        Duration::from_millis(100),
    )
    .unwrap();

    let error = minter.mint(&credential(&api_url)).await.err().unwrap();

    assert_eq!(
        retry_of(&error),
        Some(MintRetry::Unavailable {
            retry_after_seconds: None
        })
    );
    silent.abort();
}

#[tokio::test]
async fn unreachable_forge_is_unavailable() {
    // A port nobody listens on: bound once, then released.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let api_url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let table = routes("github", &api_url);

    let error = minter_with(table, &pkcs1_pem())
        .mint(&credential(&api_url))
        .await
        .err()
        .unwrap();

    assert_eq!(
        retry_of(&error),
        Some(MintRetry::Unavailable {
            retry_after_seconds: None
        })
    );
}

#[tokio::test]
async fn key_that_is_not_rsa_names_credential_and_secret_reference_and_sends_nothing() {
    let server = MockServer::start().await;
    mock_app(&server, "", "dark-factory-acme").await;

    let error = minter_with(routes("github", &server.uri()), "marker-key-text")
        .mint(&credential(&server.uri()))
        .await
        .err()
        .unwrap();

    let text = error.to_string();
    assert!(
        text.contains("`gh-app`") && text.contains("k8s://gh-app/private-key"),
        "{text}"
    );
    assert!(!text.contains("marker-key-text"));
    assert_eq!(request_count(&server).await, 0);
}
