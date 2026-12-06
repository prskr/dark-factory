//! OAuth grants in use: the access token of a grant, refreshed before it expires or after an
//! upstream rejected it (`specs/oauth-grants/spec.md`, design D6, D8 and D9 of
//! `oauth-grant-storage`).
//!
//! The encrypted rows are the cache: a use reads one row and decrypts it. A refresh holds the row
//! lock of its grant, so concurrent users of one grant refresh it once.

use std::sync::Arc;
use std::time::Duration;

use df_core::renewal::{is_due_for_sweep, is_fresh};
use df_core::{
    AuthorizationNeededReason, CredentialKind, CredentialRef, CredentialTokenError, MintRetry,
    SecretError, SecretStore,
};
use df_db::catalog::{self, INSTANCE_SUBJECT};
use df_db::data_keys::{DataKeyError, DataKeys};
use df_db::oauth_clients::{
    self, Client, GrantType, OAuthStoreError, StoredSecret, TokenEndpointAuth,
};
use df_db::oauth_grants::{self, Grant, TokenSet};
use jiff::{SignedDuration, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use sqlx::{PgPool, Postgres, Transaction};
use subtle::ConstantTimeEq;
use thiserror::Error;
use uuid::Uuid;

mod connect;
mod credential;
pub mod discovery;
mod endpoint;
pub mod registration;
mod sweep;

use credential::token_error;

#[cfg(any(test, feature = "test-util"))]
pub mod fake;

pub use endpoint::{
    ClientAuth, ClientCredentialsRequest, ExchangeRequest, HttpTokenEndpoint, REQUEST_TIMEOUT,
    RefreshRequest, TokenEndpoint, TokenEndpointError, TokenResponse,
};
pub use sweep::{RefreshSweep, SWEEP_INTERVAL};

/// How long a refresh waits for the row lock of a grant: the HTTP timeout of the refresh plus a
/// margin, so a waiter does not hold a pooled connection longer.
const LOCK_TIMEOUT: Duration = REQUEST_TIMEOUT.saturating_add(Duration::from_secs(2));

/// An access token and when it stops working ([`NO_EXPIRY`] when that is not known).
#[derive(Debug, Clone)]
pub struct AccessToken {
    pub value: SecretString,
    pub expires_at: Timestamp,
}

impl From<&Grant> for AccessToken {
    fn from(grant: &Grant) -> Self {
        Self {
            value: grant.tokens.access_token.clone(),
            expires_at: grant.tokens.expires_at,
        }
    }
}

/// Why a token is not available. Never carries a token, a client secret or a response body.
#[derive(Debug, Error)]
pub enum OAuthError {
    /// No grant: the credential has no OAuth client yet, or its grant was deleted.
    #[error("not connected")]
    NotConnected,
    /// The access token expired and there is no refresh token.
    #[error("the access token expired and there is no refresh token; connect again")]
    Expired,
    /// The grant is rejected and has no refresh token to replace it. It stays: a `401` alone is no
    /// proof that it is dead.
    #[error("the grant is no longer valid; connect again")]
    ReauthorizationNeeded,
    /// The grant was lost without a person asking for it; it is deleted and its credential
    /// reference is marked (design D6).
    #[error("needs authorization: {}", .0.label())]
    AuthorizationNeeded(AuthorizationNeededReason),
    /// The refresh failed; `retry` says whether a later attempt may succeed.
    #[error("refreshing the token failed: {reason}")]
    Refresh {
        reason: String,
        retry: Option<MintRetry>,
    },
    /// The token endpoint is `http://` and `network.allowPlainHttp` is not set.
    #[error(
        "OAuth client `{client_id}` has a plain HTTP token endpoint; set `network.allowPlainHttp` to allow it"
    )]
    PlainHttpRefused { client_id: String },
    /// The client secret could not be read from the secret store.
    #[error("the client secret could not be read: {0}")]
    ClientSecret(SecretError),
    /// A stored value does not decrypt, or its data key is not usable.
    #[error("{0}")]
    Unreadable(String),
    #[error("{0}")]
    Store(OAuthStoreError),
}

/// A token that was rejected less than this many seconds after it was obtained is not refreshed
/// again: an upstream that rejects every token would cost a refresh per call.
const REFRESH_REJECTED_GUARD_SECS: i64 = 60;
/// An expired grant without refresh token is deleted only after this many seconds: replicas
/// compare `expires_at` with their own clocks.
const EXPIRY_MARGIN_SECS: i64 = 60;

fn unavailable(reason: impl Into<String>) -> OAuthError {
    OAuthError::Refresh {
        reason: reason.into(),
        retry: Some(MintRetry::Unavailable {
            retry_after_seconds: None,
        }),
    }
}

impl From<OAuthStoreError> for OAuthError {
    fn from(error: OAuthStoreError) -> Self {
        match error {
            OAuthStoreError::LockTimeout(_) => unavailable("another refresh of this grant is slow"),
            OAuthStoreError::Key(DataKeyError::Store { .. }) => {
                unavailable("the data key could not be read from the default secret store")
            }
            OAuthStoreError::Unreadable { .. }
            | OAuthStoreError::Key(_)
            | OAuthStoreError::Seal(_) => Self::Unreadable(error.to_string()),
            OAuthStoreError::Db(_) | OAuthStoreError::InvalidData(_) => Self::Store(error),
        }
    }
}

impl From<df_db::DbError> for OAuthError {
    fn from(error: df_db::DbError) -> Self {
        Self::Store(error.into())
    }
}

impl From<sqlx::Error> for OAuthError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}

impl OAuthError {
    fn from_endpoint(error: &TokenEndpointError) -> Self {
        Self::Refresh {
            reason: error.to_string(),
            retry: error.retry(),
        }
    }
}

enum Refreshed {
    Token(AccessToken),
    /// The server rejected the refresh token or the client: the grant was deleted.
    Revoked(AuthorizationNeededReason),
}

/// The access tokens of the grants of this instance.
pub struct OAuthGrants {
    pool: PgPool,
    keys: Arc<DataKeys>,
    /// The cached view: client secrets an operator provides are credentials like any other.
    secrets: Arc<dyn SecretStore>,
    endpoint: Arc<dyn TokenEndpoint>,
    allow_plain_http: bool,
    lock_timeout: Duration,
}

impl OAuthGrants {
    pub fn new(
        pool: PgPool,
        keys: Arc<DataKeys>,
        secrets: Arc<dyn SecretStore>,
        endpoint: Arc<dyn TokenEndpoint>,
        allow_plain_http: bool,
    ) -> Self {
        Self {
            pool,
            keys,
            secrets,
            endpoint,
            allow_plain_http,
            lock_timeout: LOCK_TIMEOUT,
        }
    }

    /// Like [`Self::new`] with `lock_timeout` as the wait for the row lock of a grant.
    #[must_use]
    pub fn with_lock_timeout(mut self, lock_timeout: Duration) -> Self {
        self.lock_timeout = lock_timeout;
        self
    }

    /// A token valid for at least the renewal margin; refreshes first when it is due. A refresh
    /// that fails for another reason than a rejected refresh token (a plain HTTP token endpoint
    /// included) still returns the stored token while it has not expired.
    pub async fn access_token(&self, grant: Uuid) -> Result<AccessToken, OAuthError> {
        let stored = self.read(grant).await?;
        if is_fresh(
            stored.tokens.obtained_at,
            stored.tokens.expires_at,
            Timestamp::now(),
        ) {
            return Ok((&stored).into());
        }
        let mut tx = self.pool.begin().await?;
        let locked =
            match oauth_grants::lock_for_refresh(&mut tx, &self.keys, grant, self.lock_timeout)
                .await
            {
                Ok(locked) => locked.ok_or(OAuthError::NotConnected)?,
                Err(OAuthStoreError::LockTimeout(_)) => return Self::after_lock_timeout(&stored),
                Err(error) => return Err(error.into()),
            };
        let now = Timestamp::now();
        if is_fresh(locked.tokens.obtained_at, locked.tokens.expires_at, now) {
            return Ok((&locked).into()); // another replica refreshed it
        }
        let client = oauth_clients::get(&mut *tx, locked.oauth_client_id)
            .await?
            .ok_or(OAuthError::NotConnected)?;
        if locked.tokens.refresh_token.is_none()
            && client.grant_type != GrantType::ClientCredentials
        {
            return if locked.tokens.expires_at > now {
                Ok((&locked).into())
            } else {
                self.expired(tx, &client, &locked, now).await
            };
        }
        match self.refresh(tx, &locked).await {
            Ok(Refreshed::Token(token)) => Ok(token),
            Ok(Refreshed::Revoked(reason)) => Err(OAuthError::AuthorizationNeeded(reason)),
            Err(error) if locked.tokens.expires_at > Timestamp::now() => {
                tracing::warn!(grant = %grant, error = %error, "using the stored access token after a failed refresh");
                Ok((&locked).into())
            }
            Err(error) => Err(error),
        }
    }

    /// After an upstream rejected `rejected`: refreshes the grant only if its stored access
    /// token is still `rejected` (regardless of its expiry), else returns the stored token.
    /// Several replicas that see the same rejection refresh once.
    pub async fn refresh_rejected(
        &self,
        grant: Uuid,
        rejected: &SecretString,
    ) -> Result<AccessToken, OAuthError> {
        let mut tx = self.pool.begin().await?;
        let locked = oauth_grants::lock_for_refresh(&mut tx, &self.keys, grant, self.lock_timeout)
            .await?
            .ok_or(OAuthError::NotConnected)?;
        let same = locked
            .tokens
            .access_token
            .expose_secret()
            .as_bytes()
            .ct_eq(rejected.expose_secret().as_bytes());
        if !bool::from(same) {
            return Ok((&locked).into()); // refreshed elsewhere already
        }
        let client = oauth_clients::get(&mut *tx, locked.oauth_client_id)
            .await?
            .ok_or(OAuthError::NotConnected)?;
        let obtained_ago = Timestamp::now().duration_since(locked.tokens.obtained_at);
        if obtained_ago < SignedDuration::from_secs(REFRESH_REJECTED_GUARD_SECS) {
            // An upstream that rejects every token would cost a refresh per call.
            // Read through the transaction: it holds the grant's row lock.
            let credential =
                match catalog::get_credential_ref(&mut *tx, client.credential_ref_id).await {
                    Ok(Some(credential)) => credential.name,
                    Ok(None) => client.credential_ref_id.to_string(),
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            credential_id = %client.credential_ref_id,
                            "the name of a credential could not be read"
                        );
                        client.credential_ref_id.to_string()
                    }
                };
            tracing::warn!(
                credential,
                "a token obtained less than a minute ago was rejected; not refreshing"
            );
            return Ok((&locked).into());
        }
        if locked.tokens.refresh_token.is_none()
            && client.grant_type != GrantType::ClientCredentials
        {
            // A `401` alone is no proof that the grant is dead: it stays.
            return Err(OAuthError::ReauthorizationNeeded);
        }
        match self.refresh(tx, &locked).await? {
            Refreshed::Token(token) => Ok(token),
            Refreshed::Revoked(reason) => Err(OAuthError::AuthorizationNeeded(reason)),
        }
    }

    /// Refreshes `grant` if the sweep's rule says it is due at `now` (design D9).
    pub async fn refresh_if_due(&self, grant: Uuid, now: Timestamp) -> Result<(), OAuthError> {
        let mut tx = self.pool.begin().await?;
        let Some(locked) =
            oauth_grants::lock_for_refresh(&mut tx, &self.keys, grant, self.lock_timeout).await?
        else {
            return Ok(());
        };
        let tokens = &locked.tokens;
        // A grant without refresh token (client credentials) is renewed when used.
        if tokens.refresh_token.is_none()
            || !is_due_for_sweep(tokens.obtained_at, tokens.expires_at, now)
        {
            return Ok(());
        }
        self.refresh(tx, &locked).await.map(|_refreshed| ())
    }

    /// The grant behind `credential`; `NotConnected` while it has no client or no grant, with the
    /// reason when the credential needs authorization.
    async fn grant_of(&self, credential: &CredentialRef) -> Result<Uuid, CredentialTokenError> {
        if !matches!(credential.kind, CredentialKind::OAuth { .. }) {
            return Err(CredentialTokenError::Invalid {
                credential: credential.name.clone(),
                reason: "not an oauth credential".into(),
            });
        }
        let lookup = |error: OAuthError| token_error(credential, error);
        let client = oauth_clients::get_by_credential(&self.pool, credential.id.as_uuid())
            .await
            .map_err(|error| lookup(error.into()))?;
        let grant = match client {
            Some(client) => oauth_grants::find(&self.pool, client.id, INSTANCE_SUBJECT)
                .await
                .map_err(|error| lookup(error.into()))?,
            None => None,
        };
        match grant {
            Some(grant) => Ok(grant),
            None => Err(self.not_connected(credential).await),
        }
    }

    /// `NotConnected` for `credential`, with the reason of its "authorization needed" mark.
    async fn not_connected(&self, credential: &CredentialRef) -> CredentialTokenError {
        let reason = match catalog::authorization_needed(&self.pool, credential.id.as_uuid()).await
        {
            Ok(mark) => mark.map(|(reason, _since)| reason),
            Err(error) => {
                tracing::warn!(credential = %credential.name, %error, "the authorization mark could not be read");
                None
            }
        };
        CredentialTokenError::NotConnected {
            credential: credential.name.clone(),
            reason,
        }
    }

    async fn read(&self, grant: Uuid) -> Result<Grant, OAuthError> {
        oauth_grants::get(&self.pool, &self.keys, grant)
            .await?
            .ok_or(OAuthError::NotConnected)
    }

    /// The lock wait timed out: the token read before is used while it has not expired.
    fn after_lock_timeout(stored: &Grant) -> Result<AccessToken, OAuthError> {
        if stored.tokens.expires_at > Timestamp::now() {
            Ok(stored.into())
        } else {
            Err(unavailable("another refresh of this grant is slow"))
        }
    }

    /// Refreshes `grant` inside `tx`, which holds its row lock, and commits. A rejected refresh
    /// token deletes the grant. Logs a failure without token, secret or response body.
    async fn refresh(
        &self,
        tx: Transaction<'_, Postgres>,
        grant: &Grant,
    ) -> Result<Refreshed, OAuthError> {
        let result = self.try_refresh(tx, grant).await;
        if let Err(error) = &result {
            tracing::warn!(
                grant = %grant.id,
                client = %grant.oauth_client_id,
                error = %error,
                "refreshing an OAuth grant failed"
            );
        }
        result
    }

    async fn try_refresh(
        &self,
        mut tx: Transaction<'_, Postgres>,
        grant: &Grant,
    ) -> Result<Refreshed, OAuthError> {
        let client = oauth_clients::get(&mut *tx, grant.oauth_client_id)
            .await?
            .ok_or(OAuthError::NotConnected)?;
        if client.token_endpoint.starts_with("http://") && !self.allow_plain_http {
            return Err(OAuthError::PlainHttpRefused {
                client_id: client.client_id,
            });
        }
        let client_secret = self.client_secret(&client).await?;
        let auth = match (client.auth, &client_secret) {
            (TokenEndpointAuth::Basic, Some(secret)) => ClientAuth::Basic(secret),
            (TokenEndpointAuth::Post, Some(secret)) => ClientAuth::Post(secret),
            (TokenEndpointAuth::None, _) => ClientAuth::None,
            (_, None) => {
                return Err(OAuthError::Refresh {
                    reason: "the client authenticates with a secret and has none".into(),
                    retry: None,
                });
            }
        };
        if client.grant_type == GrantType::ClientCredentials {
            return self
                .renew_client_credentials(tx, &client, grant, auth)
                .await;
        }
        let Some(refresh_token) = &grant.tokens.refresh_token else {
            return Err(OAuthError::Expired);
        };
        let request = RefreshRequest {
            endpoint: &client.token_endpoint,
            client_id: &client.client_id,
            auth,
            refresh_token,
            resource: client.resource.as_deref(),
            block_private_addresses: client.block_private_addresses,
        };
        match self.endpoint.refresh(&request).await {
            Ok(response) => {
                let tokens = token_set(grant, response, Timestamp::now());
                oauth_grants::update_refreshed(&mut tx, &self.keys, grant, &tokens).await?;
                oauth_clients::reseal_client_secret(&mut tx, &self.keys, client.id).await?;
                tx.commit().await?;
                Ok(Refreshed::Token(AccessToken {
                    value: tokens.access_token,
                    expires_at: tokens.expires_at,
                }))
            }
            Err(error) if error.is_invalid_grant() => {
                Self::lose_grant(
                    tx,
                    &client,
                    grant,
                    AuthorizationNeededReason::RefreshRejected,
                )
                .await?;
                Ok(Refreshed::Revoked(
                    AuthorizationNeededReason::RefreshRejected,
                ))
            }
            Err(error) => Err(OAuthError::from_endpoint(&error)),
        }
    }

    /// Deletes `grant`, marks its credential "authorization needed" with `reason` and commits,
    /// logging the transition once.
    async fn lose_grant(
        mut tx: Transaction<'_, Postgres>,
        client: &Client,
        grant: &Grant,
        reason: AuthorizationNeededReason,
    ) -> Result<(), OAuthError> {
        oauth_grants::delete(&mut *tx, grant.id).await?;
        let marked = catalog::mark_authorization_needed(
            &mut tx,
            client.credential_ref_id,
            reason,
            Timestamp::now(),
        )
        .await?;
        tx.commit().await?;
        if let Some(credential) = marked {
            tracing::warn!(
                credential,
                reason = reason.as_str(),
                "credential needs authorization"
            );
        }
        Ok(())
    }

    /// An access token without refresh token expired: within the clock-skew margin the grant
    /// stays (another replica's clock may differ), later it is deleted and its credential marked.
    async fn expired(
        &self,
        tx: Transaction<'_, Postgres>,
        client: &Client,
        grant: &Grant,
        now: Timestamp,
    ) -> Result<AccessToken, OAuthError> {
        let ago = now.duration_since(grant.tokens.expires_at);
        if ago <= SignedDuration::from_secs(EXPIRY_MARGIN_SECS) {
            return Err(OAuthError::Expired);
        }
        let reason = AuthorizationNeededReason::Expired;
        Self::lose_grant(tx, client, grant, reason).await?;
        Err(OAuthError::AuthorizationNeeded(reason))
    }

    /// Requests a new token for a client credentials grant (design D12); a refusal of the client
    /// deletes the grant and marks the credential `client-rejected`.
    async fn renew_client_credentials(
        &self,
        mut tx: Transaction<'_, Postgres>,
        client: &Client,
        grant: &Grant,
        auth: ClientAuth<'_>,
    ) -> Result<Refreshed, OAuthError> {
        let scope = client.scopes.join(" ");
        let request = ClientCredentialsRequest {
            endpoint: &client.token_endpoint,
            client_id: &client.client_id,
            auth,
            resource: client.resource.as_deref(),
            scope: (!scope.is_empty()).then_some(scope.as_str()),
            block_private_addresses: client.block_private_addresses,
        };
        match self.endpoint.client_credentials(&request).await {
            Ok(response) => {
                // A refresh token in the answer is ignored.
                let mut tokens = token_set(grant, response, Timestamp::now());
                tokens.refresh_token = None;
                oauth_grants::update_refreshed(&mut tx, &self.keys, grant, &tokens).await?;
                oauth_clients::reseal_client_secret(&mut tx, &self.keys, client.id).await?;
                tx.commit().await?;
                Ok(Refreshed::Token(AccessToken {
                    value: tokens.access_token,
                    expires_at: tokens.expires_at,
                }))
            }
            Err(error) if error.is_client_rejected() => {
                Self::lose_grant(tx, client, grant, AuthorizationNeededReason::ClientRejected)
                    .await?;
                Ok(Refreshed::Revoked(
                    AuthorizationNeededReason::ClientRejected,
                ))
            }
            Err(error) => Err(OAuthError::from_endpoint(&error)),
        }
    }

    /// The client secret: read from the secret store, or decrypted when registered.
    async fn client_secret(&self, client: &Client) -> Result<Option<SecretString>, OAuthError> {
        match &client.secret {
            StoredSecret::None => Ok(None),
            StoredSecret::Reference(reference) => self
                .secrets
                .get(reference)
                .await
                .map(Some)
                .map_err(OAuthError::ClientSecret),
            StoredSecret::Registered(_) => {
                Ok(oauth_clients::open_secret(&self.keys, client).await?)
            }
        }
    }
}

/// The tokens a refresh response gives: the new refresh token or else the old one, and the new
/// scopes or else the old ones. A response without lifetime gives [`NO_EXPIRY`].
fn token_set(grant: &Grant, response: TokenResponse, now: Timestamp) -> TokenSet {
    let expires_at = response.expires_at(now);
    TokenSet {
        access_token: response.access_token,
        refresh_token: response
            .refresh_token
            .or_else(|| grant.tokens.refresh_token.clone()),
        obtained_at: now,
        expires_at,
        scopes: response
            .scopes
            .unwrap_or_else(|| grant.tokens.scopes.clone()),
    }
}

#[cfg(test)]
mod blocked_tests;
#[cfg(test)]
mod credential_tests;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;
