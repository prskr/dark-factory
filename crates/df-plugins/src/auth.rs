//! [`CredentialTokens`] for the credential kinds the control plane resolves itself: a fixed
//! `token` is read from the secret store at each use, a `github-app` token is minted and kept in
//! memory (design D3). Nothing here writes a token anywhere.

mod github_app;
mod jwt;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use df_core::renewal::is_fresh;
use df_core::routing::RoutingTable;
use df_core::{
    CredentialKind, CredentialRef, CredentialRefId, CredentialToken, CredentialTokenError,
    CredentialTokens, MintRetry, SecretStore,
};
use jiff::{SignedDuration, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use subtle::ConstantTimeEq as _;

use github_app::{GitHubAppMinter, Mint, Minted};

/// The Git user name of an installation token.
const GITHUB_APP_GIT_USERNAME: &str = "x-access-token";
/// How long a credential pauses after a failed mint that names no wait.
const DEFAULT_PAUSE: SignedDuration = SignedDuration::from_secs(5);
/// A cached token that is valid for longer than this is kept when its renewal fails.
const KEEP_WHEN_RENEWAL_FAILS: SignedDuration = SignedDuration::from_mins(2);

/// The time source of the token cache. Public (`test-util` feature) for tests that move time.
#[cfg_attr(
    not(feature = "test-util"),
    expect(unreachable_pub, reason = "exported only with the test-util feature")
)]
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}

/// The wall clock.
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Tokens of `token` and `github-app` credentials.
pub struct HostCredentialTokens {
    secrets: Arc<dyn SecretStore>,
    minter: Arc<dyn Mint>,
    clock: Arc<dyn Clock>,
    /// One lock per credential: a mint holds its slot, so parallel calls wait for it and a slow
    /// mint never delays another credential.
    slots: Mutex<HashMap<CredentialRefId, Arc<tokio::sync::Mutex<Slot>>>>,
}

#[derive(Default)]
struct Slot {
    cached: Option<Cached>,
    failure: Option<Failure>,
}

struct Cached {
    /// The kind the token was minted for: a changed kind never reuses it.
    kind: CredentialKind,
    token: SecretString,
    bot_login: String,
    obtained_at: Timestamp,
    expires_at: Timestamp,
}

struct Failure {
    until: Timestamp,
    error: CredentialTokenError,
}

impl HostCredentialTokens {
    /// `secrets` is the cached `credentials` view of the secret stores. `routes` says which API
    /// URLs a GitHub App may use and whether plain HTTP is allowed (`network.allowPlainHttp`).
    pub fn new(
        secrets: Arc<dyn SecretStore>,
        routes: RoutingTable,
    ) -> Result<Self, reqwest::Error> {
        Self::build(secrets, routes, Arc::new(SystemClock))
    }

    /// Like [`Self::new`] with another time source.
    #[cfg(feature = "test-util")]
    pub fn with_clock(
        secrets: Arc<dyn SecretStore>,
        routes: RoutingTable,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, reqwest::Error> {
        Self::build(secrets, routes, clock)
    }

    fn build(
        secrets: Arc<dyn SecretStore>,
        routes: RoutingTable,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, reqwest::Error> {
        let minter = GitHubAppMinter::new(secrets.clone(), routes, clock.clone())?;
        Ok(Self::with_parts(secrets, Arc::new(minter), clock))
    }

    fn with_parts(
        secrets: Arc<dyn SecretStore>,
        minter: Arc<dyn Mint>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            secrets,
            minter,
            clock,
            slots: Mutex::new(HashMap::new()),
        }
    }

    fn slot(&self, id: CredentialRefId) -> Arc<tokio::sync::Mutex<Slot>> {
        let mut slots = self
            .slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slots.entry(id).or_default().clone()
    }

    async fn fixed(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError> {
        let CredentialKind::Token { secret_ref } = &credential.kind else {
            return Err(not_handled(credential));
        };
        let value =
            self.secrets
                .get(secret_ref)
                .await
                .map_err(|source| CredentialTokenError::Secret {
                    credential: credential.name.clone(),
                    source,
                })?;
        Ok(CredentialToken {
            value,
            expires_at: None,
            git_username: None,
            bot_login: None,
        })
    }

    async fn github_app(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError> {
        let slot = self.slot(credential.id);
        let mut slot = slot.lock().await;
        let now = self.clock.now();
        if slot
            .cached
            .as_ref()
            .is_some_and(|cached| cached.kind != credential.kind)
        {
            slot.cached = None;
        }
        if let Some(cached) = slot
            .cached
            .as_ref()
            .filter(|c| is_fresh(c.obtained_at, c.expires_at, now))
        {
            return Ok(cached.to_token());
        }
        if let Some(failure) = slot.failure.as_ref().filter(|f| f.until > now) {
            let error = with_rest_of_pause(&failure.error, failure.until, now);
            return Self::cached_or(&slot, now, error, credential, false);
        }
        match self.minter.mint(credential).await {
            Ok(minted) => {
                let obtained_at = self.clock.now();
                let cached = Cached::new(credential.kind.clone(), minted, obtained_at);
                let token = cached.to_token();
                *slot = Slot {
                    cached: Some(cached),
                    failure: None,
                };
                Ok(token)
            }
            Err(error) => {
                let now = self.clock.now();
                let until = now.checked_add(pause_of(&error)).unwrap_or(Timestamp::MAX);
                slot.failure = Some(Failure {
                    until,
                    error: error.clone(),
                });
                // The error that starts the pause already names the pause, as the next ones do:
                // a caller that retries waits exactly until a new mint is allowed.
                let error = with_rest_of_pause(&error, until, now);
                Self::cached_or(&slot, now, error, credential, true)
            }
        }
    }

    /// The cached token while it is valid for more than the keep margin, else `error`.
    fn cached_or(
        slot: &Slot,
        now: Timestamp,
        error: CredentialTokenError,
        credential: &CredentialRef,
        warn: bool,
    ) -> Result<CredentialToken, CredentialTokenError> {
        let kept = slot
            .cached
            .as_ref()
            .filter(|c| c.expires_at.duration_since(now) > KEEP_WHEN_RENEWAL_FAILS);
        let Some(cached) = kept else {
            return Err(error);
        };
        if warn {
            tracing::warn!(
                credential = %credential.name,
                error = %error,
                "renewing the GitHub App token failed, keeping the valid one"
            );
        }
        Ok(cached.to_token())
    }
}

impl Cached {
    fn new(kind: CredentialKind, minted: Minted, obtained_at: Timestamp) -> Self {
        Self {
            kind,
            token: minted.token,
            bot_login: minted.bot_login,
            obtained_at,
            expires_at: minted.expires_at,
        }
    }

    fn to_token(&self) -> CredentialToken {
        CredentialToken {
            value: self.token.clone(),
            expires_at: Some(self.expires_at),
            git_username: Some(GITHUB_APP_GIT_USERNAME),
            bot_login: Some(self.bot_login.clone()),
        }
    }
}

/// How long to pause after `error`: the forge's wait, else [`DEFAULT_PAUSE`].
fn pause_of(error: &CredentialTokenError) -> SignedDuration {
    match error {
        CredentialTokenError::Mint {
            retry: Some(retry), ..
        } => retry
            .retry_after_seconds()
            .map_or(DEFAULT_PAUSE, |s| SignedDuration::from_secs(i64::from(s))),
        _ => DEFAULT_PAUSE,
    }
}

/// `error` with the wait replaced by the rest of the pause, rounded up to whole seconds.
fn with_rest_of_pause(
    error: &CredentialTokenError,
    until: Timestamp,
    now: Timestamp,
) -> CredentialTokenError {
    let CredentialTokenError::Mint {
        credential,
        reason,
        retry: Some(retry),
    } = error
    else {
        return error.clone();
    };
    let rest = until.duration_since(now);
    let seconds = rest.as_secs() + i64::from(rest.subsec_nanos() > 0);
    let retry_after_seconds = Some(u32::try_from(seconds.max(1)).unwrap_or(u32::MAX));
    let retry = match retry {
        MintRetry::RateLimited { .. } => MintRetry::RateLimited {
            retry_after_seconds,
        },
        MintRetry::Unavailable { .. } => MintRetry::Unavailable {
            retry_after_seconds,
        },
    };
    CredentialTokenError::Mint {
        credential: credential.clone(),
        reason: reason.clone(),
        retry: Some(retry),
    }
}

/// The kind of `credential` is not one this implementation serves (`oauth` has its own).
fn not_handled(credential: &CredentialRef) -> CredentialTokenError {
    CredentialTokenError::Invalid {
        credential: credential.name.clone(),
        reason: format!(
            "kind `{}` is not served here",
            credential.kind.kind_name().as_str()
        ),
    }
}

#[async_trait]
impl CredentialTokens for HostCredentialTokens {
    async fn token(
        &self,
        credential: &CredentialRef,
    ) -> Result<CredentialToken, CredentialTokenError> {
        match &credential.kind {
            CredentialKind::Token { .. } => self.fixed(credential).await,
            CredentialKind::GitHubApp { .. } => self.github_app(credential).await,
            CredentialKind::OAuth { .. } => Err(not_handled(credential)),
        }
    }

    async fn reject(&self, credential: &CredentialRef, rejected: &SecretString) {
        if !matches!(credential.kind, CredentialKind::GitHubApp { .. }) {
            return;
        }
        let slot = self.slot(credential.id);
        let mut slot = slot.lock().await;
        let is_current = slot.cached.as_ref().is_some_and(|cached| {
            bool::from(
                cached
                    .token
                    .expose_secret()
                    .as_bytes()
                    .ct_eq(rejected.expose_secret().as_bytes()),
            )
        });
        if is_current {
            slot.cached = None;
        }
    }
}

#[cfg(test)]
mod no_secret_in_logs;
#[cfg(test)]
mod tests;
