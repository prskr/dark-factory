//! The exchange of the code (`specs/oauth-connect`); the storage of a connect is tested in
//! `df-db` (`catalog::store_connected`).

use df_core::SecretRef;
use df_core::oauth_connect::{FirstTokenRequest, PendingConnect, SecretAuth, start};
use df_db::oauth_clients::{ClientSecret, NewClient, TokenEndpointAuth};
use jiff::{SignedDuration, Timestamp};
use secrecy::ExposeSecret;

use super::super::fixture::{Fixture, key_config};
use super::*;

const REDIRECT: &str = "https://df.example.org/oauth/callback";

fn started(f: &Fixture) -> PendingConnect {
    start(&f.client.start_request(), REDIRECT, false, Timestamp::now())
        .unwrap()
        .1
}

// -- exchange ------------------------------------------------------------------------------------

#[tokio::test]
async fn the_exchange_sends_the_code_the_verifier_and_the_redirect_uri_of_a_public_client() {
    let f = Fixture::new().await;
    f.endpoint.push_token("a1", Some("r1"), Some(3600));
    let pending = started(&f);

    let tokens = f
        .grants
        .exchange(&f.client, "the-code", &pending.verifier, REDIRECT)
        .await
        .unwrap();

    let call = &f.endpoint.calls()[0];
    assert_eq!(call.code.as_deref(), Some("the-code"));
    assert_eq!(
        call.code_verifier.as_deref(),
        Some(pending.verifier.as_str())
    );
    assert_eq!(call.redirect_uri.as_deref(), Some(REDIRECT));
    assert_eq!(call.auth, "none");
    assert_eq!(tokens.access_token.expose_secret(), "a1");
    assert_eq!(tokens.refresh_token.unwrap().expose_secret(), "r1");
    assert_eq!(
        tokens.expires_at - tokens.obtained_at,
        SignedDuration::from_hours(1)
    );
}

#[tokio::test]
async fn the_exchange_authenticates_a_confidential_client_with_its_secret() {
    let reference = SecretRef::parse("k8s://forgejo-oauth/secret").unwrap();
    let f = Fixture::with(key_config(1), |client| NewClient {
        auth: TokenEndpointAuth::Post,
        secret: ClientSecret::Reference(reference.clone()),
        ..client
    })
    .await;
    f.client_secrets.insert(&reference, "from-the-store");
    f.endpoint.push_token("a1", None, None);

    f.grants
        .exchange(&f.client, "c", "v", REDIRECT)
        .await
        .unwrap();

    assert_eq!(f.endpoint.calls()[0].auth, "post:from-the-store");
}

#[tokio::test]
async fn a_token_endpoint_refusal_names_the_status_and_the_error_code() {
    let f = Fixture::new().await;
    f.endpoint.push_status(400, Some("invalid_grant"));

    let error = f
        .grants
        .exchange(&f.client, "code", "v", REDIRECT)
        .await
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        "the token endpoint answered HTTP 400 (invalid_grant)"
    );
}

#[tokio::test]
async fn an_oversized_or_non_ascii_code_reaches_no_server() {
    let f = Fixture::new().await;

    for code in [
        "x".repeat(5000),
        "\u{e9}\u{e9}".to_owned(),
        "a b".to_owned(),
        String::new(),
    ] {
        let error = f
            .grants
            .exchange(&f.client, &code, "v", REDIRECT)
            .await
            .unwrap_err();
        assert!(matches!(error, ConnectError::UnusableCode), "{error}");
    }
    assert!(f.endpoint.calls().is_empty());
}

// -- first token of a client credentials save ----------------------------------------------------

fn first_token_request() -> FirstTokenRequest {
    FirstTokenRequest {
        token_endpoint: "https://idp.example.com/token".into(),
        client_id: "dark-factory".into(),
        auth: SecretAuth::Basic,
        secret_ref: SecretRef::parse("k8s://agw/secret").unwrap(),
        resource: "https://agw.example.com/mcp".into(),
        scopes: vec!["tools:call".into()],
        private_network: false,
    }
}

/// Scenario "Create with client credentials": HTTP Basic, `resource` and the scopes.
#[tokio::test]
async fn the_first_client_credentials_token_is_requested_with_basic_auth_resource_and_scopes() {
    let f = Fixture::new().await;
    f.client_secrets
        .insert(&SecretRef::parse("k8s://agw/secret").unwrap(), "s3");
    f.endpoint.push_token("cc-1", Some("ignored"), Some(300));

    let tokens = f
        .grants
        .request_client_credentials(&first_token_request())
        .await
        .unwrap();

    let call = &f.endpoint.calls()[0];
    assert_eq!(call.endpoint, "https://idp.example.com/token");
    assert_eq!(call.auth, "basic:s3");
    assert_eq!(
        call.resource.as_deref(),
        Some("https://agw.example.com/mcp")
    );
    assert_eq!(call.client_credentials_scope.as_deref(), Some("tools:call"));
    assert_eq!(tokens.access_token.expose_secret(), "cc-1");
    assert!(tokens.refresh_token.is_none());
    assert_eq!(
        tokens.expires_at - tokens.obtained_at,
        SignedDuration::from_mins(5)
    );
}

/// Scenario "First token refused": the message names the status and the OAuth error code.
#[tokio::test]
async fn a_refused_first_client_credentials_token_names_the_status_and_the_error_code() {
    let f = Fixture::new().await;
    f.client_secrets
        .insert(&SecretRef::parse("k8s://agw/secret").unwrap(), "s3");
    f.endpoint.push_status(401, Some("invalid_client"));

    let error = f
        .grants
        .request_client_credentials(&first_token_request())
        .await
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        "The authorization server refused the client credentials (invalid_client)."
    );
}
