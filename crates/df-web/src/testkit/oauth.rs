//! A scripted [`OAuthConnector`]: the exchange and the account step are `df-orchestrator`'s and
//! `df-plugins`', so the web tests script their answers and record their calls. The storage is the
//! real one (`df_db::catalog::store_connected`).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use df_core::config::DataKeyConfig;
use df_core::oauth_connect::{
    ConnectError, DiscoverRequest, Discovered, DiscoveryFailure, FirstTokenRequest,
    RegisterRequest, Registered,
};
use df_core::testing::FakeSecretStore;
use df_core::{CredentialRef, DefaultSecretStore, GeneratedSecrets};
use df_db::catalog::Actor;
use df_db::data_keys::DataKeys;
use df_db::oauth_clients::{self, Client};
use df_db::oauth_grants::TokenSet;
use jiff::{SignedDuration, Timestamp};
use secrecy::SecretString;
use sqlx::PgPool;
use uuid::Uuid;

use crate::oauth_connect::{AccountError, OAuthConnector};

/// What a code exchange received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExchangeCall {
    pub code: String,
    pub verifier: String,
    pub redirect_uri: String,
    /// The RFC 8707 resource of the client the exchange was for.
    pub resource: Option<String>,
}

struct Script {
    first_token: Result<TokenSet, ConnectError>,
    first_token_calls: Vec<FirstTokenRequest>,
    exchange: Result<TokenSet, ConnectError>,
    account: Result<String, AccountError>,
    /// A disconnect happens while the exchange runs.
    disconnect_during_exchange: bool,
    exchange_calls: Vec<ExchangeCall>,
    account_calls: Vec<String>,
    discover: Result<Discovered, DiscoveryFailure>,
    register: Result<Registered, DiscoveryFailure>,
    discover_calls: Vec<DiscoverRequest>,
    register_calls: Vec<RegisterRequest>,
}

/// See the module text. Cloning shares the script.
#[derive(Clone)]
pub(crate) struct FakeOAuthConnector {
    pool: PgPool,
    keys: Arc<DataKeys>,
    script: Arc<Mutex<Script>>,
}

fn tokens(access: &str) -> TokenSet {
    let now = Timestamp::now();
    TokenSet {
        access_token: SecretString::from(access),
        refresh_token: Some(SecretString::from("refresh-1")),
        obtained_at: now,
        expires_at: now + SignedDuration::from_hours(1),
        scopes: vec![],
    }
}

impl FakeOAuthConnector {
    pub(crate) fn new(pool: PgPool) -> Self {
        let keys = DataKeys::new(
            pool.clone(),
            DefaultSecretStore::for_tests(
                Arc::new(FakeSecretStore::new()),
                GeneratedSecrets::Kubernetes,
            ),
            DataKeyConfig::default(),
        );
        Self {
            pool,
            keys: Arc::new(keys),
            script: Arc::new(Mutex::new(Script {
                first_token: Ok(TokenSet {
                    refresh_token: None,
                    ..tokens("cc_access")
                }),
                first_token_calls: Vec::new(),
                exchange: Ok(tokens("gto_access")),
                account: Ok("df-bot".into()),
                disconnect_during_exchange: false,
                exchange_calls: Vec::new(),
                account_calls: Vec::new(),
                discover: Ok(Discovered {
                    resource: "https://mcp.example.com/mcp".into(),
                    issuer: "https://auth.example.com".into(),
                    authorization_endpoint: Some("https://auth.example.com/authorize".into()),
                    token_endpoint: "https://auth.example.com/token".into(),
                    registration_endpoint: Some("https://auth.example.com/register".into()),
                    scopes: vec![],
                }),
                register: Ok(Registered {
                    client_id: "registered-client".into(),
                    secret: None,
                }),
                discover_calls: Vec::new(),
                register_calls: Vec::new(),
            })),
        }
    }

    fn script(&self) -> std::sync::MutexGuard<'_, Script> {
        self.script.lock().unwrap()
    }

    pub(crate) fn exchange_answers(&self, answer: Result<TokenSet, ConnectError>) {
        self.script().exchange = answer;
    }

    pub(crate) fn account_answers(&self, answer: Result<String, AccountError>) {
        self.script().account = answer;
    }

    pub(crate) fn discover_answers(&self, answer: Result<Discovered, DiscoveryFailure>) {
        self.script().discover = answer;
    }

    pub(crate) fn register_answers(&self, answer: Result<Registered, DiscoveryFailure>) {
        self.script().register = answer;
    }

    pub(crate) fn first_token_answers(&self, answer: Result<TokenSet, ConnectError>) {
        self.script().first_token = answer;
    }

    pub(crate) fn discover_calls(&self) -> Vec<DiscoverRequest> {
        self.script().discover_calls.clone()
    }

    pub(crate) fn register_calls(&self) -> Vec<RegisterRequest> {
        self.script().register_calls.clone()
    }

    pub(crate) fn first_token_calls(&self) -> Vec<FirstTokenRequest> {
        self.script().first_token_calls.clone()
    }

    /// The next exchange disconnects the credential before it answers.
    pub(crate) fn disconnect_during_exchange(&self) {
        self.script().disconnect_during_exchange = true;
    }

    /// Connects `credential` as `account` without a request: starts and stores.
    pub(crate) async fn connect(&self, credential: Uuid, account: &str) {
        self.connect_as(credential, Some(account)).await;
    }

    /// Connects an MCP credential, which has no account.
    pub(crate) async fn connect_without_account(&self, credential: Uuid) {
        self.connect_as(credential, None).await;
    }

    async fn connect_as(&self, credential: Uuid, account: Option<&str>) {
        let client = oauth_clients::get_by_credential(&self.pool, credential)
            .await
            .unwrap()
            .expect("a client");
        let (_url, pending) = df_core::oauth_connect::start(
            &client.start_request(),
            &format!("https://factory.test/oauth/callback/{credential}"),
            true,
            Timestamp::now(),
        )
        .expect("start");
        let (principal, roles) = super::actor();
        let actor = Actor {
            principal: &principal,
            roles: &roles,
        };
        df_db::catalog::store_connected(
            &self.pool,
            &self.keys,
            actor,
            &pending,
            &tokens("gto_connected"),
            account,
        )
        .await
        .expect("store");
    }

    /// The data keys the fake connects with, for `WebState`.
    pub(crate) fn keys(&self) -> Arc<DataKeys> {
        self.keys.clone()
    }

    pub(crate) fn exchange_calls(&self) -> Vec<ExchangeCall> {
        self.script().exchange_calls.clone()
    }

    pub(crate) fn account_calls(&self) -> Vec<String> {
        self.script().account_calls.clone()
    }
}

#[async_trait]
impl OAuthConnector for FakeOAuthConnector {
    async fn exchange(
        &self,
        client: &Client,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenSet, ConnectError> {
        let disconnect = {
            let mut script = self.script();
            script.exchange_calls.push(ExchangeCall {
                code: code.into(),
                verifier: verifier.into(),
                redirect_uri: redirect_uri.into(),
                resource: client.resource.clone(),
            });
            std::mem::take(&mut script.disconnect_during_exchange)
        };
        if disconnect {
            let mut conn = self.pool.acquire().await.unwrap();
            oauth_clients::forget_grants(&mut conn, client.id)
                .await
                .unwrap();
        }
        self.script().exchange.clone()
    }

    async fn account(
        &self,
        _client: &Client,
        _credential: &CredentialRef,
        access_token: SecretString,
    ) -> Result<String, AccountError> {
        use secrecy::ExposeSecret;
        let mut script = self.script();
        script
            .account_calls
            .push(access_token.expose_secret().to_owned());
        script.account.clone()
    }

    async fn discover(&self, request: &DiscoverRequest) -> Result<Discovered, DiscoveryFailure> {
        let mut script = self.script();
        script.discover_calls.push(request.clone());
        // "Scopes entered" win over the server's.
        script.discover.clone().map(|mut discovered| {
            if !request.scopes.is_empty() {
                discovered.scopes.clone_from(&request.scopes);
            }
            discovered
        })
    }

    async fn register(&self, request: &RegisterRequest) -> Result<Registered, DiscoveryFailure> {
        let mut script = self.script();
        script.register_calls.push(request.clone());
        script.register.clone()
    }

    async fn client_credentials_token(
        &self,
        request: &FirstTokenRequest,
    ) -> Result<TokenSet, ConnectError> {
        let mut script = self.script();
        script.first_token_calls.push(request.clone());
        script.first_token.clone()
    }
}
