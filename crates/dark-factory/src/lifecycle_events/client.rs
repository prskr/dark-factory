//! The HTTP clients of lifecycle event delivery (`lifecycle-events` design D4).
//!
//! Project subscriptions are untrusted: their client resolves through
//! [`df_orchestrator::outbound::PublicOnly`], which refuses a host with any internal address, so
//! the address checked is the address connected to. A literal IP URL skips the resolver and is
//! checked in [`Clients::post`]. Instance subscriptions come from the operator and may reach
//! anything. Neither client follows redirects: a `3xx` is a failed attempt.

use std::sync::Arc;
use std::time::Duration;

use df_core::public_address::{BlockedRanges, ProjectTargets};
use df_orchestrator::outbound::{Lookup, PublicOnly, SystemLookup, refused_host};
use reqwest::header::{CONTENT_TYPE, HeaderMap};
use reqwest::{StatusCode, Url, redirect};

/// Total time of one attempt, connect included.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Why an attempt got no HTTP status.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PostError {
    #[error("address refused: {0} is not a public address")]
    Refused(String),
    #[error(transparent)]
    Transport(reqwest::Error),
}

/// Which client sends an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trust {
    /// A project subscription: public addresses only, no proxy.
    Project,
    /// An instance subscription from the configuration: any address.
    Instance,
}

/// One client per [`Trust`]. With [`ProjectTargets::Unrestricted`] (development build) project
/// subscriptions use the instance client.
#[derive(Debug, Clone)]
pub(crate) struct Clients {
    project: reqwest::Client,
    instance: reqwest::Client,
    project_targets: ProjectTargets,
    /// The built-in ranges (not `gateway.blockedCidrs`), for IP literals and the resolver alike.
    blocked: Arc<BlockedRanges>,
}

impl Clients {
    pub(crate) fn new(project_targets: ProjectTargets) -> Result<Self, reqwest::Error> {
        Self::with_lookup(project_targets, Arc::new(SystemLookup))
    }

    fn with_lookup(
        project_targets: ProjectTargets,
        lookup: Arc<dyn Lookup>,
    ) -> Result<Self, reqwest::Error> {
        let blocked = Arc::new(BlockedRanges::default());
        let project = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(redirect::Policy::none())
            .no_proxy()
            .dns_resolver(Arc::new(PublicOnly::new(lookup, blocked.clone())))
            .build()?;
        let instance = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(redirect::Policy::none())
            .build()?;
        Ok(Self {
            project,
            instance,
            project_targets,
            blocked,
        })
    }

    /// POSTs `body` as JSON with `headers` and returns the response status, whatever it is.
    pub(crate) async fn post(
        &self,
        trust: Trust,
        url: &Url,
        headers: HeaderMap,
        body: Vec<u8>,
    ) -> Result<StatusCode, PostError> {
        let trust = match self.project_targets {
            ProjectTargets::PublicHttps => trust,
            ProjectTargets::Unrestricted => Trust::Instance,
        };
        let client = match trust {
            Trust::Project if !self.blocked.allows_literal(url) => {
                return Err(PostError::Refused(
                    url.host_str().unwrap_or_default().into(),
                ));
            }
            Trust::Project => &self.project,
            Trust::Instance => &self.instance,
        };
        let response = client
            .post(url.clone())
            .headers(headers)
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(classify)?;
        Ok(response.status())
    }
}

/// [`PostError::Refused`] when the resolver refused the host, otherwise the transport error.
fn classify(err: reqwest::Error) -> PostError {
    match refused_host(&err) {
        Some(host) => PostError::Refused(host.to_owned()),
        None => PostError::Transport(err),
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::SocketAddr;

    use axum::Router;
    use axum::response::Redirect;
    use axum::routing::post;
    use tokio::net::TcpListener;

    use super::*;

    /// A receiver on loopback: `/hook` answers 204, `/moved` redirects to `/hook`.
    async fn receiver() -> SocketAddr {
        let app = Router::new()
            .route("/hook", post(|| async { StatusCode::NO_CONTENT }))
            .route("/moved", post(|| async { Redirect::temporary("/hook") }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        addr
    }

    async fn post_to(trust: Trust, url: &str) -> Result<StatusCode, PostError> {
        post_with(ProjectTargets::PublicHttps, trust, url).await
    }

    async fn post_with(
        targets: ProjectTargets,
        trust: Trust,
        url: &str,
    ) -> Result<StatusCode, PostError> {
        let clients = Clients::new(targets).unwrap();
        let url = Url::parse(url).unwrap();
        clients
            .post(trust, &url, HeaderMap::new(), b"{}".to_vec())
            .await
    }

    #[tokio::test]
    async fn unrestricted_project_targets_deliver_to_loopback() {
        let port = dual_stack_receiver().await;
        for url in [
            format!("http://127.0.0.1:{port}/hook"),
            format!("http://localhost:{port}/hook"),
        ] {
            let status = post_with(ProjectTargets::Unrestricted, Trust::Project, &url).await;
            assert_eq!(status.unwrap(), StatusCode::NO_CONTENT, "{url}");
        }
    }

    /// A receiver on `127.0.0.1` and, where IPv6 exists, `[::1]` with the same port, so
    /// `localhost` reaches it whichever address resolves first.
    async fn dual_stack_receiver() -> u16 {
        loop {
            let addr = receiver().await;
            match TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, addr.port())).await {
                Ok(v6) => {
                    let app =
                        Router::new().route("/hook", post(|| async { StatusCode::NO_CONTENT }));
                    tokio::spawn(async move { axum::serve(v6, app).await.unwrap() });
                    return addr.port();
                }
                Err(e) if e.kind() == io::ErrorKind::AddrInUse => {}
                Err(_no_ipv6) => return addr.port(),
            }
        }
    }

    #[tokio::test]
    async fn the_instance_client_delivers_to_internal_addresses() {
        let addr = receiver().await;
        let status = post_to(Trust::Instance, &format!("http://{addr}/hook")).await;
        assert_eq!(status.unwrap(), StatusCode::NO_CONTENT);
    }

    #[test]
    fn the_project_literal_check_allows_public_addresses_and_refuses_the_built_in_ranges() {
        let clients = Clients::new(ProjectTargets::PublicHttps).unwrap();
        let allowed = |url: &str| clients.blocked.allows_literal(&Url::parse(url).unwrap());
        assert!(allowed("https://93.184.216.34/hook"));
        assert!(allowed("https://[2606:4700:4700::1111]/hook"));
        assert!(allowed("https://hooks.example.org/hook"));
        for refused in [
            "https://[64:ff9b::a00:1]/hook",
            "https://224.0.0.1/hook",
            "https://0.1.2.3/hook",
            "https://10.0.0.1/hook",
        ] {
            assert!(!allowed(refused), "{refused}");
        }
    }

    #[tokio::test]
    async fn the_project_client_refuses_a_nat64_literal_and_a_name_that_resolves_to_one() {
        let nat64: SocketAddr = "[64:ff9b::a00:1]:443".parse().unwrap();
        let clients =
            Clients::with_lookup(ProjectTargets::PublicHttps, Arc::new(FixedLookup(nat64)))
                .unwrap();
        for url in [
            "https://[64:ff9b::a00:1]/hook",
            "https://hooks.example.org/hook",
        ] {
            let url = Url::parse(url).unwrap();
            let err = clients
                .post(Trust::Project, &url, HeaderMap::new(), b"{}".to_vec())
                .await
                .unwrap_err();
            assert!(matches!(err, PostError::Refused(_)), "{url}: {err:?}");
        }
    }

    /// Every name resolves to one address.
    struct FixedLookup(SocketAddr);

    #[async_trait::async_trait]
    impl Lookup for FixedLookup {
        async fn lookup(&self, _host: &str) -> io::Result<Vec<SocketAddr>> {
            Ok(vec![self.0])
        }
    }

    #[tokio::test]
    async fn the_project_client_refuses_loopback_by_name_and_by_literal() {
        let addr = receiver().await;
        let port = addr.port();
        for url in [
            format!("http://127.0.0.1:{port}/hook"),
            format!("http://[::ffff:127.0.0.1]:{port}/hook"),
            format!("http://localhost:{port}/hook"),
        ] {
            let err = post_to(Trust::Project, &url).await.unwrap_err();
            assert!(matches!(err, PostError::Refused(_)), "{url}: {err:?}");
        }
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        let addr = receiver().await;
        let status = post_to(Trust::Instance, &format!("http://{addr}/moved")).await;
        assert_eq!(status.unwrap(), StatusCode::TEMPORARY_REDIRECT);
    }
}
