//! "Refresh after the switch is turned off" (`specs/oauth-connect`, "Control plane requests to MCP
//! OAuth endpoints"): the refresh of a credential whose "Private network" is off is refused and
//! logged, and no request reaches the token endpoint.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use df_core::public_address::BlockedRanges;
use df_db::oauth_clients::NewClient;
use secrecy::ExposeSecret;
use tokio::net::TcpListener;
use tracing::field::{Field, Visit};
use tracing::{Event, Metadata, span};

use super::fixture::{Fixture, key_config, minutes};
use super::{HttpTokenEndpoint, OAuthGrants};
use crate::outbound::OutboundClients;

/// Records the events of its thread as `message key=value ...` lines.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<String>>>);

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        // Writing to a `String` cannot fail.
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut line = Line(String::new());
        event.record(&mut line);
        self.0.lock().unwrap().push(line.0);
    }

    fn enter(&self, _span: &span::Id) {}

    fn exit(&self, _span: &span::Id) {}
}

#[tokio::test]
async fn a_refresh_after_private_network_was_turned_off_is_refused_and_logged_without_a_request() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = accepted.clone();
    tokio::spawn(async move {
        while listener.accept().await.is_ok() {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    let f = Fixture::with(key_config(1), |client| NewClient {
        token_endpoint: format!("http://127.0.0.1:{port}/token"),
        block_private_addresses: true,
        ..client
    })
    .await;
    // Due for a refresh, not expired: the stored token is handed out after the refused refresh.
    let grant = f
        .store("stored-access", Some("refresh"), minutes(55), minutes(60))
        .await;
    let grants = OAuthGrants::new(
        f.pool.clone(),
        f.keys.clone(),
        Arc::new(f.client_secrets.clone()),
        Arc::new(HttpTokenEndpoint::new(
            OutboundClients::new(BlockedRanges::default()).unwrap(),
        )),
        true,
    );
    let capture = Capture::default();
    let _guard = tracing::subscriber::set_default(capture.clone());

    let token = grants.access_token(grant).await.unwrap();

    assert_eq!(token.value.expose_secret(), "stored-access");
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        0,
        "no request reached the endpoint"
    );
    let lines = capture.0.lock().unwrap().join("\n");
    assert!(
        lines.contains("failed refresh")
            && lines.contains("the token endpoint is on a private address"),
        "{lines}"
    );
    assert!(!lines.contains("stored-access"), "{lines}");
}
