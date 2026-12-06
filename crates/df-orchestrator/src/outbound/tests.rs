use std::collections::VecDeque;
use std::sync::Mutex;

use axum::Router;
use axum::response::Redirect;
use axum::routing::get;
use tokio::net::TcpListener;

use super::*;

/// Answers each lookup with the next address list.
struct Rebinding(Mutex<VecDeque<Vec<SocketAddr>>>);

#[async_trait]
impl Lookup for Rebinding {
    async fn lookup(&self, _host: &str) -> io::Result<Vec<SocketAddr>> {
        Ok(self.0.lock().unwrap().pop_front().unwrap_or_default())
    }
}

async fn resolve(resolver: &PublicOnly, host: &str) -> Result<Vec<SocketAddr>, String> {
    let name: Name = host.parse().unwrap();
    resolver
        .resolve(name)
        .await
        .map(Iterator::collect)
        .map_err(|e| e.to_string())
}

#[tokio::test]
async fn a_name_rebound_to_an_internal_address_is_refused_on_the_next_connect() {
    let public: SocketAddr = "93.184.215.14:0".parse().unwrap();
    let internal: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let resolver = PublicOnly::new(
        Arc::new(Rebinding(Mutex::new(VecDeque::from([
            vec![public],
            vec![internal],
            vec![public, internal],
        ])))),
        Arc::new(BlockedRanges::new([]).unwrap()),
    );

    assert_eq!(
        resolve(&resolver, "hooks.example.org").await,
        Ok(vec![public])
    );
    for answer in ["only internal", "one internal of two"] {
        let refused = resolve(&resolver, "hooks.example.org").await;
        assert_eq!(
            refused,
            Err("hooks.example.org resolves to an address that is not public".into()),
            "{answer}"
        );
    }
}

#[tokio::test]
async fn a_configured_range_is_refused_like_an_internal_address() {
    let public: SocketAddr = "93.184.215.14:0".parse().unwrap();
    let resolver = PublicOnly::new(
        Arc::new(Rebinding(Mutex::new(VecDeque::from([vec![public]])))),
        Arc::new(BlockedRanges::new(["93.184.215.0/24"]).unwrap()),
    );

    assert!(resolve(&resolver, "pod.example.org").await.is_err());
}

#[test]
fn ip_literals_are_checked_without_resolving() {
    let clients = OutboundClients::new(BlockedRanges::new(["93.184.215.0/24"]).unwrap()).unwrap();
    let check = |url: &str| clients.check_literal(&Url::parse(url).unwrap()).is_ok();
    // NAT64 maps to 10.0.0.5, and a configured range is refused like an internal address.
    assert!(!check("https://[64:ff9b::a00:5]/"));
    assert!(!check("https://[64:ff9b:1::a00:5]/"));
    assert!(!check("https://93.184.215.14/"));
    assert!(!check("http://127.0.0.1:9/token"));
    assert!(!check("https://[::1]/token"));
    assert!(!check("http://169.254.169.254/token"));
    assert!(check("https://1.1.1.1/token"));
    assert!(check("https://auth.example.org/token"));
}

/// A server on loopback: `/ok` answers 200, `/moved` redirects to `/ok`.
async fn server() -> SocketAddr {
    let app = Router::new()
        .route("/ok", get(|| async { "ok" }))
        .route("/moved", get(|| async { Redirect::temporary("/ok") }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

#[tokio::test]
async fn the_checked_client_refuses_a_name_that_resolves_to_loopback() {
    let addr = server().await;
    let loopback = SocketAddr::from(([127, 0, 0, 1], 0));
    let clients = OutboundClients::with_lookup(
        BlockedRanges::new([]).unwrap(),
        Arc::new(Rebinding(Mutex::new(VecDeque::from([vec![loopback]])))),
        REQUEST_TIMEOUT,
    )
    .unwrap();

    let error = clients
        .client(true)
        .get(format!("http://auth.example.org:{}/ok", addr.port()))
        .send()
        .await
        .unwrap_err();

    assert_eq!(refused_host(&error), Some("auth.example.org"));
}

/// The child half of [`proxy_settings_are_ignored`], run by it as a process with `HTTP_PROXY` set
/// (`--ignored`, so a plain run skips it and never passes it without the variable).
#[tokio::test]
#[ignore = "run by proxy_settings_are_ignored in a process with HTTP_PROXY set"]
async fn a_request_reaches_its_target_directly_whatever_the_proxy_environment_says() {
    let target = std::env::var("DF_PROXY_CHILD_TARGET")
        .expect("DF_PROXY_CHILD_TARGET: run by proxy_settings_are_ignored");
    let clients = OutboundClients::new(BlockedRanges::new([]).unwrap()).unwrap();

    let body = clients
        .client(false)
        .get(target)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();

    assert_eq!(body, "ok");
}

/// Scenario "Proxy settings ignored": a process with `HTTP_PROXY` set connects to the target, not
/// through the proxy. The environment of this process cannot change (`unsafe_code` is forbidden),
/// so the test runs its own binary as a child with the variable set.
#[tokio::test]
async fn proxy_settings_are_ignored() {
    let target = server().await;
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = proxy.local_addr().unwrap();
    let proxied = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = proxied.clone();
    tokio::spawn(async move {
        while proxy.accept().await.is_ok() {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });

    let output = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "outbound::tests::a_request_reaches_its_target_directly_whatever_the_proxy_environment_says",
            "--nocapture",
        ])
        .env("HTTP_PROXY", format!("http://{proxy_addr}"))
        .env("http_proxy", format!("http://{proxy_addr}"))
        .env("DF_PROXY_CHILD_TARGET", format!("http://{target}/ok"))
        .output()
        .await
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("1 passed"), "the child test ran: {stdout}");
    assert_eq!(proxied.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn neither_client_follows_redirects() {
    let addr = server().await;
    let clients = OutboundClients::new(BlockedRanges::new([]).unwrap()).unwrap();

    let status = clients
        .client(false)
        .get(format!("http://{addr}/moved"))
        .send()
        .await
        .unwrap()
        .status();

    assert_eq!(status, reqwest::StatusCode::TEMPORARY_REDIRECT);
}
