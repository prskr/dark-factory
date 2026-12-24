//! Dark Factory web UI (`df-web`): server-rendered pages for board members.
//!
//! [`base_router`] (assets) is always available; [`router`] adds the pages behind OIDC login.
//! [`health_router`] (probes) belongs on a private port. Other crates reuse [`layout`] and
//! [`auth::require_board_member`] for their own pages.

#![cfg_attr(
    test,
    expect(
        clippy::disallowed_methods,
        reason = "test fixtures read and seed the database directly (AGENTS.md, \"Database access\")"
    )
)]

#[cfg(test)]
mod alert_tests;
mod artifacts;
pub mod assets;
pub mod auth;
mod chat_pages;
// The asset staging of `build.rs`, compiled here for its tests.
#[cfg(test)]
#[path = "../build_assets.rs"]
mod build_assets;
pub mod components;
mod config_pages;
pub mod egress;
mod emphasis;
mod htmx;
mod image_builds;
pub mod layout;
mod lifecycle_events;
pub mod markdown;
mod markdown_preview;
mod minion_pages;
pub mod oauth_connect;
mod project_subscriptions;
mod project_webhook;
mod requests;
mod responses;
mod sse;
mod task_export;
mod task_pages;
#[cfg(test)]
mod testkit;
pub mod transcript;
pub mod webhook_receiver;
pub mod webhooks;

pub use assets::{app_css, get_asset};
pub use layout::{Nav, Shell, layout};
pub use task_export::{ExportTasks, ExportTiming, export_permits};

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::handler::Handler;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{get, post};
use df_db::{Notifier, PgPool};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::Predicate;
use tower_sessions::cookie::SameSite;
use tower_sessions::cookie::time::Duration as CookieDuration;
use tower_sessions::{Expiry, SessionManagerLayer};

/// Name of the session cookie.
const SESSION_COOKIE: &str = "df_session";
/// Sessions end after this long without a request.
const SESSION_INACTIVITY: CookieDuration = CookieDuration::hours(8);
const READY_TIMEOUT: Duration = Duration::from_secs(2);

pub use df_core::ImageSources;

/// Shared state of all handlers.
#[derive(Clone)]
pub struct WebState {
    /// The project image sources the project form offers.
    pub image_sources: ImageSources,
    pub pool: PgPool,
    /// The factory minion; the 🪄 buttons call it.
    pub minion: Arc<df_minion::Minion>,
    pub notifier: Arc<Notifier>,
    pub oidc: Arc<auth::OidcClient>,
    /// The forge routing table with each plugin's availability; projects show their forge by icon
    /// and name.
    pub forges: df_core::routing::ForgeRoutes,
    /// The forge client; marking a task done uses it to mark the PR ready for review.
    pub forge: Arc<dyn df_core::ForgeClient>,
    /// The sandbox provider; resetting a task's workspace deletes its volume.
    pub provider: Arc<dyn df_core::SandboxProvider>,
    /// `sandbox.sidecarDefaultResources`: the sidecar pages show and sum what a container gets.
    pub sidecar_defaults: df_core::config::SandboxResources,
    /// Flow events of the egress gateways; without it the egress log page is unavailable.
    pub flows: Option<Arc<dyn egress::FlowSource>>,
    /// Checks `cluster-service` entries against the cluster; without it they cannot be added.
    pub services: Option<Arc<dyn egress::ServiceLookup>>,
    /// Show transcript content blocks marked `hidden` (`web.showHiddenBlocks`).
    pub show_hidden_blocks: bool,
    /// The stylesheet of highlighted code (`web.codeTheme`), generated at startup.
    pub code_theme: markdown::CodeTheme,
    /// Accept `http://` repository URLs in the project form (`network.allowPlainHttp`).
    pub allow_plain_http: bool,
    /// `runs.maxAutoResumes`, the denominator of the resume count on the task detail.
    pub max_auto_resumes: u32,
    /// The approval types of this instance; they define what a request asks and does.
    pub approval_types: df_db::requests::ApprovalTypes,
    /// The release version shown in the profile menu (`dev` for unstamped builds).
    pub version: String,
    /// The clock the session check compares token expiry against ([`auth::SystemClock`]).
    pub clock: Arc<dyn auth::Clock>,
    /// Receivers of lifecycle events; resetting a workspace emits `volume.destroyed`.
    pub events: df_db::lifecycle_events::EventSinks,
    /// The `whpk_` public key of the lifecycle event signatures; `None` while the feature is off.
    pub lifecycle_public_key: Option<Arc<str>>,
    /// Which targets project subscriptions may use; [`ProjectTargets::Unrestricted`] only in a
    /// development build started with `--unrestricted-project-subscriptions`.
    ///
    /// [`ProjectTargets::Unrestricted`]: df_core::public_address::ProjectTargets::Unrestricted
    pub project_targets: df_core::public_address::ProjectTargets,
    /// `publicUrl`: the base of absolute URLs shown in the UI, such as the webhook URL.
    pub public_url: Option<url::Url>,
    /// The webhook endpoints of the forge plugins: the settings page shows their state and
    /// reveals the secret to admins.
    pub webhooks: Arc<dyn webhooks::WebhookIngest>,
    /// The configured webhook receiver; `None` hides its settings page.
    pub receiver: Option<Arc<webhook_receiver::ReceiverSettings>>,
    /// The secret stores: saving a persona creates its signing key in the default secret store
    /// (`generated`), rotating replaces it; the credential form checks references and offers the
    /// served schemes.
    pub secrets: df_core::SecretStores,
    /// The protocol of connecting `oauth` credential references (authorization URL, code
    /// exchange, account step, storage); [`oauth_connect::NoOAuthConnector`] connects nothing.
    pub oauth: Arc<dyn oauth_connect::OAuthConnector>,
    /// The data keys that seal the grants a connect stores.
    pub data_keys: Arc<df_db::data_keys::DataKeys>,
    /// The concurrent exports of this replica (design D11); more answer `429`.
    pub export_permits: Arc<tokio::sync::Semaphore>,
    /// The timing of an export: the renewal interval and the stall timeout (design D11).
    pub export_timing: ExportTiming,
    /// The running exports of this replica; the server's shutdown closes the tracker and waits
    /// for them within its grace ([`ExportTasks`]).
    pub export_tasks: ExportTasks,
}

/// `/assets/*` and `/lifecycle-events/public-key`; no login required. The probes are not here:
/// they are on [`health_router`], which the control plane serves on its own private port.
///
/// Both routers compress responses (brotli or gzip, as the browser accepts) with one layer
/// around all routes. Its default predicate leaves SSE uncompressed, so live updates are not
/// held back in compression buffers.
pub fn base_router(lifecycle_public_key: Option<Arc<str>>) -> Router {
    base_routes(lifecycle_public_key).layer(CompressionLayer::new())
}

fn base_routes(lifecycle_public_key: Option<Arc<str>>) -> Router {
    Router::new()
        .merge(assets::routes())
        .merge(lifecycle_events::routes(lifecycle_public_key))
}

/// `/healthz` (always up) and `/readyz` (database ping) for the kubelet. Served on
/// `server.healthPort`, which no Service or `NetworkPolicy` rule names, so no other route is here.
pub fn health_router(pool: PgPool) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .with_state(pool)
}

async fn readyz(State(pool): State<PgPool>) -> (StatusCode, &'static str) {
    match tokio::time::timeout(READY_TIMEOUT, df_db::ping(&pool)).await {
        Ok(Ok(())) => (StatusCode::OK, "ready"),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "database unavailable"),
    }
}

/// The complete UI: base routes, login and all pages.
pub fn router(state: WebState) -> Router {
    let pages = Router::new()
        .merge(task_pages::routes())
        .merge(chat_pages::routes())
        .merge(requests::routes())
        .merge(config_pages::routes())
        .merge(image_builds::routes())
        .merge(oauth_connect::routes())
        .merge(markdown_preview::routes())
        .merge(minion_pages::routes())
        .merge(project_subscriptions::routes())
        .merge(project_webhook::routes())
        .merge(webhook_receiver::routes())
        .merge(egress::routes())
        .merge(task_export::routes())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_board_member,
        ));
    let sessions = SessionManagerLayer::new(auth::PgSessionStore::new(state.pool.clone()))
        .with_name(SESSION_COOKIE)
        .with_secure(state.oidc.secure_cookies())
        .with_http_only(true)
        .with_same_site(SameSite::Lax)
        .with_expiry(Expiry::OnInactivity(SESSION_INACTIVITY));
    let ui = Router::new()
        .route("/login", get(auth::login))
        .route("/auth/callback", get(auth::callback))
        .route("/logout", post(auth::logout))
        .merge(pages)
        .layer(middleware::from_fn(auth::csrf_guard))
        .layer(sessions)
        // Outermost: it covers the login routes and the guards, and sees the response last.
        .layer(middleware::from_fn(htmx::error_answers))
        .with_state(state.clone());
    base_routes(state.lifecycle_public_key)
        .merge(state.code_theme.routes())
        .merge(ui)
        // Without it the login guard answers an unknown path (such as the probes of the health
        // port) with a redirect to the login.
        .fallback(
            (|| async { responses::not_found("This page") })
                .layer(middleware::from_fn(htmx::error_answers)),
        )
        // A zip archive is already deflate-compressed: gzip on top would only waste CPU and
        // corrupt the download for clients that do not decode Content-Encoding.
        .layer(CompressionLayer::new().compress_when(
            tower_http::compression::predicate::DefaultPredicate::new().and(
                tower_http::compression::predicate::NotForContentType::const_new("application/zip"),
            ),
        ))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use crate::testkit::{TestApp, header_str};

    fn get(uri: &str, cookie: &str) -> Request<Body> {
        Request::get(uri)
            .header(header::COOKIE, cookie)
            .header(header::ACCEPT_ENCODING, "br, gzip")
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    #[cfg_attr(
        not(df_web_styles),
        ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
    )]
    async fn assets_are_compressed_without_login() {
        let css = crate::base_router(None)
            .oneshot(get("/assets/app.css", ""))
            .await
            .unwrap();
        assert_eq!(header_str(&css, "content-encoding"), "br");
    }

    #[tokio::test]
    async fn base_router_serves_assets_but_no_probes() {
        let router = crate::base_router(None);
        let status = |uri: &'static str| {
            let router = router.clone();
            async move { router.oneshot(get(uri, "")).await.unwrap().status() }
        };
        assert_eq!(status("/assets/logo.svg").await, StatusCode::OK);
        assert_eq!(status("/healthz").await, StatusCode::NOT_FOUND);
        assert_eq!(status("/readyz").await, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn health_router_serves_only_the_probes() {
        let pool = sqlx::PgPool::connect_lazy("postgres://unused/db").unwrap();
        let router = crate::health_router(pool);
        let status = |uri: &'static str| {
            let router = router.clone();
            async move { router.oneshot(get(uri, "")).await.unwrap().status() }
        };
        assert_eq!(status("/healthz").await, StatusCode::OK);
        assert_eq!(status("/tasks").await, StatusCode::NOT_FOUND);
        assert_eq!(status("/assets/logo.svg").await, StatusCode::NOT_FOUND);
        let webhook = Request::post("/webhooks/forgejo")
            .body(Body::empty())
            .unwrap();
        let webhook = router.oneshot(webhook).await.unwrap();
        assert_eq!(webhook.status(), StatusCode::NOT_FOUND);
    }

    /// A server that accepts and never answers: the database ping hangs.
    #[tokio::test(start_paused = true)]
    async fn readyz_is_503_when_the_ping_exceeds_the_timeout_but_healthz_stays_up() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("postgres://u:p@{}/db", silent.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok(conn) = silent.accept().await {
                held.push(conn);
            }
        });
        let pool = sqlx::PgPool::connect_lazy(&url).unwrap();
        let router = crate::health_router(pool);
        let ready = router.clone().oneshot(get("/readyz", "")).await.unwrap();
        assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
        let live = router.oneshot(get("/healthz", "")).await.unwrap();
        assert_eq!(live.status(), StatusCode::OK);
    }

    // Needs a PostgreSQL container (testcontainers).
    #[tokio::test]
    async fn readyz_is_200_with_a_reachable_database() {
        let app = TestApp::new().await;
        let router = crate::health_router(app.pool.clone());
        for uri in ["/healthz", "/readyz"] {
            let response = router.clone().oneshot(get(uri, "")).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
        }
    }

    // Needs a PostgreSQL container (testcontainers).
    #[tokio::test]
    async fn pages_link_the_hashed_code_theme_stylesheet() {
        let app = TestApp::new().await;
        let cookie = app.login().await;
        let plain = Request::get("/tasks")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap();
        let page = app.send(plain).await;
        let page = String::from_utf8(
            axum::body::to_bytes(page.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        let url = crate::markdown::CodeTheme::default().url().to_owned();
        assert!(page.contains(&format!("href=\"{url}\"")), "{page}");
    }

    // Needs a PostgreSQL container (testcontainers).
    #[tokio::test]
    #[cfg_attr(
        not(df_web_styles),
        ignore = "needs compiled app.css: tailwindcss on PATH (bazel run //:bazel_env)"
    )]
    async fn pages_are_compressed_but_live_streams_are_not() {
        let app = TestApp::new().await;
        let cookie = app.login().await;
        for uri in ["/tasks", "/assets/app.css"] {
            let response = app.send(get(uri, &cookie)).await;
            assert_eq!(header_str(&response, "content-encoding"), "br", "{uri}");
        }
        // SSE must reach the browser event by event, not in compressed blocks.
        let stream = app.send(get("/tasks/events", &cookie)).await;
        assert_eq!(header_str(&stream, "content-type"), "text/event-stream");
        assert!(stream.headers().get(header::CONTENT_ENCODING).is_none());
    }
}
