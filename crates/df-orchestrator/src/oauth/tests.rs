use std::time::Duration;

use df_core::{CredentialTokens, SecretRef};
use df_db::oauth_clients::{ClientSecret, GrantType, NewClient, TokenEndpointAuth};
use df_db::oauth_grants::NO_EXPIRY;

use super::fixture::{Fixture, HOUR, key_config, minutes, secret};
use super::*;

fn value(token: &AccessToken) -> &str {
    token.value.expose_secret()
}

// ---------------------------------------------------------------------------------------------
// Renewal margin

#[tokio::test]
async fn a_token_valid_long_enough_is_returned_without_a_call() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(11), HOUR).await;

    let token = f.grants.access_token(grant).await.unwrap();

    assert_eq!(value(&token), "t1");
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn a_token_inside_the_margin_is_refreshed_and_stored() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(9), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    let token = f.grants.access_token(grant).await.unwrap();

    assert_eq!(value(&token), "t2");
    let stored = f.read(grant).await.unwrap();
    assert_eq!(stored.tokens.access_token.expose_secret(), "t2");
    assert_eq!(stored.tokens.refresh_token.unwrap().expose_secret(), "r2");
    assert!(stored.tokens.expires_at > Timestamp::now() + minutes(55));
    let calls = f.endpoint.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].refresh_token, "r1");
    assert_eq!(
        calls[0].resource.as_deref(),
        Some("https://mcp.example.com/mcp")
    );
}

#[tokio::test]
async fn a_short_lived_token_with_half_its_life_left_is_not_refreshed() {
    let f = Fixture::new().await;
    let grant = f
        .store_expiring("t1", Some("r1"), minutes(6), minutes(10))
        .await;

    let token = f.grants.access_token(grant).await.unwrap();

    assert_eq!(value(&token), "t1");
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn two_users_at_once_refresh_once_and_get_the_same_token() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));
    let gate = f.endpoint.hold();
    let other_replica = OAuthGrants::new(
        f.pool.clone(),
        Arc::clone(&f.keys),
        Arc::new(f.client_secrets.clone()),
        Arc::new(f.endpoint.clone()),
        false,
    )
    .with_lock_timeout(Duration::from_secs(5));
    let first = tokio::spawn({
        let grants = Arc::clone(&f.grants);
        async move { grants.access_token(grant).await }
    });
    gate.entered().await; // the first caller refreshes and holds the row lock
    let second = tokio::spawn(async move { other_replica.access_token(grant).await });
    df_test_postgres::wait_for_lock_wait(&f.pool).await;

    gate.release();

    assert_eq!(value(&first.await.unwrap().unwrap()), "t2");
    assert_eq!(value(&second.await.unwrap().unwrap()), "t2");
    assert_eq!(f.endpoint.calls().len(), 1);
}

#[tokio::test]
async fn an_expired_token_without_refresh_token_deletes_the_grant_and_marks_the_credential() {
    let f = Fixture::new().await;
    let grant = f.store("t1", None, minutes(90), HOUR).await;

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(error.to_string().contains("needs authorization"), "{error}");
    assert!(f.endpoint.calls().is_empty());
    assert!(f.read(grant).await.is_none(), "the grant is deleted");
    let mark = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap();
    assert_eq!(
        mark.map(|(reason, _)| reason),
        Some(AuthorizationNeededReason::Expired)
    );
}

/// Task 2.7: a Forgejo credential (a client without resource) behaves the same.
#[tokio::test]
async fn an_expired_forgejo_token_without_refresh_token_deletes_the_grant_and_marks_the_credential()
{
    let f = Fixture::with(key_config(1), |client| NewClient {
        resource: None,
        ..client
    })
    .await;
    let grant = f.store("t1", None, minutes(90), HOUR).await;

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(error.to_string().contains("needs authorization"), "{error}");
    assert!(f.read(grant).await.is_none(), "the grant is deleted");
    let mark = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap();
    assert_eq!(
        mark.map(|(reason, _)| reason),
        Some(AuthorizationNeededReason::Expired)
    );
}

#[tokio::test]
async fn a_token_expired_within_the_clock_skew_margin_keeps_its_grant_unmarked() {
    let f = Fixture::new().await;
    let grant = f
        .store("t1", None, HOUR + SignedDuration::from_secs(30), HOUR)
        .await;

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(matches!(error, OAuthError::Expired), "{error}");
    assert!(f.read(grant).await.is_some(), "the row is kept");
    let mark = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap();
    assert!(mark.is_none());
}

#[tokio::test]
async fn a_token_inside_the_margin_without_refresh_token_is_still_handed_out() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", None, minutes(5), HOUR).await;

    assert_eq!(value(&f.grants.access_token(grant).await.unwrap()), "t1");
}

#[tokio::test]
async fn a_missing_grant_is_not_connected() {
    let f = Fixture::new().await;

    let error = f.grants.access_token(Uuid::now_v7()).await.unwrap_err();

    assert!(matches!(error, OAuthError::NotConnected), "{error}");
}

// ---------------------------------------------------------------------------------------------
// Failures of a refresh

#[tokio::test]
async fn a_token_endpoint_that_is_down_leaves_a_valid_token_in_use_and_the_grant_unchanged() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_status(503, None);

    let token = f.grants.access_token(grant).await.unwrap();

    assert_eq!(value(&token), "t1");
    assert_eq!(
        f.read(grant)
            .await
            .unwrap()
            .tokens
            .access_token
            .expose_secret(),
        "t1"
    );
}

#[tokio::test]
async fn a_server_error_after_expiry_is_a_refresh_error_and_the_grant_stays() {
    let f = Fixture::new().await;
    let grant = f.store("t1", Some("r1"), minutes(90), HOUR).await;
    f.endpoint.push_status(503, None);

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(
        matches!(
            error,
            OAuthError::Refresh {
                retry: Some(MintRetry::Unavailable { .. }),
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(
        f.read(grant)
            .await
            .unwrap()
            .tokens
            .access_token
            .expose_secret(),
        "t1"
    );
}

#[tokio::test]
async fn a_rejected_refresh_token_deletes_the_grant() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_status(400, Some("invalid_grant"));

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(
        matches!(
            error,
            OAuthError::AuthorizationNeeded(AuthorizationNeededReason::RefreshRejected)
        ),
        "{error}"
    );
    assert!(f.read(grant).await.is_none());
}

#[tokio::test]
async fn a_wrong_token_type_fails_the_refresh_and_changes_nothing() {
    let f = Fixture::new().await;
    let grant = f.store("t1", Some("r1"), minutes(90), HOUR).await;
    f.endpoint.push(Err(TokenEndpointError::Response(
        "token_type is not bearer",
    )));

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(
        matches!(error, OAuthError::Refresh { retry: None, .. }),
        "{error}"
    );
    assert_eq!(
        f.read(grant)
            .await
            .unwrap()
            .tokens
            .access_token
            .expose_secret(),
        "t1"
    );
}

#[tokio::test]
async fn a_lock_wait_that_times_out_returns_a_valid_token_and_fails_for_an_expired_one() {
    let f = Fixture::new().await;
    let valid = f
        .store_for("valid", "t-valid", Some("r"), minutes(55), HOUR)
        .await;
    let expired = f
        .store_for("expired", "t-expired", Some("r"), minutes(90), HOUR)
        .await;
    let mut holder = f.pool.begin().await.unwrap();
    for grant in [valid, expired] {
        sqlx::query("SELECT 1 FROM oauth_grants WHERE id = $1 FOR UPDATE")
            .bind(grant)
            .fetch_one(&mut *holder)
            .await
            .unwrap();
    }

    let token = f.grants.access_token(valid).await.unwrap();
    let error = f.grants.access_token(expired).await.unwrap_err();

    assert_eq!(value(&token), "t-valid");
    assert!(
        matches!(
            error,
            OAuthError::Refresh {
                retry: Some(MintRetry::Unavailable { .. }),
                ..
            }
        ),
        "{error}"
    );
    assert!(f.endpoint.calls().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Token response handling

#[tokio::test]
async fn without_a_new_refresh_token_the_previous_one_is_kept_and_sealed_again() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", None, Some(3600));

    f.grants.access_token(grant).await.unwrap();

    let stored = f.read(grant).await.unwrap();
    assert_eq!(stored.tokens.refresh_token.unwrap().expose_secret(), "r1");
}

#[tokio::test]
async fn a_token_without_expiry_is_never_refreshed_before_use() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), None);

    f.grants.access_token(grant).await.unwrap();
    let stored = f.read(grant).await.unwrap();
    let again = f.grants.access_token(grant).await.unwrap();

    assert_eq!(stored.tokens.expires_at, NO_EXPIRY);
    assert_eq!(value(&again), "t2");
    assert_eq!(f.endpoint.calls().len(), 1);
}

#[tokio::test]
async fn a_very_short_lifetime_is_stored_as_60_seconds_after_it_was_obtained() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(60));

    f.grants.access_token(grant).await.unwrap();

    let tokens = f.read(grant).await.unwrap().tokens;
    assert_eq!(
        tokens.expires_at.duration_since(tokens.obtained_at),
        minutes(1)
    );
}

// ---------------------------------------------------------------------------------------------
// Rotation

#[tokio::test]
async fn a_refresh_after_rotation_seals_both_tokens_with_the_new_key() {
    let f = Fixture::with(key_config(2), |client| client).await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    assert_eq!(f.headers(grant).await.0, "xchacha20poly1305$k=1");
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    f.grants.access_token(grant).await.unwrap();

    let (access, refresh) = f.headers(grant).await;
    assert_eq!(access, "xchacha20poly1305$k=2");
    assert_eq!(refresh.as_deref(), Some("xchacha20poly1305$k=2"));
}

#[tokio::test]
async fn a_registered_client_secret_moves_to_the_new_key_on_refresh_and_is_used_decrypted() {
    let f = Fixture::with(key_config(2), |client| NewClient {
        auth: TokenEndpointAuth::Basic,
        secret: ClientSecret::Registered(secret("registered-secret")),
        ..client
    })
    .await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    f.grants.access_token(grant).await.unwrap();

    assert_eq!(f.endpoint.calls()[0].auth, "basic:registered-secret");
    let header: String = sqlx::query_scalar(
        "SELECT split_part(client_secret, '$', 3) FROM oauth_clients WHERE id = $1",
    )
    .bind(f.client.id)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(header, "k=2");
}

#[tokio::test]
async fn an_operators_client_secret_is_read_from_the_secret_store() {
    let reference = SecretRef::parse("k8s://docs/client-secret").unwrap();
    let f = Fixture::with(key_config(1), |client| NewClient {
        auth: TokenEndpointAuth::Post,
        secret: ClientSecret::Reference(reference.clone()),
        ..client
    })
    .await;
    f.client_secrets.insert(&reference, "from-the-store");
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    f.grants.access_token(grant).await.unwrap();

    assert_eq!(f.endpoint.calls()[0].auth, "post:from-the-store");
}

// ---------------------------------------------------------------------------------------------
// Plain HTTP

async fn plain_http_fixture() -> Fixture {
    Fixture::with(key_config(1), |client| NewClient {
        token_endpoint: "http://auth.example.com/token".into(),
        ..client
    })
    .await
}

#[tokio::test]
async fn a_plain_http_token_endpoint_sends_no_request_and_a_valid_token_is_still_returned() {
    let f = plain_http_fixture().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    let (logs, _guard) = df_telemetry::testing::capture("warn");

    let token = f.grants.access_token(grant).await.unwrap();

    assert_eq!(value(&token), "t1");
    assert!(f.endpoint.calls().is_empty());
    assert_eq!(
        f.read(grant)
            .await
            .unwrap()
            .tokens
            .access_token
            .expose_secret(),
        "t1"
    );
    let logged = logs.text();
    assert!(logged.contains("network.allowPlainHttp"), "{logged}");
    assert!(logged.contains("docs-client"), "{logged}");
}

#[tokio::test]
async fn an_expired_token_with_a_plain_http_token_endpoint_fails_naming_the_setting() {
    let f = plain_http_fixture().await;
    let grant = f.store("t1", Some("r1"), minutes(90), HOUR).await;

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(
        error.to_string().contains("network.allowPlainHttp"),
        "{error}"
    );
    assert!(error.to_string().contains("docs-client"), "{error}");
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn a_plain_http_token_endpoint_is_called_when_allowed() {
    let f = plain_http_fixture().await;
    let grant = f.store_expiring("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    let token = f
        .grants_allowing_plain_http()
        .access_token(grant)
        .await
        .unwrap();

    assert_eq!(value(&token), "t2");
    assert_eq!(f.endpoint.calls().len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Refresh after a rejected token

#[tokio::test]
async fn a_rejected_token_is_refreshed_even_when_it_is_not_due() {
    let f = Fixture::new().await;
    let grant = f.store("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));

    let token = f
        .grants
        .refresh_rejected(grant, &secret("t1"))
        .await
        .unwrap();

    assert_eq!(value(&token), "t2");
    assert_eq!(value(&f.grants.access_token(grant).await.unwrap()), "t2");
    assert_eq!(f.endpoint.calls().len(), 1);
}

/// "Rejected right after it was obtained", for a forge credential (a client without resource) and
/// an MCP server OAuth credential: no token request, the token is returned, the warning names the
/// credential.
#[tokio::test]
async fn a_token_rejected_right_after_it_was_obtained_is_kept_and_the_warning_names_the_credential()
{
    for resource in [None, Some("https://mcp.example.com/mcp".to_owned())] {
        let f = Fixture::with(key_config(1), |client| NewClient {
            resource: resource.clone(),
            ..client
        })
        .await;
        let grant = f
            .store("t1", Some("r1"), SignedDuration::from_secs(10), HOUR)
            .await;
        let (logs, _guard) = df_telemetry::testing::capture("warn");

        let token = f
            .grants
            .refresh_rejected(grant, &secret("t1"))
            .await
            .unwrap();

        assert_eq!(value(&token), "t1", "{resource:?}");
        assert!(f.endpoint.calls().is_empty(), "{resource:?}");
        let logged = logs.text();
        assert!(
            logged.contains("less than a minute ago") && logged.contains("docs-mcp"),
            "{resource:?}: {logged}"
        );
        assert!(!logged.contains(&grant.to_string()), "{logged}");
    }
}

#[tokio::test]
async fn a_rejection_report_that_waits_too_long_for_the_row_lock_fails_as_unavailable() {
    let f = Fixture::new().await;
    let grant = f.store("t1", Some("r1"), minutes(5), HOUR).await;
    let mut holder = f.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM oauth_grants WHERE id = $1 FOR UPDATE")
        .bind(grant)
        .fetch_one(&mut *holder)
        .await
        .unwrap();

    let error = f
        .grants
        .refresh_rejected(grant, &secret("t1"))
        .await
        .unwrap_err();

    assert!(
        matches!(
            error,
            OAuthError::Refresh {
                retry: Some(MintRetry::Unavailable { .. }),
                ..
            }
        ),
        "{error}"
    );
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn a_token_already_refreshed_elsewhere_is_returned_without_a_call() {
    let f = Fixture::new().await;
    let grant = f.store_expiring("t2", Some("r2"), minutes(60), HOUR).await;

    let token = f
        .grants
        .refresh_rejected(grant, &secret("t1"))
        .await
        .unwrap();

    assert_eq!(value(&token), "t2");
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn three_replicas_reporting_the_same_rejection_refresh_once() {
    let f = Fixture::new().await;
    let grant = f.store("t1", Some("r1"), minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("r2"), Some(3600));
    let gate = f.endpoint.hold();
    let report = || {
        let replica = OAuthGrants::new(
            f.pool.clone(),
            Arc::clone(&f.keys),
            Arc::new(f.client_secrets.clone()),
            Arc::new(f.endpoint.clone()),
            false,
        )
        .with_lock_timeout(Duration::from_secs(5));
        tokio::spawn(async move { replica.refresh_rejected(grant, &secret("t1")).await })
    };
    let first = report();
    gate.entered().await; // the first replica refreshes and holds the row lock
    let second = report();
    df_test_postgres::wait_for_lock_wait(&f.pool).await;
    let third = report();

    gate.release();

    for replica in [first, second, third] {
        assert_eq!(value(&replica.await.unwrap().unwrap()), "t2");
    }
    assert_eq!(f.endpoint.calls().len(), 1);
}

#[tokio::test]
async fn a_rejected_token_without_refresh_token_needs_authorization_and_the_grant_stays() {
    let f = Fixture::new().await;
    let grant = f.store("t1", None, minutes(5), HOUR).await;

    let error = f
        .grants
        .refresh_rejected(grant, &secret("t1"))
        .await
        .unwrap_err();

    assert!(
        matches!(error, OAuthError::ReauthorizationNeeded),
        "{error}"
    );
    assert!(f.read(grant).await.is_some());
    assert!(f.endpoint.calls().is_empty());
}

#[tokio::test]
async fn a_token_rejected_right_after_it_was_obtained_is_not_refreshed_again() {
    let f = Fixture::new().await;
    let grant = f
        .store("t1", Some("r1"), SignedDuration::from_secs(10), HOUR)
        .await;

    let token = f
        .grants
        .refresh_rejected(grant, &secret("t1"))
        .await
        .unwrap();

    assert_eq!(value(&token), "t1");
    assert!(
        f.endpoint.calls().is_empty(),
        "no request within the minute"
    );
}

// ---------------------------------------------------------------------------------------------
// Client credentials

/// A client credentials client whose secret `s3cret` is in the store.
async fn client_credentials_fixture() -> Fixture {
    let reference = SecretRef::parse("k8s://machine/secret").unwrap();
    let f = Fixture::with(key_config(1), |client| NewClient {
        authorization_endpoint: None,
        grant_type: GrantType::ClientCredentials,
        auth: TokenEndpointAuth::Basic,
        secret: ClientSecret::Reference(reference.clone()),
        ..client
    })
    .await;
    f.client_secrets.insert(&reference, "s3cret");
    f
}

#[tokio::test]
async fn a_due_client_credentials_token_is_replaced_without_a_refresh_token() {
    let f = client_credentials_fixture().await;
    let grant = f.store_expiring("t1", None, minutes(5), HOUR).await;
    f.endpoint.push_token("t2", Some("ignored"), Some(3600));

    let token = f.grants.access_token(grant).await.unwrap();

    assert_eq!(value(&token), "t2");
    let calls = f.endpoint.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].auth, "basic:s3cret");
    assert_eq!(
        calls[0].resource.as_deref(),
        Some("https://mcp.example.com/mcp")
    );
    assert_eq!(calls[0].client_credentials_scope.as_deref(), Some("read"));
    assert!(f.read(grant).await.unwrap().tokens.refresh_token.is_none());
}

#[tokio::test]
async fn two_concurrent_callers_of_a_due_client_credentials_token_request_one_token() {
    let f = client_credentials_fixture().await;
    let grant = f.store_expiring("t1", None, minutes(5), HOUR).await;
    f.endpoint.push_token("t2", None, Some(3600));
    let gate = f.endpoint.hold();
    let call = || {
        let grants = Arc::clone(&f.grants);
        tokio::spawn(async move { grants.access_token(grant).await })
    };
    let first = call();
    gate.entered().await;
    let second = call();
    df_test_postgres::wait_for_lock_wait(&f.pool).await;

    gate.release();

    for caller in [first, second] {
        assert_eq!(value(&caller.await.unwrap().unwrap()), "t2");
    }
    assert_eq!(f.endpoint.calls().len(), 1);
}

#[tokio::test]
async fn a_rejected_client_credentials_token_is_replaced() {
    let f = client_credentials_fixture().await;
    let grant = f.store("t1", None, minutes(5), HOUR).await;
    f.endpoint.push_token("t2", None, Some(3600));

    let token = f
        .grants
        .refresh_rejected(grant, &secret("t1"))
        .await
        .unwrap();

    assert_eq!(value(&token), "t2");
}

#[tokio::test]
async fn a_refused_client_deletes_the_grant_and_marks_the_credential_client_rejected() {
    let f = client_credentials_fixture().await;
    let grant = f.store_expiring("t1", None, minutes(5), HOUR).await;
    f.endpoint.push_status(401, Some("invalid_client"));

    let error = f.grants.access_token(grant).await.unwrap_err();

    assert!(
        matches!(
            error,
            OAuthError::AuthorizationNeeded(AuthorizationNeededReason::ClientRejected)
        ),
        "{error}"
    );
    assert!(f.read(grant).await.is_none());
    let mark = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap();
    assert_eq!(
        mark.map(|(reason, _)| reason),
        Some(AuthorizationNeededReason::ClientRejected)
    );
    // While marked there is no grant: `token` makes no further request.
    let calls = f.endpoint.calls().len();
    let token_error = f.grants.token(&f.credential).await.unwrap_err();
    assert!(
        matches!(token_error, CredentialTokenError::NotConnected { .. }),
        "{token_error}"
    );
    assert_eq!(f.endpoint.calls().len(), calls);
}

#[tokio::test]
async fn an_authorization_server_that_is_down_leaves_the_stored_client_credentials_token() {
    let f = client_credentials_fixture().await;
    let grant = f.store_expiring("t1", None, minutes(5), HOUR).await;
    f.endpoint.push_status(503, None);

    let token = f.grants.access_token(grant).await.unwrap();

    assert_eq!(value(&token), "t1");
    assert!(f.read(grant).await.is_some());
    let mark = catalog::authorization_needed(&f.pool, f.credential.id.as_uuid())
        .await
        .unwrap();
    assert!(mark.is_none());
}

#[tokio::test]
async fn a_client_credentials_credential_without_grant_is_not_connected_and_makes_no_request() {
    let f = client_credentials_fixture().await;

    let error = f.grants.token(&f.credential).await.unwrap_err();

    assert!(
        matches!(error, CredentialTokenError::NotConnected { .. }),
        "{error}"
    );
    assert!(f.endpoint.calls().is_empty());
}
