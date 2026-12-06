use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use df_core::public_address::BlockedRanges;
use serde_json::json;

use super::*;

type Log = Arc<Mutex<Vec<String>>>;

/// A server on loopback whose every path is answered by `answer(method, path)`; the paths of the
/// requests are logged.
async fn serve(
    answer: impl Fn(&str, &str) -> Response + Clone + Send + Sync + 'static,
) -> (String, Log) {
    let log: Log = Arc::default();
    let state = log.clone();
    let app = Router::new()
        .fallback(move |State(log): State<Log>, request: Request| {
            let answer = answer.clone();
            async move {
                let (method, path) = (
                    request.method().to_string(),
                    request.uri().path().to_owned(),
                );
                log.lock().unwrap().push(format!("{method} {path}"));
                answer(&method, &path)
            }
        })
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, log)
}

fn json_body(body: &serde_json::Value) -> Response {
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

fn status(code: u16) -> Response {
    StatusCode::from_u16(code).unwrap().into_response()
}

fn challenge(value: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(WWW_AUTHENTICATE, value.to_owned())],
    )
        .into_response()
}

fn open_clients() -> OutboundClients {
    OutboundClients::new(BlockedRanges::none()).unwrap()
}

fn dest(clients: &OutboundClients) -> Destination<'_> {
    Destination {
        clients,
        private_network: true,
        allow_plain_http: true,
    }
}

// ---------------------------------------------------------------------------------------------
// Protected resource

#[tokio::test]
async fn the_challenge_names_the_metadata_and_its_scope_is_kept() {
    // The challenge and the metadata name the server's own address, known only after it started.
    let holder: Arc<Mutex<String>> = Arc::default();
    let seen = holder.clone();
    let (base, log) = serve(move |method, path| {
        let base = seen.lock().unwrap().clone();
        match (method, path) {
            ("POST", "/mcp") => challenge(&format!(
                r#"Bearer realm="OAuth", resource_metadata="{base}/meta/doc", scope="read""#
            )),
            ("GET", "/meta/doc") => json_body(&json!({
                "resource": format!("{base}/mcp"),
                "authorization_servers": ["https://auth.example.com"],
                "scopes_supported": ["read", "write"],
            })),
            _ => status(404),
        }
    })
    .await;
    *holder.lock().unwrap() = base.clone();
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();

    let info = resource(&dest(&clients), &url).await.unwrap();

    assert_eq!(info.resource, format!("{base}/mcp"));
    assert_eq!(info.authorization_servers, ["https://auth.example.com"]);
    assert_eq!(info.challenge_scope.as_deref(), Some("read"));
    assert_eq!(select_scopes(&[], &info), ["read"]);
    assert_eq!(
        log.lock().unwrap().as_slice(),
        ["POST /mcp", "GET /meta/doc"]
    );
}

#[tokio::test]
async fn without_a_resource_metadata_parameter_the_well_known_uris_are_tried_path_first() {
    let holder: Arc<Mutex<String>> = Arc::default();
    let seen = holder.clone();
    let (base, log) = serve(move |method, path| {
        let base = seen.lock().unwrap().clone();
        match (method, path) {
            ("POST", _) => challenge("Bearer realm=\"OAuth\""),
            ("GET", "/.well-known/oauth-protected-resource") => json_body(&json!({
                "resource": format!("{base}/public/mcp"),
                "authorization_servers": ["https://auth.example.com"],
                "scopes_supported": ["a", "b"],
            })),
            _ => status(404),
        }
    })
    .await;
    *holder.lock().unwrap() = base.clone();
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/public/mcp")).unwrap();

    let info = resource(&dest(&clients), &url).await.unwrap();

    assert_eq!(
        log.lock().unwrap().as_slice(),
        [
            "POST /public/mcp",
            "GET /.well-known/oauth-protected-resource/public/mcp",
            "GET /.well-known/oauth-protected-resource",
        ]
    );
    assert_eq!(select_scopes(&[], &info), ["a", "b"]);
    assert_eq!(select_scopes(&["x".to_owned()], &info), ["x"]);
}

#[tokio::test]
async fn another_answer_than_401_is_handled_like_a_challenge_without_metadata() {
    let (base, log) = serve(|method, _| match method {
        "POST" => status(403),
        _ => status(404),
    })
    .await;
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();

    let error = resource(&dest(&clients), &url).await.unwrap_err();

    assert!(matches!(error, DiscoveryError::NotFound(_)), "{error}");
    assert_eq!(
        log.lock().unwrap().len(),
        3,
        "probe and both well-known URIs"
    );
}

#[tokio::test]
async fn a_resource_naming_another_server_is_refused() {
    let holder: Arc<Mutex<String>> = Arc::default();
    let seen = holder.clone();
    let (base, _log) = serve(move |method, path| {
        let base = seen.lock().unwrap().clone();
        match (method, path) {
            ("POST", _) => challenge(&format!(r#"Bearer resource_metadata="{base}/m""#)),
            _ => json_body(&json!({
                "resource": "https://other.example.com/mcp",
                "authorization_servers": ["https://auth.example.com"],
            })),
        }
    })
    .await;
    *holder.lock().unwrap() = base.clone();
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();

    let error = resource(&dest(&clients), &url).await.unwrap_err();

    assert_eq!(
        error.to_string(),
        "The server's metadata names another resource (https://other.example.com/mcp)."
    );
    assert_eq!(error.field(), Some(DiscoveryField::Url));
}

#[tokio::test]
async fn a_server_that_answers_without_authorization_needs_no_oauth() {
    let (base, _log) = serve(|_, _| status(200)).await;
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();

    let error = resource(&dest(&clients), &url).await.unwrap_err();

    assert_eq!(error, DiscoveryError::NoOAuthNeeded);
}

#[tokio::test]
async fn the_metadata_resource_is_returned_as_written_while_matching_by_canonical_url() {
    let holder: Arc<Mutex<String>> = Arc::default();
    let seen = holder.clone();
    let (base, _log) = serve(move |method, path| {
        let base = seen.lock().unwrap().clone();
        match (method, path) {
            ("POST", _) => challenge(&format!(r#"Bearer resource_metadata="{base}/m""#)),
            _ => json_body(&json!({
                "resource": format!("{base}/mcp/"),
                "authorization_servers": ["https://auth.example.com"],
            })),
        }
    })
    .await;
    *holder.lock().unwrap() = base.clone();
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();

    let info = resource(&dest(&clients), &url).await.unwrap();

    assert_eq!(info.resource, format!("{base}/mcp/"));
}

#[tokio::test]
async fn a_redirect_from_the_metadata_url_is_not_followed() {
    let (base, log) = serve(|method, path| match (method, path) {
        ("POST", _) => challenge("Bearer realm=\"OAuth\""),
        _ => (
            StatusCode::FOUND,
            [(header::LOCATION, "http://127.0.0.1:1/elsewhere")],
        )
            .into_response(),
    })
    .await;
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();

    let error = resource(&dest(&clients), &url).await.unwrap_err();

    assert!(
        error
            .to_string()
            .ends_with("answered with a redirect; Dark Factory does not follow redirects."),
        "{error}"
    );
    assert_eq!(log.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn an_answer_over_64_kib_stops_the_read() {
    let (base, _log) = serve(|method, _| match method {
        "POST" => challenge("Bearer realm=\"OAuth\""),
        _ => (StatusCode::OK, "x".repeat(100 * 1024)).into_response(),
    })
    .await;
    let clients = open_clients();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();

    let error = resource(&dest(&clients), &url).await.unwrap_err();

    assert!(
        error.to_string().ends_with("is larger than 64 KiB."),
        "{error}"
    );
}

#[tokio::test]
async fn a_server_that_does_not_answer_in_time_is_a_timeout() {
    let (base, _log) = serve(|_, _| status(200)).await;
    let clients = OutboundClients::with_lookup(
        BlockedRanges::none(),
        Arc::new(crate::outbound::SystemLookup),
        std::time::Duration::from_millis(1),
    )
    .unwrap();
    // A listener that never answers.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/mcp", silent.local_addr().unwrap())).unwrap();
    drop(base);

    let error = resource(&dest(&clients), &url).await.unwrap_err();

    assert!(
        error
            .to_string()
            .ends_with("did not answer within 10 seconds."),
        "{error}"
    );
}

#[tokio::test]
async fn a_private_server_is_refused_when_the_network_is_not_private() {
    let (base, log) = serve(|_, _| status(200)).await;
    let clients = OutboundClients::new(BlockedRanges::default()).unwrap();
    let url = Url::parse(&format!("{base}/mcp")).unwrap();
    let dest = Destination {
        clients: &clients,
        private_network: false,
        allow_plain_http: true,
    };

    let error = resource(&dest, &url).await.unwrap_err();

    assert!(matches!(error, DiscoveryError::Blocked(_)), "{error}");
    assert!(
        log.lock().unwrap().is_empty(),
        "no request reached the server"
    );
}

// ---------------------------------------------------------------------------------------------
// Authorization server

fn server_document(issuer: &str) -> serde_json::Value {
    json!({
        "issuer": issuer,
        "authorization_endpoint": "https://auth.example.com/authorize",
        "token_endpoint": "https://auth.example.com/token",
        "registration_endpoint": "https://auth.example.com/register",
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
    })
}

/// An authorization server at `{base}{issuer_path}` whose metadata is served at `served_path`.
async fn auth_server(
    issuer_path: &'static str,
    served_path: &'static str,
    edit: impl Fn(&mut serde_json::Value) + Clone + Send + Sync + 'static,
) -> (String, Log) {
    let holder: Arc<Mutex<String>> = Arc::default();
    let seen = holder.clone();
    let (base, log) = serve(move |method, path| {
        if method == "GET" && path == served_path {
            let base = seen.lock().unwrap().clone();
            let mut document = server_document(&format!("{base}{issuer_path}"));
            edit(&mut document);
            json_body(&document)
        } else {
            status(404)
        }
    })
    .await;
    *holder.lock().unwrap() = base.clone();
    (base, log)
}

#[tokio::test]
async fn an_issuer_with_a_path_is_looked_up_in_the_order_of_the_specification() {
    let (base, log) = auth_server(
        "/tenant1",
        "/tenant1/.well-known/openid-configuration",
        |_| {},
    )
    .await;
    let clients = open_clients();

    let found = authorization_server(&dest(&clients), &format!("{base}/tenant1"), Flow::SignIn)
        .await
        .unwrap();

    assert_eq!(found.issuer, format!("{base}/tenant1"));
    assert_eq!(
        log.lock().unwrap().as_slice(),
        [
            "GET /.well-known/oauth-authorization-server/tenant1",
            "GET /.well-known/openid-configuration/tenant1",
            "GET /tenant1/.well-known/openid-configuration",
        ]
    );
}

#[tokio::test]
async fn an_issuer_with_a_trailing_slash_is_kept_as_written() {
    let (base, _log) = auth_server("/", "/.well-known/oauth-authorization-server", |_| {}).await;
    let clients = open_clients();

    let found = authorization_server(&dest(&clients), &format!("{base}/"), Flow::SignIn)
        .await
        .unwrap();

    assert_eq!(found.issuer, format!("{base}/"));
}

#[tokio::test]
async fn metadata_naming_another_issuer_is_refused() {
    let (base, _log) = auth_server("", "/.well-known/oauth-authorization-server", |document| {
        document["issuer"] = "https://evil.example".into();
    })
    .await;
    let clients = open_clients();

    let error = authorization_server(&dest(&clients), &base, Flow::SignIn)
        .await
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        format!(
            "The authorization server's metadata names another issuer: expected {base}, got https://evil.example."
        )
    );
}

#[tokio::test]
async fn metadata_without_s256_is_refused_also_from_the_openid_document() {
    for served in [
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
    ] {
        let (base, _log) = auth_server("", served, |document| {
            document
                .as_object_mut()
                .unwrap()
                .remove("code_challenge_methods_supported");
        })
        .await;
        let clients = open_clients();

        let error = authorization_server(&dest(&clients), &base, Flow::SignIn)
            .await
            .unwrap_err();

        assert_eq!(error, DiscoveryError::NoPkce, "{served}");
    }
}

#[tokio::test]
async fn metadata_without_the_rfc_9207_flag_is_refused() {
    let (base, _log) = auth_server("", "/.well-known/oauth-authorization-server", |document| {
        document["authorization_response_iss_parameter_supported"] = false.into();
    })
    .await;
    let clients = open_clients();

    let error = authorization_server(&dest(&clients), &base, Flow::SignIn)
        .await
        .unwrap_err();

    assert_eq!(error, DiscoveryError::NoIssuerParameter);
}

/// "Field of an MCP server OAuth discovery error": an unreachable authorization server shows at
/// "Authorization server" when the person entered it, at "MCP server URL" otherwise; the answer of
/// the MCP server itself always shows at the URL.
#[tokio::test]
async fn a_failed_request_to_the_authorization_server_shows_at_the_field_that_names_it() {
    let (dead_url, _log) = serve(|_, _| status(404)).await;
    let dead = dead_url.clone();
    let holder: Arc<Mutex<String>> = Arc::default();
    let seen = holder.clone();
    let (mcp, _log) = serve(move |method, path| {
        let (base, dead) = (seen.lock().unwrap().clone(), dead.clone());
        match (method, path) {
            ("POST", "/mcp") => status(401),
            ("GET", p) if p.starts_with("/.well-known/oauth-protected-resource") => json_body(
                &json!({ "resource": format!("{base}/mcp"), "authorization_servers": [dead] }),
            ),
            _ => status(404),
        }
    })
    .await;
    *holder.lock().unwrap() = mcp.clone();
    let discovery = Discovery::new(open_clients(), true);
    let listed = holder.lock().unwrap().clone();
    let request = |authorization_server: Option<String>| DiscoverRequest {
        url: Url::parse(&format!("{listed}/mcp")).unwrap(),
        private_network: true,
        authorization_server,
        scopes: vec![],
        client_credentials_auth: None,
    };
    let first = discovery.discover(&request(None)).await.unwrap_err();
    let named = discovery
        .discover(&request(Some(dead_url)))
        .await
        .unwrap_err();

    assert!(
        first.message.starts_with("No metadata found at"),
        "{first:?}"
    );
    assert_eq!(first.field, DiscoveryField::Url);
    assert!(
        named.message.starts_with("No metadata found at"),
        "{named:?}"
    );
    assert_eq!(named.field, DiscoveryField::AuthorizationServer);
}

/// "Field of an MCP server OAuth discovery error": a failed request during registration and an
/// error answer of the registration endpoint show at "MCP server URL"; only a missing
/// registration endpoint shows at "Client".
#[tokio::test]
async fn a_failed_registration_shows_at_the_url_and_a_missing_registration_endpoint_at_the_client()
{
    let (base, _log) = serve(|_, path| match path {
        "/moved" => (StatusCode::FOUND, [(header::LOCATION, "/elsewhere")]).into_response(),
        _ => status(500),
    })
    .await;
    let discovery = Discovery::new(open_clients(), true);
    let register = |path: &str| RegisterRequest {
        endpoint: format!("{base}{path}"),
        redirect_uri: "https://df.example.org/oauth/callback".into(),
        scopes: vec![],
        private_network: true,
    };

    let redirected = discovery.register(&register("/moved")).await.unwrap_err();
    let refused = discovery
        .register(&register("/register"))
        .await
        .unwrap_err();

    assert_eq!(redirected.field, DiscoveryField::Url);
    assert!(
        redirected
            .message
            .contains("answered with a redirect; Dark Factory does not follow redirects."),
        "{redirected:?}"
    );
    assert_eq!(refused.field, DiscoveryField::Url);
    assert!(refused.message.contains("failed (HTTP 500)"), "{refused:?}");
    assert_eq!(
        DiscoveryError::NoRegistrationEndpoint
            .at(DiscoveryField::Url)
            .field,
        DiscoveryField::Client
    );
}

/// NAT64 and configured ranges as IP literals pass `is_public` but not the ranges of the resolver:
/// refused before connecting while "Private network" is off, reached when it is on.
#[tokio::test]
async fn literals_in_nat64_and_configured_ranges_are_refused_unless_the_network_is_private() {
    let clients = OutboundClients::new(BlockedRanges::new(["93.184.215.0/24"]).unwrap()).unwrap();
    for host in ["[64:ff9b::a00:5]", "[64:ff9b:1::a00:5]", "93.184.215.14"] {
        let url = Url::parse(&format!("http://{host}:9/mcp")).unwrap();
        let blocking = Destination {
            clients: &clients,
            private_network: false,
            allow_plain_http: true,
        };
        let error = resource(&blocking, &url).await.unwrap_err();
        assert!(
            matches!(error, DiscoveryError::Blocked(_)),
            "{host}: {error}"
        );

        let document = || -> ServerDocument {
            let mut document = server_document("https://auth.example.com");
            document["token_endpoint"] = format!("http://{host}/token").into();
            serde_json::from_value(document).unwrap()
        };
        let error = check_server(
            &blocking,
            "https://auth.example.com",
            Flow::SignIn,
            document(),
        )
        .unwrap_err();
        assert!(
            matches!(error, DiscoveryError::Blocked(_)),
            "{host}: {error}"
        );

        let allowing = Destination {
            private_network: true,
            ..blocking
        };
        assert!(
            check_server(
                &allowing,
                "https://auth.example.com",
                Flow::SignIn,
                document()
            )
            .is_ok(),
            "{host}"
        );
    }
}

#[test]
fn a_token_endpoint_on_a_private_address_is_refused_without_a_request_to_it() {
    // `check_server` makes no request: the refusal comes from the document alone.
    let clients = OutboundClients::new(BlockedRanges::default()).unwrap();
    let dest = Destination {
        clients: &clients,
        private_network: false,
        allow_plain_http: false,
    };
    let mut document = server_document("https://auth.example.com");
    document["token_endpoint"] = "https://10.0.0.5/token".into();
    let document: ServerDocument = serde_json::from_value(document).unwrap();

    let error =
        check_server(&dest, "https://auth.example.com", Flow::SignIn, document).unwrap_err();

    assert_eq!(
        error,
        DiscoveryError::Blocked("https://10.0.0.5/token".into())
    );
}

#[tokio::test]
async fn client_credentials_need_the_grant_and_the_named_authentication_when_listed() {
    let (base, _log) = auth_server("", "/.well-known/oauth-authorization-server", |document| {
        document["grant_types_supported"] = json!(["authorization_code"]);
        document["token_endpoint_auth_methods_supported"] = json!(["client_secret_post"]);
    })
    .await;
    let clients = open_clients();
    let flow = Flow::ClientCredentials {
        auth_method: SecretAuth::Basic,
    };

    let error = authorization_server(&dest(&clients), &base, flow)
        .await
        .unwrap_err();

    assert_eq!(error, DiscoveryError::NoClientCredentials);
    assert_eq!(error.field(), Some(DiscoveryField::AuthorizationServer));
}

#[tokio::test]
async fn client_credentials_need_no_sign_in_requirements() {
    let (base, _log) = auth_server("", "/.well-known/oauth-authorization-server", |document| {
        let fields = document.as_object_mut().unwrap();
        fields.remove("code_challenge_methods_supported");
        fields.remove("authorization_response_iss_parameter_supported");
        fields.remove("authorization_endpoint");
    })
    .await;
    let clients = open_clients();
    let flow = Flow::ClientCredentials {
        auth_method: SecretAuth::Basic,
    };

    let found = authorization_server(&dest(&clients), &base, flow)
        .await
        .unwrap();

    assert_eq!(found.authorization_endpoint, None);
}

// ---------------------------------------------------------------------------------------------
// Named authorization server (D13)

#[test]
fn an_authorization_server_the_resource_does_not_list_is_refused_naming_the_listed_ones() {
    let listed = ["https://evil.example".to_owned()];

    let error = check_named(&listed, "https://auth.example.com").unwrap_err();

    assert_eq!(
        error.to_string(),
        "The MCP server does not name this authorization server; it names: https://evil.example"
    );
    assert_eq!(error.field(), Some(DiscoveryField::AuthorizationServer));
}

#[test]
fn a_trailing_slash_that_differs_from_the_listed_value_is_refused() {
    let listed = ["https://idp.example.com/realms/df/".to_owned()];

    assert!(check_named(&listed, "https://idp.example.com/realms/df").is_err());
    assert!(check_named(&listed, "https://idp.example.com/realms/df/").is_ok());
}

#[test]
fn the_bearer_challenge_is_parsed_with_quoting() {
    let params = bearer_params(
        r#"Bearer realm="OAuth", resource_metadata="https://a.example/m?x=1", scope="read write", error=invalid_token"#,
    );

    assert_eq!(params["resource_metadata"], "https://a.example/m?x=1");
    assert_eq!(params["scope"], "read write");
    assert_eq!(params["error"], "invalid_token");
}
