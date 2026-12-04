use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;

use super::*;

/// What the test server answers.
#[derive(Clone)]
struct Canned {
    status: u16,
    body: String,
    delay: Duration,
    location: Option<&'static str>,
}

fn json(status: u16, body: &str) -> Canned {
    Canned {
        status,
        body: body.to_owned(),
        delay: Duration::ZERO,
        location: None,
    }
}

#[derive(Default)]
struct Shared {
    answers: VecDeque<Canned>,
    requests: Vec<(HeaderMap, String)>,
    other_hits: usize,
}

type State_ = Arc<Mutex<Shared>>;

async fn token(State(shared): State<State_>, headers: HeaderMap, body: String) -> Response {
    let canned = {
        let mut shared = shared.lock().unwrap();
        shared.requests.push((headers, body));
        shared
            .answers
            .pop_front()
            .unwrap_or_else(|| json(500, "{}"))
    };
    tokio::time::sleep(canned.delay).await;
    let mut response = (
        StatusCode::from_u16(canned.status).unwrap(),
        [(header::CONTENT_TYPE, "application/json")],
        canned.body,
    )
        .into_response();
    if let Some(location) = canned.location {
        response
            .headers_mut()
            .insert(header::LOCATION, location.parse().unwrap());
    }
    response
}

async fn elsewhere(State(shared): State<State_>) -> &'static str {
    shared.lock().unwrap().other_hits += 1;
    "{}"
}

struct Server {
    url: String,
    shared: State_,
}

impl Server {
    async fn start(answers: Vec<Canned>) -> Self {
        let shared: State_ = Arc::new(Mutex::new(Shared {
            answers: answers.into(),
            ..Shared::default()
        }));
        let app = Router::new()
            .route("/token", post(token))
            .route("/elsewhere", post(elsewhere))
            .with_state(Arc::clone(&shared));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { url, shared }
    }

    fn token_url(&self) -> String {
        format!("{}/token", self.url)
    }

    fn request(&self) -> (HeaderMap, String) {
        let shared = self.shared.lock().unwrap();
        assert_eq!(shared.requests.len(), 1);
        shared.requests[0].clone()
    }
}

const OK: &str = r#"{"access_token":"new-access","token_type":"Bearer","expires_in":3600}"#;

fn secret(text: &str) -> SecretString {
    SecretString::from(text)
}

async fn send(
    server: &Server,
    auth: ClientAuth<'_>,
    client_id: &str,
    resource: Option<&str>,
) -> Result<TokenResponse, TokenEndpointError> {
    let url = server.token_url();
    let refresh = secret("old-refresh");
    HttpTokenEndpoint::new()
        .unwrap()
        .refresh(&RefreshRequest {
            endpoint: &url,
            client_id,
            auth,
            refresh_token: &refresh,
            resource,
        })
        .await
}

fn fields(body: &str) -> Vec<(String, String)> {
    url::form_urlencoded::parse(body.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn has(fields: &[(String, String)], key: &str) -> bool {
    fields.iter().any(|(k, _)| k == key)
}

#[tokio::test]
async fn client_secret_basic_sends_the_form_encoded_credentials_in_the_header_only() {
    let server = Server::start(vec![json(200, OK)]).await;
    let secret_value = secret("s;e;cret");

    let response = send(
        &server,
        ClientAuth::Basic(&secret_value),
        "docs client",
        None,
    )
    .await
    .unwrap();

    assert_eq!(response.access_token.expose_secret(), "new-access");
    let (headers, body) = server.request();
    assert_eq!(
        headers[header::AUTHORIZATION],
        "Basic ZG9jcytjbGllbnQ6cyUzQmUlM0JjcmV0"
    );
    let form = fields(&body);
    assert!(form.contains(&("grant_type".into(), "refresh_token".into())));
    assert!(form.contains(&("refresh_token".into(), "old-refresh".into())));
    assert!(
        !has(&form, "client_id") && !has(&form, "client_secret"),
        "{body}"
    );
}

#[tokio::test]
async fn client_secret_post_sends_both_in_the_body_and_no_authorization_header() {
    let server = Server::start(vec![json(200, OK)]).await;
    let secret_value = secret("plainsecret");

    send(
        &server,
        ClientAuth::Post(&secret_value),
        "docs-client",
        None,
    )
    .await
    .unwrap();

    let (headers, body) = server.request();
    assert!(!headers.contains_key(header::AUTHORIZATION));
    let form = fields(&body);
    assert!(form.contains(&("client_id".into(), "docs-client".into())));
    assert!(form.contains(&("client_secret".into(), "plainsecret".into())));
}

#[tokio::test]
async fn a_code_exchange_sends_the_authorization_code_grant_with_the_client_secret_in_the_body() {
    let server = Server::start(vec![json(200, OK)]).await;
    let url = server.token_url();
    let client_secret = secret("plainsecret");
    let verifier = secret("the-verifier");

    HttpTokenEndpoint::new()
        .unwrap()
        .exchange(&ExchangeRequest {
            endpoint: &url,
            client_id: "docs-client",
            auth: ClientAuth::Post(&client_secret),
            code: "the-code",
            redirect_uri: "https://df.example.org/oauth/callback",
            code_verifier: &verifier,
            resource: None,
        })
        .await
        .unwrap();

    let (_headers, body) = server.request();
    let form = fields(&body);
    for expected in [
        ("grant_type", "authorization_code"),
        ("code", "the-code"),
        ("redirect_uri", "https://df.example.org/oauth/callback"),
        ("code_verifier", "the-verifier"),
        ("client_id", "docs-client"),
        ("client_secret", "plainsecret"),
    ] {
        assert!(
            form.contains(&(expected.0.into(), expected.1.into())),
            "{expected:?} in {body}"
        );
    }
}

#[tokio::test]
async fn a_public_client_sends_its_id_in_the_body_and_no_authorization_header() {
    let server = Server::start(vec![json(200, OK)]).await;

    send(&server, ClientAuth::None, "docs-client", None)
        .await
        .unwrap();

    let (headers, body) = server.request();
    assert!(!headers.contains_key(header::AUTHORIZATION));
    let form = fields(&body);
    assert!(form.contains(&("client_id".into(), "docs-client".into())));
    assert!(!has(&form, "client_secret"));
}

#[tokio::test]
async fn the_resource_is_sent_when_there_is_one_and_not_otherwise() {
    let server = Server::start(vec![json(200, OK)]).await;
    send(
        &server,
        ClientAuth::None,
        "c",
        Some("https://mcp.example.com/mcp"),
    )
    .await
    .unwrap();
    assert!(
        fields(&server.request().1)
            .contains(&("resource".into(), "https://mcp.example.com/mcp".into()))
    );

    let server = Server::start(vec![json(200, OK)]).await;
    send(&server, ClientAuth::None, "c", None).await.unwrap();
    assert!(!has(&fields(&server.request().1), "resource"));
}

#[tokio::test]
async fn a_token_type_other_than_bearer_is_rejected() {
    let body = r#"{"access_token":"t","token_type":"mac","expires_in":3600}"#;
    let server = Server::start(vec![json(200, body)]).await;

    let error = send(&server, ClientAuth::None, "c", None)
        .await
        .unwrap_err();

    assert!(matches!(error, TokenEndpointError::Response(_)), "{error}");
}

#[tokio::test]
async fn expires_in_below_60_counts_as_60_and_none_means_no_known_lifetime() {
    let zero = r#"{"access_token":"t","token_type":"bearer","expires_in":0}"#;
    let server = Server::start(vec![json(200, zero)]).await;
    let response = send(&server, ClientAuth::None, "c", None).await.unwrap();
    assert_eq!(response.expires_in, Some(60));

    let none = r#"{"access_token":"t","token_type":"bearer"}"#;
    let server = Server::start(vec![json(200, none)]).await;
    let response = send(&server, ClientAuth::None, "c", None).await.unwrap();
    assert_eq!(response.expires_in, None);
}

#[tokio::test]
async fn refresh_token_and_scopes_are_read_when_present() {
    let body =
        r#"{"access_token":"t","token_type":"bearer","refresh_token":"r2","scope":"read  write"}"#;
    let server = Server::start(vec![json(200, body)]).await;

    let response = send(&server, ClientAuth::None, "c", None).await.unwrap();

    assert_eq!(response.refresh_token.unwrap().expose_secret(), "r2");
    assert_eq!(response.scopes.unwrap(), ["read", "write"]);
}

#[tokio::test]
async fn invalid_grant_is_recognized_and_only_plain_error_codes_are_kept() {
    let server = Server::start(vec![
        json(
            400,
            r#"{"error":"invalid_grant","error_description":"old-refresh is revoked"}"#,
        ),
        json(400, r#"{"error":"<script>old-refresh</script>"}"#),
    ])
    .await;

    let first = send(&server, ClientAuth::None, "c", None)
        .await
        .unwrap_err();
    let second = send(&server, ClientAuth::None, "c", None)
        .await
        .unwrap_err();

    assert!(first.is_invalid_grant());
    assert_eq!(
        first.to_string(),
        "the token endpoint answered HTTP 400 (invalid_grant)"
    );
    assert_eq!(
        second,
        TokenEndpointError::Status {
            status: 400,
            error: None
        }
    );
    assert!(!second.is_invalid_grant());
}

#[tokio::test]
async fn status_decides_whether_a_retry_may_help() {
    let status = |status| TokenEndpointError::Status {
        status,
        error: None,
    };
    assert!(matches!(
        status(503).retry(),
        Some(MintRetry::Unavailable { .. })
    ));
    assert!(matches!(
        status(429).retry(),
        Some(MintRetry::RateLimited { .. })
    ));
    assert_eq!(status(400).retry(), None);
    assert_eq!(status(401).retry(), None);
    assert!(matches!(
        TokenEndpointError::Timeout.retry(),
        Some(MintRetry::Unavailable { .. })
    ));
    assert!(matches!(
        TokenEndpointError::Connect.retry(),
        Some(MintRetry::Unavailable { .. })
    ));
    assert_eq!(TokenEndpointError::Response("x").retry(), None);
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let server = Server::start(vec![Canned {
        location: Some("/elsewhere"),
        ..json(302, "{}")
    }])
    .await;

    let error = send(&server, ClientAuth::None, "c", None)
        .await
        .unwrap_err();

    assert_eq!(
        error,
        TokenEndpointError::Status {
            status: 302,
            error: None
        }
    );
    assert_eq!(server.shared.lock().unwrap().other_hits, 0);
}

#[tokio::test]
async fn a_body_over_64_kib_fails() {
    let padding = "a".repeat(70 * 1024);
    let body = format!(r#"{{"access_token":"t","token_type":"bearer","note":"{padding}"}}"#);
    let server = Server::start(vec![json(200, &body)]).await;

    let error = send(&server, ClientAuth::None, "c", None)
        .await
        .unwrap_err();

    assert!(matches!(error, TokenEndpointError::Response(_)), "{error}");
}

#[tokio::test]
async fn a_slow_endpoint_times_out() {
    let server = Server::start(vec![Canned {
        delay: Duration::from_millis(500),
        ..json(200, OK)
    }])
    .await;
    let url = server.token_url();
    let refresh = secret("r");

    let error = HttpTokenEndpoint::with_timeout(Duration::from_millis(100))
        .unwrap()
        .refresh(&RefreshRequest {
            endpoint: &url,
            client_id: "c",
            auth: ClientAuth::None,
            refresh_token: &refresh,
            resource: None,
        })
        .await
        .unwrap_err();

    assert_eq!(error, TokenEndpointError::Timeout);
}

#[tokio::test]
async fn an_unreachable_endpoint_is_a_connection_error() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/token", listener.local_addr().unwrap());
    drop(listener);
    let refresh = secret("r");

    let error = HttpTokenEndpoint::new()
        .unwrap()
        .refresh(&RefreshRequest {
            endpoint: &url,
            client_id: "c",
            auth: ClientAuth::None,
            refresh_token: &refresh,
            resource: None,
        })
        .await
        .unwrap_err();

    assert_eq!(error, TokenEndpointError::Connect);
}
