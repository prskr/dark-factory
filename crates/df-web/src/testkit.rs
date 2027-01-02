//! Test support: an app on a test database, a mock OIDC provider and request helpers.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, Response, header};
use df_core::AuthConfig;
use df_core::PluginConfig;
use df_core::config::HostRoute;
use df_core::public_address::ProjectTargets;
use df_core::routing::{ForgeRoutes, RoutingTable};
use http_body_util::BodyExt;
use openidconnect::core::{
    CoreGenderClaim, CoreJsonWebKeySet, CoreJweContentEncryptionAlgorithm, CoreJwsSigningAlgorithm,
    CoreRsaPrivateSigningKey,
};
use openidconnect::{AdditionalClaims, IdToken, IdTokenClaims, JsonWebKeyId, PrivateSigningKey};
use rsa::pkcs1::EncodeRsaPrivateKey;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request as MockRequest, Respond, ResponseTemplate};

use crate::auth::{Clock, OidcClient, SystemClock};
use crate::webhooks::{WebhookReceiver, WebhookRejection, WebhookSetup};
use crate::{WebState, router};

mod classes;
pub(crate) mod html;
mod oauth;
mod sse;
pub(crate) use classes::{forbidden_class, forbidden_classes, selector_classes};
pub(crate) use oauth::FakeOAuthConnector;
pub(crate) use sse::SseReader;

pub(crate) const CLIENT_ID: &str = "dark-factory";

/// Signing key of every mock provider, as PKCS#1 PEM. Generated once per test process: a 2048-bit
/// key takes seconds in an unoptimized build, and most tests start a provider.
static SIGNING_KEY_PEM: LazyLock<String> = LazyLock::new(|| {
    let key = rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap();
    key.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
        .unwrap()
        .to_string()
});

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RolesClaim {
    roles: Vec<String>,
}
impl AdditionalClaims for RolesClaim {}

type TestIdToken = IdToken<
    RolesClaim,
    CoreGenderClaim,
    CoreJweContentEncryptionAlgorithm,
    CoreJwsSigningAlgorithm,
>;
type TestClaims = IdTokenClaims<RolesClaim, CoreGenderClaim>;

/// What the mock provider answers with; tests change it between requests.
#[derive(Debug, Clone)]
pub(crate) struct IdpState {
    pub nonce: Option<String>,
    pub roles: Vec<String>,
    pub refresh_fails: bool,
    pub code_verifier: Option<String>,
    /// Like Keycloak's "Revoke Refresh Token": every refresh token works once.
    pub rotate_refresh_tokens: bool,
    pub used_refresh_tokens: Vec<String>,
    pub refresh_calls: usize,
    /// Latency of the token endpoint, so that concurrent requests overlap.
    pub token_delay: std::time::Duration,
}

pub(crate) struct Idp {
    pub server: MockServer,
    pub state: Arc<Mutex<IdpState>>,
}

struct TokenResponder {
    issuer: String,
    key: CoreRsaPrivateSigningKey,
    state: Arc<Mutex<IdpState>>,
}

impl TokenResponder {
    fn id_token(&self, nonce: Option<String>, roles: Vec<String>) -> String {
        // Built from JSON: `IdTokenClaims::new` takes `chrono` times, a dependency this crate
        // does not declare (it only comes in through `openidconnect`).
        let now = jiff::Timestamp::now().as_second();
        let mut claims = serde_json::json!({
            "iss": self.issuer,
            "aud": [CLIENT_ID],
            "exp": now + 3600,
            "iat": now,
            "sub": "sub-1",
            "name": "Peter Test",
            "roles": roles,
        });
        if let Some(nonce) = nonce {
            claims["nonce"] = nonce.into();
        }
        let claims: TestClaims = serde_json::from_value(claims).unwrap();
        TestIdToken::new(
            claims,
            &self.key,
            CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            None,
            None,
        )
        .unwrap()
        .to_string()
    }
}

impl Respond for TokenResponder {
    fn respond(&self, request: &MockRequest) -> ResponseTemplate {
        let form: Vec<(String, String)> = url::form_urlencoded::parse(&request.body)
            .into_owned()
            .collect();
        let field = |name: &str| form.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let mut state = self.state.lock().unwrap();
        let (id_token, refresh) = match field("grant_type").as_deref() {
            Some("authorization_code") if field("code").as_deref() == Some("good-code") => {
                state.code_verifier = field("code_verifier");
                (
                    self.id_token(state.nonce.clone(), state.roles.clone()),
                    "refresh-1".to_string(),
                )
            }
            Some("refresh_token") if !state.refresh_fails => {
                state.refresh_calls += 1;
                let presented = field("refresh_token").unwrap_or_default();
                if state.rotate_refresh_tokens && state.used_refresh_tokens.contains(&presented) {
                    return ResponseTemplate::new(400)
                        .set_body_json(serde_json::json!({"error": "invalid_grant"}));
                }
                state.used_refresh_tokens.push(presented);
                let refresh = format!("refresh-{}", state.refresh_calls + 1);
                (self.id_token(None, state.roles.clone()), refresh)
            }
            _ => {
                return ResponseTemplate::new(400)
                    .set_body_json(serde_json::json!({"error": "invalid_grant"}));
            }
        };
        ResponseTemplate::new(200)
            .set_delay(state.token_delay)
            .set_body_json(serde_json::json!({
                "access_token": "access",
                "token_type": "Bearer",
                "expires_in": 300,
                "refresh_token": refresh,
                "id_token": id_token,
            }))
    }
}

impl Idp {
    pub(crate) async fn start() -> Self {
        let server = MockServer::start().await;
        let issuer = server.uri();
        let key = CoreRsaPrivateSigningKey::from_pem(
            &SIGNING_KEY_PEM,
            Some(JsonWebKeyId::new("k1".into())),
        )
        .unwrap();
        let jwks = CoreJsonWebKeySet::new(vec![key.as_verification_key()]);
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": issuer,
                "authorization_endpoint": format!("{issuer}/auth"),
                "token_endpoint": format!("{issuer}/token"),
                "jwks_uri": format!("{issuer}/jwks"),
                "end_session_endpoint": format!("{issuer}/logout"),
                "response_types_supported": ["code"],
                "subject_types_supported": ["public"],
                "id_token_signing_alg_values_supported": ["RS256"],
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/jwks"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::to_value(&jwks).unwrap()),
            )
            .mount(&server)
            .await;
        let state = Arc::new(Mutex::new(IdpState {
            nonce: None,
            roles: vec!["board-member".into()],
            refresh_fails: false,
            code_verifier: None,
            rotate_refresh_tokens: false,
            used_refresh_tokens: Vec::new(),
            refresh_calls: 0,
            token_delay: std::time::Duration::ZERO,
        }));
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(TokenResponder {
                issuer,
                key,
                state: state.clone(),
            })
            .mount(&server)
            .await;
        Self { server, state }
    }

    pub(crate) fn set(&self, f: impl FnOnce(&mut IdpState)) {
        f(&mut self.state.lock().unwrap());
    }
}

pub(crate) struct TestApp {
    pub router: Router,
    pub pool: PgPool,
    pub idp: Idp,
    /// The forge the handlers call; records the calls.
    pub forge: df_core::testing::FakeForgeClient,
    /// The sandbox provider the handlers call; records the calls.
    pub provider: df_core::testing::FakeSandboxProvider,
    /// The Secrets of the persona signing keys.
    pub secrets: df_core::testing::FakeSecretStore,
    /// The clock of the auth middleware; follows the system clock until a test freezes it.
    pub clock: Arc<TestClock>,
    /// The connect protocol the handlers call; scripted and recording.
    pub oauth: FakeOAuthConnector,
    /// The model call of the factory minion; answers "Generated text" until a test scripts it.
    pub minion_call: Arc<df_minion::FakeModelCall>,
    /// The export permits of the app, to assert an export released its slot.
    pub export_permits: Arc<tokio::sync::Semaphore>,
    /// The running exports of the app, to drive the shutdown wait of a test.
    pub export_tasks: crate::task_export::ExportTasks,
    _dir: tempfile::TempDir,
}

/// A [`Clock`] that follows the system clock until [`TestClock::freeze`].
#[derive(Debug, Default)]
pub(crate) struct TestClock {
    frozen: Mutex<Option<i64>>,
    /// Seconds the clock runs ahead of the system clock ([`TestClock::advance`]).
    ahead: Mutex<i64>,
}

impl TestClock {
    /// Stops the clock at the current system time.
    pub(crate) fn freeze(&self) {
        *self.frozen.lock().unwrap() = Some(SystemClock.now_unix());
    }

    /// Moves the clock `seconds` ahead.
    pub(crate) fn advance(&self, seconds: i64) {
        *self.ahead.lock().unwrap() += seconds;
    }
}

impl Clock for TestClock {
    fn now_unix(&self) -> i64 {
        self.frozen
            .lock()
            .unwrap()
            .unwrap_or_else(|| SystemClock.now_unix())
            + *self.ahead.lock().unwrap()
    }
}

/// Routes of the plugins `(name, hosts)`, an entry without hosts being the default; `loaded` are
/// the plugins that loaded.
pub(crate) fn forge_routes(plugins: &[(&str, &[&str])], loaded: &[&str]) -> ForgeRoutes {
    let configs = plugins
        .iter()
        .map(|(name, hosts)| {
            let mut config = PluginConfig::new(format!("/plugins/{name}.wasm"));
            config.hosts = hosts
                .iter()
                .map(|host| HostRoute::Host((*host).to_string()))
                .collect();
            ((*name).to_string(), config)
        })
        .collect();
    let table = RoutingTable::from_plugins(&configs).unwrap();
    ForgeRoutes::new(table, loaded.iter().map(|name| (*name).to_string()))
}

/// Routes with the loaded `plugin` claiming `host`, whose API lives at `api_url`.
pub(crate) fn forge_with_api(plugin: &str, host: &str, api_url: &str) -> ForgeRoutes {
    let mut config = PluginConfig::new(format!("/plugins/{plugin}.wasm"));
    config.hosts = vec![HostRoute::WithApiUrl(df_core::config::HostWithApiUrl {
        host: host.into(),
        api_url: api_url.into(),
    })];
    let table =
        RoutingTable::from_plugins(&BTreeMap::from([(plugin.to_string(), config)])).unwrap();
    ForgeRoutes::new(table, [plugin.to_string()])
}

/// Routes with the loaded plugin `github` claiming github.com (API `https://api.github.com`) and
/// the loaded plugin `forgejo` claiming codeberg.org (API `https://codeberg.org`).
pub(crate) fn github_and_forgejo_forges() -> ForgeRoutes {
    let claim = |host: &str, api_url: &str| {
        let mut config = PluginConfig::new("/plugins/p.wasm");
        config.hosts = vec![HostRoute::WithApiUrl(df_core::config::HostWithApiUrl {
            host: host.into(),
            api_url: api_url.into(),
        })];
        config
    };
    let table = RoutingTable::from_plugins(&BTreeMap::from([
        (
            "github".to_string(),
            claim("github.com", "https://api.github.com"),
        ),
        (
            "forgejo".to_string(),
            claim("codeberg.org", "https://codeberg.org"),
        ),
    ]))
    .unwrap();
    ForgeRoutes::new(table, ["github".to_string(), "forgejo".to_string()])
}

/// Routes with `plugin` as the loaded default plugin: it serves every HTTPS repository.
pub(crate) fn default_forge(plugin: &str) -> ForgeRoutes {
    forge_routes(&[(plugin, &[])], &[plugin])
}

/// The webhook endpoints of the plugins by name: how far each is set up and its secret.
#[derive(Debug, Clone, Default)]
pub(crate) struct FakeWebhooks(BTreeMap<String, (WebhookSetup, Option<String>)>);

impl FakeWebhooks {
    /// `plugin` accepts deliveries signed with `secret`.
    pub(crate) fn ready(plugin: &str, secret: &str) -> Self {
        Self::with(plugin, WebhookSetup::Ready, Some(secret))
    }

    pub(crate) fn with(plugin: &str, setup: WebhookSetup, secret: Option<&str>) -> Self {
        Self(BTreeMap::from([(
            plugin.to_string(),
            (setup, secret.map(str::to_string)),
        )]))
    }
}

#[async_trait::async_trait]
impl WebhookReceiver for FakeWebhooks {
    fn is_loaded(&self, plugin: &str) -> bool {
        self.0.contains_key(plugin)
    }

    fn setup(&self, plugin: &str) -> WebhookSetup {
        self.0
            .get(plugin)
            .map_or(WebhookSetup::NotLoaded, |(setup, _)| *setup)
    }

    fn secret(&self, plugin: &str) -> Option<SecretString> {
        self.0
            .get(plugin)
            .and_then(|(_, secret)| secret.clone())
            .map(SecretString::from)
    }

    async fn receive(
        &self,
        _plugin: &str,
        _headers: &[(String, String)],
        _body: &[u8],
    ) -> Result<(), WebhookRejection> {
        Ok(())
    }
}

/// The webhook secret of `forgejo` in the default test app.
pub(crate) const WEBHOOK_SECRET: &str = "whsec-test-0123456789";

/// Settings of an app that most tests leave at their default.
pub(crate) struct Extras {
    /// `publicUrl`; `None` is an instance without one.
    pub public_url: Option<String>,
    pub webhooks: FakeWebhooks,
    /// The `whpk_` key of lifecycle events; `None` is an instance with the feature off.
    pub lifecycle_public_key: Option<Arc<str>>,
    pub project_targets: ProjectTargets,
    /// A secret store plugin serves `bao` next to the Kubernetes store.
    pub plugin_store: bool,
    /// `secretStore.generatedPrefix`, for the plugin store.
    pub generated_prefix: Option<&'static str>,
    /// `sandbox.defaultImage` and `imageBuild`.
    pub images: crate::ImageSources,
    /// The database of another app: a second replica of the same instance.
    pub pool: Option<PgPool>,
    /// The timing of an export; `None` is the production timing.
    pub export_timing: Option<crate::task_export::ExportTiming>,
}

impl Default for Extras {
    fn default() -> Self {
        Self {
            public_url: Some("https://factory.test".into()),
            webhooks: FakeWebhooks::ready("forgejo", WEBHOOK_SECRET),
            lifecycle_public_key: None,
            project_targets: ProjectTargets::default(),
            plugin_store: false,
            generated_prefix: None,
            images: crate::ImageSources::default(),
            pool: None,
            export_timing: None,
        }
    }
}

impl TestApp {
    /// An app with the given `publicUrl`; the OIDC redirect URI and the session cookie follow it.
    pub(crate) async fn with_public_url(public_url: &str) -> Self {
        Self::build(
            default_forge("forgejo"),
            None,
            None,
            false,
            false,
            Extras {
                public_url: Some(public_url.into()),
                ..Extras::default()
            },
        )
        .await
    }

    /// An app whose webhook endpoints are `webhooks`, on an instance with `public_url` (or none)
    /// and the plugins of `forges`.
    pub(crate) async fn with_webhooks(
        forges: ForgeRoutes,
        public_url: Option<&str>,
        webhooks: FakeWebhooks,
    ) -> Self {
        Self::build(
            forges,
            None,
            None,
            false,
            false,
            Extras {
                public_url: public_url.map(str::to_string),
                webhooks,
                ..Extras::default()
            },
        )
        .await
    }

    pub(crate) async fn new() -> Self {
        Self::with_forges(default_forge("forgejo")).await
    }

    /// A second replica of the instance of `other`: the same database and sessions, its own
    /// notification listeners.
    pub(crate) async fn replica_of(other: &Self) -> Self {
        Self::build(
            default_forge("forgejo"),
            None,
            None,
            false,
            false,
            Extras {
                pool: Some(other.pool.clone()),
                ..Extras::default()
            },
        )
        .await
    }

    pub(crate) async fn with_forges(forges: ForgeRoutes) -> Self {
        Self::with_egress(forges, None, None).await
    }

    pub(crate) async fn with_egress(
        forges: ForgeRoutes,
        flows: Option<Arc<dyn crate::egress::FlowSource>>,
        services: Option<Arc<dyn crate::egress::ServiceLookup>>,
    ) -> Self {
        Self::build(forges, flows, services, false, false, Extras::default()).await
    }

    /// An app of a development build started with `--unrestricted-project-subscriptions`.
    pub(crate) async fn with_unrestricted_project_targets() -> Self {
        Self::build(
            default_forge("forgejo"),
            None,
            None,
            false,
            false,
            Extras {
                project_targets: ProjectTargets::Unrestricted,
                ..Extras::default()
            },
        )
        .await
    }

    /// An app with lifecycle events on: the settings show `public_key`.
    pub(crate) async fn with_public_key(public_key: &str) -> Self {
        Self::build(
            default_forge("forgejo"),
            None,
            None,
            false,
            false,
            Extras {
                lifecycle_public_key: Some(public_key.into()),
                ..Extras::default()
            },
        )
        .await
    }

    /// An app of an instance with `network.allowPlainHttp` on: the routing table and the project
    /// form accept `http://` repository URLs.
    pub(crate) async fn with_plain_http() -> Self {
        let configs = BTreeMap::from([(
            "forgejo".to_string(),
            PluginConfig::new("/plugins/forgejo.wasm"),
        )]);
        let table = RoutingTable::from_plugins_allowing_plain_http(&configs).unwrap();
        let forges = ForgeRoutes::new(table, ["forgejo".to_string()]);
        Self::build(forges, None, None, false, true, Extras::default()).await
    }

    /// An app of an instance that offers the given project image sources.
    pub(crate) async fn with_images(images: crate::ImageSources) -> Self {
        Self::build(
            default_forge("forgejo"),
            None,
            None,
            false,
            false,
            Extras {
                images,
                ..Extras::default()
            },
        )
        .await
    }

    /// An app whose instance has a secret store plugin serving `bao` next to the Kubernetes store;
    /// `generated_prefix` is `secretStore.generatedPrefix`.
    pub(crate) async fn with_secret_store_plugin(generated_prefix: Option<&'static str>) -> Self {
        Self::build(
            default_forge("forgejo"),
            None,
            None,
            false,
            false,
            Extras {
                plugin_store: true,
                generated_prefix,
                ..Extras::default()
            },
        )
        .await
    }

    /// An app that shows the hidden transcript blocks (`web.showHiddenBlocks`).
    pub(crate) async fn with_hidden_blocks() -> Self {
        Self::build(
            default_forge("forgejo"),
            None,
            None,
            true,
            false,
            Extras::default(),
        )
        .await
    }

    pub(crate) async fn build(
        forges: ForgeRoutes,
        flows: Option<Arc<dyn crate::egress::FlowSource>>,
        services: Option<Arc<dyn crate::egress::ServiceLookup>>,
        show_hidden_blocks: bool,
        allow_plain_http: bool,
        extras: Extras,
    ) -> Self {
        let pool = match extras.pool.clone() {
            Some(pool) => pool,
            None => df_test_postgres::migrated_pool(&df_db::MIGRATOR).await,
        };
        let idp = Idp::start().await;
        let dir = tempfile::tempdir().unwrap();
        let secret_file = dir.path().join("secret");
        std::fs::write(&secret_file, "s3cret\n").unwrap();
        let cfg = AuthConfig {
            issuer_url: idp.server.uri(),
            client_id: CLIENT_ID.into(),
            client_secret_file: secret_file,
            roles_claim: "roles".into(),
            extra_scopes: Vec::new(),
        };
        let public_url = extras.public_url.clone();
        let forge = df_core::testing::FakeForgeClient::new();
        let provider = df_core::testing::FakeSandboxProvider::new();
        let secrets = df_core::testing::FakeSecretStore::new();
        let bao = df_core::testing::FakeSecretStore::new();
        let mut secret_router = df_core::SecretStoreRouter::new(Arc::new(secrets.clone()));
        let prefix = extras
            .generated_prefix
            .map(|p| df_core::SecretRef::parse(p).unwrap());
        if extras.plugin_store {
            secret_router = secret_router.with_store("bao", Arc::new(bao));
        }
        let stores = df_core::SecretStores::new(
            secret_router,
            std::time::Duration::ZERO,
            df_core::GeneratedSecrets::from_config(prefix.as_ref()).unwrap(),
        );
        let clock = Arc::new(TestClock::default());
        let oauth = FakeOAuthConnector::new(pool.clone());
        let minion_call = Arc::new(df_minion::FakeModelCall::text("Generated text"));
        let export_permits = crate::task_export::export_permits();
        let export_tasks = crate::task_export::ExportTasks::default();
        let state = WebState {
            image_sources: extras.images.clone(),
            minion: Arc::new(df_minion::Minion::new(
                minion_call.clone(),
                pool.clone(),
                df_minion::Metrics::default(),
            )),
            clock: clock.clone(),
            forge: Arc::new(forge.clone()),
            provider: Arc::new(provider.clone()),
            notifier: Arc::new(df_db::Notifier::start(&pool).await.unwrap()),
            oidc: Arc::new(
                OidcClient::new(
                    &cfg,
                    public_url.as_deref().unwrap_or("https://factory.test"),
                )
                .unwrap(),
            ),
            pool: pool.clone(),
            forges,
            flows,
            services,
            show_hidden_blocks,
            // The chart's `sandbox.sidecarDefaultResources`.
            sidecar_defaults: serde_json::from_value(serde_json::json!({
                "requests": { "cpu": "100m", "memory": "128Mi" },
                "limits": { "cpu": "1", "memory": "1Gi" },
            }))
            .unwrap(),
            code_theme: crate::markdown::CodeTheme::default(),
            allow_plain_http,
            max_auto_resumes: 3,
            approval_types: Self::approval_types(),
            version: "2026.11.0".into(),
            events: df_db::lifecycle_events::EventSinks::default(),
            lifecycle_public_key: extras.lifecycle_public_key,
            project_targets: extras.project_targets,
            public_url: public_url.as_deref().map(|u| url::Url::parse(u).unwrap()),
            webhooks: Arc::new(extras.webhooks),
            secrets: stores,
            oauth: Arc::new(oauth.clone()),
            data_keys: oauth.keys(),
            export_permits: export_permits.clone(),
            export_timing: extras.export_timing.unwrap_or_default(),
            export_tasks: export_tasks.clone(),
        };
        Self {
            oauth,
            minion_call,
            router: router(state),
            pool,
            idp,
            forge,
            provider,
            secrets,
            clock,
            export_permits,
            export_tasks,
            _dir: dir,
        }
    }

    /// The approval types the app was built with.
    pub(crate) fn approval_types() -> df_db::requests::ApprovalTypes {
        df_db::requests::ApprovalTypes::default()
            .with(Arc::new(FakeApproval))
            .with(Arc::new(df_db::network_access::NetworkAccess))
            .with(Arc::new(df_db::create_issue::CreateIssue))
    }

    /// A logged-in `board-member` session: the `Cookie` header value.
    pub(crate) async fn login(&self) -> String {
        crate::auth::testing::seed_session(&self.pool, &["board-member"], 3600, Some("refresh-0"))
            .await
            .0
    }

    /// A logged-in session with the roles `board-member` and `admin`.
    pub(crate) async fn login_admin(&self) -> String {
        crate::auth::testing::seed_session(
            &self.pool,
            &["board-member", crate::auth::ADMIN_ROLE],
            3600,
            Some("refresh-0"),
        )
        .await
        .0
    }

    pub(crate) async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.router.clone().oneshot(request).await.unwrap()
    }

    pub(crate) async fn get(&self, uri: &str, cookie: &str) -> Response<Body> {
        self.send(
            Request::get(uri)
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    /// A `GET` as htmx sends it (with the `HX-Request` header), for fragments.
    pub(crate) async fn get_htmx(&self, uri: &str, cookie: &str) -> Response<Body> {
        self.send(
            Request::get(uri)
                .header(header::COOKIE, cookie)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    /// A form post as htmx sends it (with the `HX-Request` header).
    pub(crate) async fn post(&self, uri: &str, body: &str, cookie: &str) -> Response<Body> {
        self.send(post_request(uri, body, cookie, true)).await
    }

    /// A `PATCH` with a form body as htmx sends it.
    pub(crate) async fn patch(&self, uri: &str, body: &str, cookie: &str) -> Response<Body> {
        let mut request = post_request(uri, body, cookie, true);
        *request.method_mut() = axum::http::Method::PATCH;
        self.send(request).await
    }

    /// A `DELETE` as htmx sends it.
    pub(crate) async fn delete(&self, uri: &str, cookie: &str) -> Response<Body> {
        let mut request = post_request(uri, "", cookie, true);
        *request.method_mut() = axum::http::Method::DELETE;
        self.send(request).await
    }
}

pub(crate) fn post_request(uri: &str, body: &str, cookie: &str, htmx: bool) -> Request<Body> {
    let mut request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookie);
    if htmx {
        request = request.header("HX-Request", "true");
    }
    request.body(Body::from(body.to_string())).unwrap()
}

pub(crate) async fn text(response: Response<Body>) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Asserts that `body` is a toast answer: one `<hx-partial>` for the toast region.
#[track_caller]
pub(crate) fn assert_toast(body: &str) {
    const TOAST_PARTIAL: &str = "<hx-partial hx-target=\"#toasts\" hx-swap=\"innerHTML\">";
    assert!(body.starts_with(TOAST_PARTIAL), "{body}");
    assert_eq!(body.matches("<hx-partial").count(), 1, "{body}");
}

pub(crate) fn header_str<'a>(response: &'a Response<Body>, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

/// Url-encodes `key=value` pairs.
pub(crate) fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// A project and a persona to create tasks with.
pub(crate) struct Seed {
    pub project: uuid::Uuid,
    pub persona: uuid::Uuid,
    pub provider: uuid::Uuid,
}

/// A Forgejo OAuth credential `name` for the Forgejo instance `issuer`, with client ID `abc` and
/// no client secret; not connected.
pub(crate) async fn forgejo_oauth_credential(
    pool: &PgPool,
    name: &str,
    issuer: &str,
) -> uuid::Uuid {
    forgejo_oauth_credential_with(pool, name, issuer, "abc", None).await
}

/// Like [`forgejo_oauth_credential`] with `client_id` and an optional client secret reference.
pub(crate) async fn forgejo_oauth_credential_with(
    pool: &PgPool,
    name: &str,
    issuer: &str,
    client_id: &str,
    client_secret_ref: Option<&str>,
) -> uuid::Uuid {
    use df_db::catalog::{Actor, OAuthCredentialInput, save_oauth_credential};
    let issuer = df_core::ApiUrl::parse(issuer).unwrap();
    let client = df_core::forge::forgejo_oauth_client(&issuer, client_secret_ref.is_some());
    let (principal, roles) = actor();
    save_oauth_credential(
        pool,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &OAuthCredentialInput {
            new_id: None,
            name: name.into(),
            issuer,
            client_id: client_id.into(),
            client_secret_ref: client_secret_ref.map(|s| df_core::SecretRef::parse(s).unwrap()),
            authorization_endpoint: client.authorization_endpoint,
            token_endpoint: client.token_endpoint,
            scopes: client.scopes,
        },
        |_| true,
    )
    .await
    .unwrap()
    .id
    .as_uuid()
}

/// An MCP server OAuth credential `name` for `resource`, whose client has client ID `abc` at
/// authorization server `issuer` (kept as written); not connected.
pub(crate) async fn mcp_oauth_credential(
    pool: &PgPool,
    name: &str,
    issuer: &str,
    resource: &str,
) -> uuid::Uuid {
    use df_db::catalog::{Actor, CredentialRefInput, save_credential_ref};
    let (principal, roles) = actor();
    let credential = save_credential_ref(
        pool,
        Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &CredentialRefInput {
            name: name.into(),
            kind: df_core::CredentialKind::OAuth {
                issuer: None,
                resource: None,
            },
        },
    )
    .await
    .unwrap();
    df_db::oauth_clients::create_unsealed(
        pool,
        &df_db::oauth_clients::NewClient {
            client_id: "abc".into(),
            resource: Some(resource.into()),
            block_private_addresses: true,
            authorization_endpoint: Some(format!("{}/authorize", issuer.trim_end_matches('/'))),
            token_endpoint: format!("{}/token", issuer.trim_end_matches('/')),
            ..df_db::oauth_clients::NewClient::public(credential.id.as_uuid(), "abc", issuer)
        },
    )
    .await
    .unwrap();
    credential.id.as_uuid()
}

/// An MCP server `name` for `url` that owns its OAuth credential reference `<name>-oauth`
/// (authorization server `issuer`, client ID `abc`, not connected); returns the server and the
/// reference. `edit` changes the client before the save.
pub(crate) async fn owned_mcp_server_with(
    app: &TestApp,
    name: &str,
    url: &str,
    issuer: &str,
    edit: impl FnOnce(&mut df_db::catalog::McpOAuthInput),
) -> (uuid::Uuid, uuid::Uuid) {
    use df_db::catalog::{Actor, McpClientSecret, McpOAuthInput, OwnedOAuth};
    use df_db::mcp_servers::{McpServerInput, save_oauth_mcp_server};
    use df_db::oauth_clients::{GrantType, TokenEndpointAuth};
    let (principal, roles) = actor();
    let mut client = McpOAuthInput {
        resource: url.into(),
        issuer: issuer.into(),
        authorization_endpoint: Some(format!("{}/authorize", issuer.trim_end_matches('/'))),
        token_endpoint: format!("{}/token", issuer.trim_end_matches('/')),
        client_id: "abc".into(),
        scopes: Vec::new(),
        grant_type: GrantType::AuthorizationCode,
        auth: TokenEndpointAuth::None,
        secret: McpClientSecret::None,
        block_private_addresses: true,
        registered_automatically: true,
    };
    edit(&mut client);
    let server = save_oauth_mcp_server(
        &app.pool,
        &app.oauth.keys(),
        Actor {
            principal: &principal,
            roles: &roles,
        },
        None,
        &McpServerInput {
            name: name.into(),
            url: url.into(),
            credential_ref_id: uuid::Uuid::nil(),
            scheme: df_core::mcp::McpCredentialScheme::Bearer,
            private_network: false,
        },
        OwnedOAuth {
            new_credential_id: uuid::Uuid::now_v7(),
            client,
            expected_generation: None,
            tokens: None,
        },
    )
    .await
    .unwrap();
    (server.id, server.input.credential_ref_id)
}

/// [`owned_mcp_server_with`] for a sign-in client.
pub(crate) async fn owned_mcp_server(
    app: &TestApp,
    name: &str,
    url: &str,
    issuer: &str,
) -> (uuid::Uuid, uuid::Uuid) {
    owned_mcp_server_with(app, name, url, issuer, |_| {}).await
}

/// Marks `credential` "authorization needed" because its refresh token was rejected.
pub(crate) async fn mark_needs_authorization(pool: &PgPool, credential: uuid::Uuid) {
    let mut conn = pool.acquire().await.unwrap();
    df_db::catalog::mark_authorization_needed(
        &mut conn,
        credential,
        df_core::AuthorizationNeededReason::RefreshRejected,
        jiff::Timestamp::now(),
    )
    .await
    .unwrap();
}

/// The model provider "Claude subscription" (Anthropic Messages, scheme `claude-subscription`)
/// with its credential reference; created once.
pub(crate) async fn seed_provider(pool: &PgPool) -> uuid::Uuid {
    use df_core::model_provider::{CredentialScheme, ProviderApi, ProviderModel, WireApi};
    use df_db::catalog::{Actor, CredentialRefInput, save_credential_ref};
    use df_db::model_providers::{ModelProviderInput, list_model_providers, save_model_provider};
    if let Some(existing) = list_model_providers(pool).await.unwrap().first() {
        return existing.id;
    }
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let credential = save_credential_ref(
        pool,
        actor,
        None,
        &CredentialRefInput {
            name: "claude-subscription".into(),
            kind: df_core::CredentialKind::Token {
                secret_ref: df_core::SecretRef::parse("k8s://claude/token").unwrap(),
            },
        },
    )
    .await
    .unwrap();
    save_model_provider(
        pool,
        actor,
        None,
        &ModelProviderInput {
            name: "Claude subscription".into(),
            kind: df_core::model_provider::ProviderKind::Generic,
            credential_ref_id: credential.id.as_uuid(),
            scheme: CredentialScheme::ClaudeSubscription,
            credential_header: None,
            credential_prefix: None,
            headers: Vec::new(),
            apis: vec![ProviderApi {
                wire_api: WireApi::AnthropicMessages,
                upstream_url: "https://api.anthropic.com".into(),
            }],
            models: vec![ProviderModel {
                model_id: "claude-sonnet-5-5".into(),
                wire_api: WireApi::AnthropicMessages,
                limits: None,
            }],
        },
    )
    .await
    .unwrap()
    .id
}

pub(crate) fn actor() -> (df_core::Principal, Vec<String>) {
    (
        df_core::Principal::human(df_core::UserId::new(), "Peter"),
        vec!["board-member".to_string()],
    )
}

pub(crate) async fn seed(pool: &PgPool) -> Seed {
    use df_db::catalog::{Actor, PersonaInput, ProjectInput, save_persona, save_project};
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let project = save_project(
        pool,
        actor,
        None,
        &ProjectInput {
            key: "DF".into(),
            name: "Dark Factory".into(),
            repo_url: "https://git.example.org/peter/dark-factory.git".into(),
            issue_tracker_url: None,
            image: "img:latest".into(),
            base_branch: "main".into(),
            adapter_command: vec![],
            forge_credential_id: None,
            webhook_wake: df_core::webhooks::WebhookWake::Members,
            branch_rewrite_policy: df_core::RewritePolicy::default(),
            agent_branch_globs: df_core::default_agent_branch_globs(),
            subtask_merge: df_core::SubtaskMerge::default(),
            continuation_summary: df_core::ContinuationSummary::default(),
        },
    )
    .await
    .unwrap();
    let provider = seed_provider(pool).await;
    let persona = save_persona(
        pool,
        actor,
        None,
        &PersonaInput {
            handle: "linus".into(),
            display_name: "Linus".into(),
            commit_email: "linus@example.org".into(),
            description: String::new(),
            system_prompt: "Be Linus.".into(),
            harness: "claude-code".into(),
            model: "claude-sonnet-5-5".into(),
            model_provider_id: provider,
        },
    )
    .await
    .unwrap();
    Seed {
        project: project.id,
        persona: persona.id,
        provider,
    }
}

pub(crate) async fn new_task(pool: &PgPool, seed: &Seed, title: &str) -> df_db::TaskRow {
    task_below(pool, seed, title, None).await
}

/// A task of the seeded project below `parent`.
pub(crate) async fn new_subtask(
    pool: &PgPool,
    seed: &Seed,
    title: &str,
    parent: df_core::TaskId,
) -> df_db::TaskRow {
    task_below(pool, seed, title, Some(parent)).await
}

/// A read-only subtask of the seeded project based on `base`: kind `task`, no branch.
pub(crate) async fn new_read_only_subtask(
    pool: &PgPool,
    seed: &Seed,
    title: &str,
    base: &df_db::TaskRow,
) -> df_db::TaskRow {
    df_db::create_task_on(
        pool,
        df_db::NewTask {
            project_id: df_core::ProjectId::from_uuid(seed.project),
            persona_id: df_core::PersonaId::from_uuid(seed.persona),
            title: Some(title.into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: Some(base.id),
            depends_on: Vec::new(),
        },
        df_db::TaskPlacement {
            base_task: Some(base.key.clone()),
            read_only: true,
            ..df_db::TaskPlacement::default()
        },
    )
    .await
    .unwrap()
    .0
}

async fn task_below(
    pool: &PgPool,
    seed: &Seed,
    title: &str,
    parent: Option<df_core::TaskId>,
) -> df_db::TaskRow {
    df_db::create_task(
        pool,
        df_db::NewTask {
            project_id: df_core::ProjectId::from_uuid(seed.project),
            persona_id: df_core::PersonaId::from_uuid(seed.persona),
            title: Some(title.into()),
            description: String::new(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: parent,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap()
    .0
}

/// Starts a chat of the seeded project with the seeded persona; it is `queued`.
pub(crate) async fn new_chat(pool: &PgPool, seed: &Seed, text: &str) -> df_db::TaskRow {
    new_chat_with(
        pool,
        seed,
        df_core::PersonaId::from_uuid(seed.persona),
        text,
    )
    .await
}

/// Starts a chat of the seeded project with `persona`.
pub(crate) async fn new_chat_with(
    pool: &PgPool,
    seed: &Seed,
    persona: df_core::PersonaId,
    text: &str,
) -> df_db::TaskRow {
    df_db::chats::create_chat(
        pool,
        df_db::chats::NewChat {
            project_id: df_core::ProjectId::from_uuid(seed.project),
            persona_id: persona,
            author: actor().0,
            text: text.into(),
        },
    )
    .await
    .unwrap()
    .0
}

/// Adds a persona that uses the seeded provider.
pub(crate) async fn add_persona(
    pool: &PgPool,
    seed: &Seed,
    name: &str,
    description: &str,
) -> df_core::PersonaId {
    use df_db::catalog::{Actor, PersonaInput, save_persona};
    let (principal, roles) = actor();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let handle = name.to_lowercase().replace(' ', "-");
    let persona = save_persona(
        pool,
        actor,
        None,
        &PersonaInput {
            commit_email: format!("{handle}@example.org"),
            handle,
            display_name: name.into(),
            description: description.into(),
            system_prompt: format!("Be {name}."),
            harness: "claude-code".into(),
            model: "claude-sonnet-5-5".into(),
            model_provider_id: seed.provider,
        },
    )
    .await
    .unwrap();
    df_core::PersonaId::from_uuid(persona.id)
}

/// Sets a task's status with SQL and publishes `task_changed`: tests reach states that the task
/// events get to only through a long history.
pub(crate) use df_db::task_events::set_status_for_test as set_task_status;

/// A persisted turn event (`turn_started` or `turn_ended`) of `turn` as event `seq` of `run`.
pub(crate) async fn insert_turn_event(
    pool: &PgPool,
    task: df_core::TaskId,
    run: uuid::Uuid,
    seq: i64,
    kind: &str,
    turn: &str,
) {
    let body = match kind {
        "turn_started" => serde_json::json!({"turnStarted": {}}),
        _ => serde_json::json!({"turnEnded": {}}),
    };
    add_event(pool, task, run, seq, turn, body).await;
}

pub(crate) async fn insert_run(
    pool: &PgPool,
    task: df_core::TaskId,
    number: i64,
    state: &str,
) -> uuid::Uuid {
    let id = uuid::Uuid::now_v7();
    sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(task.as_uuid())
        .bind(number)
        .bind(state)
        .execute(pool)
        .await
        .unwrap();
    id
}

/// Stores a gateway usage record of `run`; `model` `None` makes it a request without usage.
pub(crate) async fn add_usage(
    pool: &PgPool,
    run: uuid::Uuid,
    model: Option<&str>,
    tokens: [i64; 4],
) {
    sqlx::query(
        "INSERT INTO model_usage (request_id, run_id, recorded_at, model, wire_api, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, usage_known)
         VALUES ($1, $2, now(), $3, 'anthropic-messages', $4, $5, $6, $7, $8)",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(run)
    .bind(model)
    .bind(tokens[0])
    .bind(tokens[1])
    .bind(tokens[2])
    .bind(tokens[3])
    .bind(model.is_some())
    .execute(pool)
    .await
    .unwrap();
}

/// Stores a transcript event (`body` is its JSON with the oneof field, `turn` its turn) as the
/// control plane does: folded into the run's items, with the notification the writer publishes.
/// Returns the id of the item the event created or changed, the number of its DOM id
/// (`item-<id>`).
pub(crate) async fn add_event(
    pool: &PgPool,
    task: df_core::TaskId,
    run: uuid::Uuid,
    seq: i64,
    turn: &str,
    body: serde_json::Value,
) -> i64 {
    let mut event = serde_json::json!({"schemaVersion": 1, "turnId": turn});
    event
        .as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    let event = serde_json::from_value(event).expect("the event decodes");
    df_db::transcript::testing::store_event(
        pool,
        task,
        df_core::RunId::from_uuid(run),
        u64::try_from(seq).unwrap(),
        event,
    )
    .await
    .unwrap()
    .expect("a new event")
}

/// The SSE cursor of the item `id` as it is now (`r<revision>`).
pub(crate) async fn cursor_of(pool: &PgPool, id: i64) -> String {
    let revision: i64 = sqlx::query_scalar("SELECT revision FROM transcript_items WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    format!("r{revision}")
}

pub(crate) fn chunk(message: &str, text: &str) -> serde_json::Value {
    serde_json::json!({"agentMessageChunk": {"messageId": message, "content": {"text": {"text": text}}}})
}

/// The first `<table>` of `html`.
pub(crate) fn table_of(html: &str) -> &str {
    &html[html.find("<table").unwrap()..html.find("</table>").unwrap()]
}

/// The phone card list (`<ul class="divide-y ...">`) of the projects page.
pub(crate) fn phone_list_of(html: &str) -> &str {
    let list = &html[html.find("<ul class=\"divide-y").unwrap()..];
    &list[..list.find("</ul>").unwrap()]
}

/// The `<thead>` part of a table from [`table_of`].
pub(crate) fn head_of(table: &str) -> &str {
    &table[..table.find("<tbody").unwrap()]
}

/// A task detail with the given key for render tests without a database: created by a board
/// member, no parent, no pull request. Tests set the fields they check.
pub(crate) fn task_detail(key: &str) -> df_db::task_views::TaskDetail {
    df_db::task_views::TaskDetail {
        id: uuid::Uuid::nil(),
        key: key.to_owned(),
        title: "Plan the Helm chart release".to_owned(),
        title_source: df_core::TitleSource::User,
        description: String::new(),
        project_key: "DF".to_owned(),
        project_name: "Dark Factory".to_owned(),
        repo_url: "https://forge.example/df.git".to_owned(),
        issue_tracker_url: None,
        persona_id: uuid::Uuid::from_u128(0x0192_a000_0000_7000_8000_0000_0000_0001),
        persona_handle: "linus".to_owned(),
        persona_display_name: "Linus".to_owned(),
        persona_harness: "claude-code".to_owned(),
        persona_model: None,
        persona_description: String::new(),
        issue_number: None,
        status: df_core::TaskStatus::Waiting,
        status_line: String::new(),
        deleted: false,
        deleted_at: None,
        deleted_by_name: None,
        pr_number: None,
        pr_url: None,
        pr_title: None,
        pr_attached: false,
        read_only_workspace: false,
        archived_at: None,
        has_pending_approval: false,
        branch: format!("factory/task/{key}"),
        resume_at: None,
        auto_resumes: 0,
        created_by: df_core::Principal::human(df_core::UserId::new(), "Owner"),
        creator_task_key: None,
        creator_routine_exists: false,
        parent_key: None,
        parent_title: None,
        parent_persona_display_name: None,
        parent_deleted: false,
        base_task_key: None,
        base_task_title: None,
        base_task_deleted: false,
    }
}

/// The opening tag of the element at the first occurrence of `marker` (text or attribute): from
/// the `<` before it to the next `>`.
pub(crate) fn tag_around<'a>(html: &'a str, marker: &str) -> &'a str {
    let at = html
        .find(marker)
        .unwrap_or_else(|| panic!("{marker}: {html}"));
    let start = html[..at].rfind('<').unwrap();
    &html[start..=(start + html[start..].find('>').unwrap())]
}

/// The value of the attribute `name` of an opening `tag`, if it has one.
pub(crate) fn attribute_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let rest = tag.split_once(&format!(" {name}=\""))?.1;
    rest.split_once('"').map(|(value, _)| value)
}

/// The `<li id="row-<key>">` of a task or chat in a rendered list or stream frame, up to and
/// including its `</li>`.
pub(crate) fn row<'a>(html: &'a str, key: &str) -> &'a str {
    let from = html
        .find(&format!("<li id=\"row-{key}\""))
        .unwrap_or_else(|| panic!("no row {key}: {html}"));
    let rest = &html[from..];
    &rest[..rest
        .find("</li>")
        .map_or(rest.len(), |at| at + "</li>".len())]
}

/// The `data-tab` of the tab marked open in `html`.
pub(crate) fn open_tab(html: &str) -> String {
    let open: Vec<&str> = html
        .match_indices("role=\"tab\"")
        .map(|(at, _)| {
            let start = html[..at].rfind('<').unwrap();
            &html[start..at + html[at..].find('>').unwrap()]
        })
        .filter(|tag| tag.contains("aria-selected=\"true\""))
        .collect();
    assert_eq!(open.len(), 1, "{open:?}");
    let at = open[0].find("data-tab=\"").unwrap() + "data-tab=\"".len();
    open[0][at..at + open[0][at..].find('"').unwrap()].to_string()
}

/// The labels of the tabs of `html`, in order.
pub(crate) fn tab_labels(html: &str) -> Vec<&str> {
    html.match_indices("role=\"tab\"")
        .map(|(at, _)| {
            let tag_end = at + html[at..].find('>').unwrap();
            let text_end = tag_end + html[tag_end..].find("</button>").unwrap();
            html[tag_end + 1..text_end]
                .rsplit('>')
                .next()
                .unwrap()
                .trim()
        })
        .collect()
}

/// Whether the tag has the `disabled` attribute (not just a `disabled:` class variant).
pub(crate) fn has_disabled_attribute(tag: &str) -> bool {
    tag.contains(" disabled>") || tag.contains(" disabled ")
}

/// How many elements of `html` have the `disabled` attribute.
pub(crate) fn count_disabled_attributes(html: &str) -> usize {
    html.matches(" disabled>").count() + html.matches(" disabled ").count()
}

/// An approval type for tests: scopes task and project, applying it does nothing.
struct FakeApproval;

#[async_trait::async_trait]
impl df_db::requests::ApprovalType for FakeApproval {
    fn name(&self) -> &'static str {
        "fake-approval"
    }
    fn validate(
        &self,
        _task: &df_db::TaskRow,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, df_db::requests::RequestError> {
        Ok(payload.clone())
    }
    fn fingerprint(&self, payload: &serde_json::Value) -> String {
        payload.to_string()
    }
    fn scopes(&self) -> &'static [df_db::requests::Scope] {
        &[
            df_db::requests::Scope::Task,
            df_db::requests::Scope::Project,
        ]
    }
    async fn apply(
        &self,
        _tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        _request: &df_db::requests::RequestRow,
        _scope: df_db::requests::Scope,
        _decider: df_db::catalog::Actor<'_>,
    ) -> Result<(), df_db::requests::RequestError> {
        Ok(())
    }
    fn describe(&self, _request: &df_db::requests::RequestRow) -> String {
        "Fake approval".to_string()
    }
}
