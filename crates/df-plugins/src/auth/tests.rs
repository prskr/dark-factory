//! The token cache of [`HostCredentialTokens`]: a test clock, a counting fake minter and a fake
//! secret store (`specs/credential-tokens`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use df_core::testing::FakeSecretStore;
use df_core::{ApiUrl, SecretRef};

use super::*;

struct TestClock(Mutex<Timestamp>);

impl TestClock {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(
            Timestamp::from_second(1_800_000_000).unwrap(),
        )))
    }

    fn advance(&self, by: SignedDuration) {
        let mut now = self.0.lock().unwrap();
        *now = now.checked_add(by).unwrap();
    }
}

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

/// Counts mints and answers from a queue (the last answer repeats); a minted token is
/// `token-<n>`, valid for one hour from the test clock.
struct FakeMinter {
    clock: Arc<TestClock>,
    mints: AtomicUsize,
    /// Errors the next mints return, before they succeed again.
    failures: Mutex<VecDeque<CredentialTokenError>>,
    /// A gated minter starts a mint only for a permit.
    delay: Option<tokio::sync::Semaphore>,
}

impl FakeMinter {
    fn new(clock: &Arc<TestClock>) -> Arc<Self> {
        Self::build(clock, None)
    }

    fn gated(clock: &Arc<TestClock>) -> Arc<Self> {
        Self::build(clock, Some(tokio::sync::Semaphore::new(0)))
    }

    fn build(clock: &Arc<TestClock>, delay: Option<tokio::sync::Semaphore>) -> Arc<Self> {
        Arc::new(Self {
            clock: clock.clone(),
            mints: AtomicUsize::new(0),
            failures: Mutex::new(VecDeque::new()),
            delay,
        })
    }

    fn mints(&self) -> usize {
        self.mints.load(Ordering::SeqCst)
    }

    fn fail_next(&self, error: CredentialTokenError) {
        self.failures.lock().unwrap().push_back(error);
    }
}

#[async_trait]
impl Mint for FakeMinter {
    async fn mint(&self, _credential: &CredentialRef) -> Result<Minted, CredentialTokenError> {
        if let Some(delay) = &self.delay {
            delay.acquire().await.unwrap().forget();
        }
        let n = self.mints.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(error) = self.failures.lock().unwrap().pop_front() {
            return Err(error);
        }
        Ok(Minted {
            token: SecretString::from(format!("token-{n}")),
            expires_at: self.clock.now() + SignedDuration::from_mins(60),
            bot_login: "dark-factory-acme[bot]".into(),
        })
    }
}

fn mint_failure(retry: Option<MintRetry>) -> CredentialTokenError {
    CredentialTokenError::Mint {
        credential: "gh-app".into(),
        reason: "HTTP 503: GitHub is unavailable".into(),
        retry,
    }
}

fn unavailable() -> CredentialTokenError {
    mint_failure(Some(MintRetry::Unavailable {
        retry_after_seconds: None,
    }))
}

fn github_app(installation_id: u64) -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: "gh-app".into(),
        kind: CredentialKind::GitHubApp {
            secret_ref: SecretRef::parse("k8s://gh-app/private-key").unwrap(),
            app_id: 12345,
            installation_id,
            api_url: ApiUrl::parse("https://api.github.com").unwrap(),
        },
    }
}

fn token_credential() -> CredentialRef {
    CredentialRef {
        id: CredentialRefId::new(),
        name: "forge".into(),
        kind: CredentialKind::Token {
            secret_ref: SecretRef::parse("k8s://forge/token").unwrap(),
        },
    }
}

struct Fixture {
    clock: Arc<TestClock>,
    minter: Arc<FakeMinter>,
    secrets: FakeSecretStore,
    tokens: HostCredentialTokens,
}

impl Fixture {
    fn new() -> Self {
        let clock = TestClock::new();
        let minter = FakeMinter::new(&clock);
        Self::with(clock, minter)
    }

    fn with(clock: Arc<TestClock>, minter: Arc<FakeMinter>) -> Self {
        let secrets = FakeSecretStore::new();
        let tokens = HostCredentialTokens::with_parts(
            Arc::new(secrets.clone()),
            minter.clone(),
            clock.clone(),
        );
        Self {
            clock,
            minter,
            secrets,
            tokens,
        }
    }

    async fn value(&self, credential: &CredentialRef) -> String {
        self.tokens
            .token(credential)
            .await
            .unwrap()
            .value
            .expose_secret()
            .to_owned()
    }
}

fn minutes(n: i64) -> SignedDuration {
    SignedDuration::from_mins(n)
}

#[tokio::test]
async fn fixed_token_is_read_from_the_secret_store_at_each_call() {
    let f = Fixture::new();
    let credential = token_credential();
    f.secrets.insert(credential.secret_ref().unwrap(), "first");
    assert_eq!(f.value(&credential).await, "first");
    f.secrets.insert(credential.secret_ref().unwrap(), "second");
    assert_eq!(f.value(&credential).await, "second");

    let token = f.tokens.token(&credential).await.unwrap();
    assert!(
        token.expires_at.is_none() && token.git_username.is_none() && token.bot_login.is_none()
    );
    assert_eq!(f.minter.mints(), 0);
}

#[tokio::test]
async fn github_app_token_carries_expiry_git_user_and_bot_login() {
    let f = Fixture::new();
    let token = f.tokens.token(&github_app(678)).await.unwrap();
    assert_eq!(token.git_username, Some("x-access-token"));
    assert_eq!(token.bot_login.as_deref(), Some("dark-factory-acme[bot]"));
    assert_eq!(token.expires_at, Some(f.clock.now() + minutes(60)));
}

#[tokio::test]
async fn token_is_reused_5_minutes_later_without_a_second_mint() {
    let f = Fixture::new();
    let credential = github_app(678);
    let first = f.value(&credential).await;
    f.clock.advance(minutes(5));
    assert_eq!(f.value(&credential).await, first);
    assert_eq!(f.minter.mints(), 1);
}

#[tokio::test]
async fn token_with_8_minutes_left_is_renewed() {
    let f = Fixture::new();
    let credential = github_app(678);
    let first = f.value(&credential).await;
    f.clock.advance(minutes(52));
    let second = f.value(&credential).await;
    assert_ne!(first, second);
    assert_eq!(f.minter.mints(), 2);
}

#[tokio::test]
async fn parallel_calls_wait_for_one_mint() {
    let clock = TestClock::new();
    let minter = FakeMinter::gated(&clock);
    let f = Fixture::with(clock, minter.clone());
    let credential = github_app(678);

    let calls = futures::future::join3(f.value(&credential), f.value(&credential), async {
        tokio::task::yield_now().await;
        minter.delay.as_ref().unwrap().add_permits(1);
        f.value(&credential).await
    });
    let (a, b, c) = calls.await;
    assert_eq!(
        (a.as_str(), b.as_str(), c.as_str()),
        ("token-1", "token-1", "token-1")
    );
    assert_eq!(minter.mints(), 1);
}

#[tokio::test]
async fn slow_mint_of_one_credential_does_not_delay_another() {
    let clock = TestClock::new();
    let minter = FakeMinter::gated(&clock);
    let f = Fixture::with(clock, minter.clone());
    let (slow, other) = (github_app(1), token_credential());
    f.secrets.insert(other.secret_ref().unwrap(), "fixed");

    let stuck = f.tokens.token(&slow);
    tokio::pin!(stuck);
    assert!(futures::poll!(stuck.as_mut()).is_pending());
    assert_eq!(f.value(&other).await, "fixed");
    minter.delay.as_ref().unwrap().add_permits(1);
    assert!(stuck.await.is_ok());
}

#[tokio::test]
async fn a_new_instance_mints_again() {
    let f = Fixture::new();
    let credential = github_app(678);
    f.value(&credential).await;
    let restarted = Fixture::with(f.clock.clone(), f.minter.clone());
    restarted.value(&credential).await;
    assert_eq!(f.minter.mints(), 2);
}

#[tokio::test]
async fn two_rejections_of_one_token_cause_one_mint() {
    let f = Fixture::new();
    let credential = github_app(678);
    let rejected = f.tokens.token(&credential).await.unwrap().value;

    f.tokens.reject(&credential, &rejected).await;
    f.tokens.reject(&credential, &rejected).await;
    let (a, b) = (f.value(&credential).await, f.value(&credential).await);

    assert_eq!((a.as_str(), b.as_str()), ("token-2", "token-2"));
    assert_eq!(f.minter.mints(), 2);
}

#[tokio::test]
async fn rejecting_an_already_replaced_token_keeps_the_current_one() {
    let f = Fixture::new();
    let credential = github_app(678);
    let old = f.tokens.token(&credential).await.unwrap().value;
    f.tokens.reject(&credential, &old).await;
    assert_eq!(f.value(&credential).await, "token-2");

    f.tokens.reject(&credential, &old).await;
    assert_eq!(f.value(&credential).await, "token-2");
    assert_eq!(f.minter.mints(), 2);
}

#[tokio::test]
async fn changed_installation_id_mints_a_new_token() {
    let f = Fixture::new();
    let mut credential = github_app(678);
    f.value(&credential).await;
    credential.kind = github_app(679).kind;
    assert_eq!(f.value(&credential).await, "token-2");
}

#[tokio::test]
async fn outage_pauses_the_credential_for_5_seconds_and_names_the_rest() {
    let f = Fixture::new();
    let credential = github_app(678);
    f.minter.fail_next(unavailable());
    f.tokens.token(&credential).await.unwrap_err();

    for _ in 0..10 {
        f.clock.advance(SignedDuration::from_millis(400));
        let error = f.tokens.token(&credential).await.unwrap_err();
        assert!(
            matches!(error, CredentialTokenError::Mint { retry: Some(MintRetry::Unavailable { retry_after_seconds: Some(s) }), .. } if (1..=5).contains(&s)),
            "{error:?}"
        );
    }
    assert_eq!(f.minter.mints(), 1);
    f.clock.advance(SignedDuration::from_secs(2));
    assert_eq!(f.value(&credential).await, "token-2");
}

#[tokio::test]
async fn the_error_that_starts_a_pause_already_names_the_default_wait() {
    let f = Fixture::new();
    let credential = github_app(678);
    f.minter.fail_next(unavailable());

    let error = f.tokens.token(&credential).await.unwrap_err();

    assert!(
        matches!(
            error,
            CredentialTokenError::Mint {
                retry: Some(MintRetry::Unavailable {
                    retry_after_seconds: Some(5)
                }),
                ..
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn pause_follows_the_wait_of_the_forge() {
    let f = Fixture::new();
    let credential = github_app(678);
    f.minter
        .fail_next(mint_failure(Some(MintRetry::RateLimited {
            retry_after_seconds: Some(20),
        })));
    f.tokens.token(&credential).await.unwrap_err();

    f.clock.advance(SignedDuration::from_secs(10));
    let error = f.tokens.token(&credential).await.unwrap_err();
    assert!(
        matches!(
            error,
            CredentialTokenError::Mint {
                retry: Some(MintRetry::RateLimited {
                    retry_after_seconds: Some(10)
                }),
                ..
            }
        ),
        "{error:?}"
    );
    f.clock.advance(SignedDuration::from_secs(10));
    assert!(f.tokens.token(&credential).await.is_ok());
    assert_eq!(f.minter.mints(), 2);
}

#[tokio::test]
async fn failed_renewal_keeps_a_token_valid_for_9_minutes_and_logs_a_warning() {
    let (captured, _guard) = df_telemetry::testing::capture("warn");
    let f = Fixture::new();
    let credential = github_app(678);
    let first = f.value(&credential).await;
    f.clock.advance(minutes(51));
    f.minter
        .fail_next(mint_failure(Some(MintRetry::Unavailable {
            retry_after_seconds: None,
        })));

    assert_eq!(f.value(&credential).await, first);
    let log = captured.text();
    assert!(log.contains("gh-app") && log.contains("WARN"), "{log}");
}

#[tokio::test]
async fn failed_renewal_near_expiry_returns_the_mint_error() {
    let f = Fixture::new();
    let credential = github_app(678);
    f.value(&credential).await;
    f.clock.advance(minutes(59));
    f.minter.fail_next(unavailable());

    let error = f.tokens.token(&credential).await.unwrap_err();
    assert!(
        matches!(error, CredentialTokenError::Mint { .. }),
        "{error:?}"
    );
}
