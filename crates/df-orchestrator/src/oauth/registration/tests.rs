use std::sync::{Arc, Mutex};

use axum::Router;
use axum::http::StatusCode;
use axum::routing::post;
use df_core::oauth_connect::SecretAuth;
use df_core::public_address::BlockedRanges;
use secrecy::ExposeSecret;

use super::*;
use crate::outbound::OutboundClients;

/// A registration endpoint on loopback answering `status` with `answer`; returns its URL and the
/// request bodies.
async fn endpoint(status: u16, answer: serde_json::Value) -> (String, Arc<Mutex<Vec<String>>>) {
    let bodies: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = bodies.clone();
    let app = Router::new().route(
        "/register",
        post(move |body: String| {
            let (seen, answer) = (seen.clone(), answer.to_string());
            async move {
                seen.lock().unwrap().push(body);
                (StatusCode::from_u16(status).unwrap(), answer)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/register", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, bodies)
}

async fn register_at(url: &str) -> Result<RegisteredClient, DiscoveryError> {
    let clients = OutboundClients::new(BlockedRanges::none()).unwrap();
    let dest = Destination {
        clients: &clients,
        private_network: true,
        allow_plain_http: true,
    };
    register(
        &dest,
        url,
        &RegistrationRequest {
            redirect_uri: "https://df.example.org/oauth/callback",
            scope: Some("read write"),
        },
    )
    .await
}

#[tokio::test]
async fn the_registration_asks_for_a_public_client_and_stores_the_client_id() {
    let (url, bodies) = endpoint(201, serde_json::json!({"client_id": "abc"})).await;

    let client = register_at(&url).await.unwrap();

    assert_eq!(client.client_id, "abc");
    assert!(client.secret.is_none());
    let sent: serde_json::Value = serde_json::from_str(&bodies.lock().unwrap()[0]).unwrap();
    assert_eq!(sent["client_name"], "Dark Factory");
    assert_eq!(
        sent["redirect_uris"],
        serde_json::json!(["https://df.example.org/oauth/callback"])
    );
    assert_eq!(
        sent["grant_types"],
        serde_json::json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(sent["response_types"], serde_json::json!(["code"]));
    assert_eq!(sent["token_endpoint_auth_method"], "none");
    assert_eq!(sent["scope"], "read write");
}

#[tokio::test]
async fn a_returned_client_secret_comes_with_its_authentication_method() {
    let (url, _bodies) = endpoint(
        201,
        serde_json::json!({
            "client_id": "abc",
            "client_secret": "s3cret",
            "token_endpoint_auth_method": "client_secret_basic",
        }),
    )
    .await;

    let client = register_at(&url).await.unwrap();

    let (secret, auth) = client.secret.unwrap();
    assert_eq!(secret.expose_secret(), "s3cret");
    assert_eq!(auth, SecretAuth::Basic);
}

#[tokio::test]
async fn a_refused_registration_names_the_url_and_status_only() {
    let (url, _bodies) = endpoint(400, serde_json::json!({"error": "invalid_redirect_uri"})).await;

    let error = register_at(&url).await.unwrap_err();

    assert_eq!(
        error,
        DiscoveryError::RegistrationFailed {
            url: url.clone(),
            status: 400
        }
    );
    assert!(!error.to_string().contains("invalid_redirect_uri"));
}
