use axum::Router;
use axum::http::StatusCode;
use axum::routing::post;
use df_core::{CredentialRef, CredentialTokenError, CredentialTokens};
use df_db::oauth_clients::NewClient;
use df_db::oauth_grants::NO_EXPIRY;

use super::fixture::{Fixture, HOUR, key_config, minutes, secret};
use super::*;

async fn token_of(f: &Fixture) -> Result<df_core::CredentialToken, CredentialTokenError> {
    f.grants.token(&f.credential).await
}

#[tokio::test]
async fn the_token_of_an_oauth_credential_is_the_access_token_of_its_instance_grant() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(60), HOUR).await;
    let expires = f.read(grant).await.unwrap().tokens.expires_at;

    let token = token_of(&f).await.unwrap();

    assert_eq!(token.value.expose_secret(), "t1");
    assert_eq!(token.expires_at, Some(expires));
    assert!(token.git_username.is_none() && token.bot_login.is_none());
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn a_token_without_expiry_still_carries_one_and_a_rejection_refreshes_it() {
    let f = Fixture::new().await;
    f.store_tokens(
        "instance",
        &TokenSet {
            access_token: secret("t1"),
            refresh_token: Some(secret("r1")),
            // Not obtained within the last minute: that would stop the refresh (loop guard).
            obtained_at: Timestamp::now() - SignedDuration::from_mins(5),
            expires_at: NO_EXPIRY,
            scopes: vec![],
        },
    )
    .await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    let token = token_of(&f).await.unwrap();
    assert_eq!(token.expires_at, Some(NO_EXPIRY));
    f.grants.reject(&f.credential, &token.value).await;

    assert_eq!(token_of(&f).await.unwrap().value.expose_secret(), "t2");
    assert_eq!(f.endpoint.calls().len(), 1);
}

#[tokio::test]
async fn an_unavailable_token_endpoint_is_retryable_and_a_rate_limit_says_so() {
    let f = Fixture::new().await;
    f.store("t1", Some("r1"), minutes(90), HOUR).await;
    f.endpoint.push_status(503, None);
    f.endpoint.push_status(429, None);

    let unavailable = token_of(&f).await.unwrap_err();
    let limited = token_of(&f).await.unwrap_err();

    assert!(
        matches!(
            unavailable,
            CredentialTokenError::Mint {
                retry: Some(MintRetry::Unavailable { .. }),
                ..
            }
        ),
        "{unavailable}"
    );
    assert!(
        matches!(
            limited,
            CredentialTokenError::Mint {
                retry: Some(MintRetry::RateLimited { .. }),
                ..
            }
        ),
        "{limited}"
    );
}

/// Scenario "Refresh token revoked in Forgejo": the grant is gone, the credential is marked
/// `refresh-rejected`, and the first failing call and a later one both say "needs authorization".
#[tokio::test]
async fn a_rejected_refresh_token_marks_the_credential_and_every_call_names_it() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_status(400, Some("invalid_grant"));

    let first = token_of(&f).await.unwrap_err();
    let second = token_of(&f).await.unwrap_err();

    for error in [&first, &second] {
        assert!(
            matches!(
                error,
                CredentialTokenError::NotConnected {
                    credential,
                    reason: Some(AuthorizationNeededReason::RefreshRejected)
                } if credential == "docs-mcp"
            ),
            "{error}"
        );
        assert!(error.to_string().contains("needs authorization"), "{error}");
    }
    assert!(f.read(grant).await.is_none(), "the grant is deleted");
    let (reason, _since) = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reason, AuthorizationNeededReason::RefreshRejected);
}

/// oauth-grants "Refresh token already used": Forgejo answers a rotated refresh token with
/// `unauthorized_client`; the grant is deleted and the credential marked `refresh-rejected`.
#[tokio::test]
async fn an_already_used_refresh_token_deletes_the_grant_and_marks_the_credential() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_status(400, Some("unauthorized_client"));

    let error = token_of(&f).await.unwrap_err();

    assert!(
        matches!(
            error,
            CredentialTokenError::NotConnected {
                reason: Some(AuthorizationNeededReason::RefreshRejected),
                ..
            }
        ),
        "{error}"
    );
    assert!(f.read(grant).await.is_none());
    assert!(
        catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
            .await
            .unwrap()
            .is_some()
    );
}

/// Scenario "Refresh token revoked in Forgejo", second replica: its sweep finds no grant and
/// leaves the mark as it is.
#[tokio::test]
async fn a_second_sweep_after_the_rejection_does_not_mark_again() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_status(400, Some("invalid_grant"));
    token_of(&f).await.unwrap_err();
    let first = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap();

    f.grants
        .refresh_if_due(grant, Timestamp::now() + HOUR)
        .await
        .unwrap();

    let second = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(f.endpoint.calls().len(), 1, "no second request");
}

#[tokio::test]
async fn a_credential_whose_grant_is_gone_without_a_mark_is_plainly_not_connected() {
    let f = Fixture::new().await;

    let error = token_of(&f).await.unwrap_err();

    assert!(
        matches!(
            &error,
            CredentialTokenError::NotConnected { reason: None, .. }
        ),
        "{error}"
    );
    assert!(error.to_string().contains("is not connected"), "{error}");
}

#[tokio::test]
async fn a_credential_without_client_is_not_connected() {
    let f = Fixture::new().await;
    let other = catalog::save_credential_ref(
        &f.pool,
        catalog::Actor {
            principal: &df_core::Principal::system("test"),
            roles: &[],
        },
        None,
        &catalog::CredentialRefInput {
            name: "linear-mcp".into(),
            kind: CredentialKind::OAuth {
                issuer: None,
                resource: None,
            },
        },
    )
    .await
    .unwrap();

    let error = f.grants.token(&other).await.unwrap_err();

    assert!(
        matches!(error, CredentialTokenError::NotConnected { .. }),
        "{error}"
    );
}

#[tokio::test]
async fn a_credential_of_another_kind_is_invalid_here() {
    let f = Fixture::new().await;
    let token = CredentialRef {
        kind: CredentialKind::Token {
            secret_ref: df_core::SecretRef::parse("k8s://t/token").unwrap(),
        },
        ..f.credential.clone()
    };

    let error = f.grants.token(&token).await.unwrap_err();

    assert!(
        matches!(error, CredentialTokenError::Invalid { .. }),
        "{error}"
    );
}

#[tokio::test]
async fn a_plain_http_endpoint_is_invalid_naming_the_setting() {
    let f = Fixture::with(key_config(1), |client| NewClient {
        token_endpoint: "http://auth.example.com/token".into(),
        ..client
    })
    .await;
    // Expired: no stored token can stand in for the refresh.
    f.store("t1", Some("r1"), minutes(90), HOUR).await;

    let error = token_of(&f).await.unwrap_err();

    assert!(
        matches!(&error, CredentialTokenError::Invalid { reason, .. } if reason.contains("network.allowPlainHttp")),
        "{error}"
    );
}

#[tokio::test]
async fn a_client_secret_the_store_cannot_read_is_a_secret_error() {
    let reference = df_core::SecretRef::parse("k8s://docs/client-secret").unwrap();
    let f = Fixture::with(key_config(1), |client| NewClient {
        auth: TokenEndpointAuth::Basic,
        secret: oauth_clients::ClientSecret::Reference(reference.clone()),
        ..client
    })
    .await;
    f.store("t1", Some("r1"), minutes(90), HOUR).await;

    let error = token_of(&f).await.unwrap_err();

    assert!(
        matches!(error, CredentialTokenError::Secret { .. }),
        "{error}"
    );
}

/// A token endpoint whose error body contains the refresh token.
async fn leaking_endpoint() -> String {
    let app = Router::new().route(
        "/token",
        post(|| async { (StatusCode::BAD_REQUEST, "secret-body: refresh-token-value") }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/token", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

#[tokio::test]
async fn a_failed_refresh_logs_neither_the_refresh_token_nor_the_response_body() {
    let url = leaking_endpoint().await;
    let f = Fixture::with(key_config(1), |client| NewClient {
        token_endpoint: url,
        ..client
    })
    .await;
    f.store("t1", Some("refresh-token-value"), minutes(90), HOUR)
        .await;
    let http = OAuthGrants::new(
        f.pool.clone(),
        Arc::clone(&f.keys),
        Arc::new(f.client_secrets.clone()),
        Arc::new(HttpTokenEndpoint::new(
            crate::outbound::OutboundClients::new(df_core::public_address::BlockedRanges::none())
                .unwrap(),
        )),
        true,
    );
    let (logs, _guard) = df_telemetry::testing::capture("debug");

    let error = http.token(&f.credential).await.unwrap_err();

    let logged = logs.text();
    assert!(
        logged.contains("refreshing an OAuth grant failed"),
        "{logged}"
    );
    for text in [error.to_string(), logged] {
        assert!(!text.contains("refresh-token-value"), "{text}");
        assert!(!text.contains("secret-body"), "{text}");
    }
}
