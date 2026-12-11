//! Held requests (egress-held-connections design D1 to D4). The hold logic runs in
//! `Proxy::admit`, which these tests call directly on a paused clock; the two tests at the end
//! go through real sockets.

use anyhow::Context;
use df_proto::gateway::v1::FlowFilter;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::*;
use crate::holds::MAX_PER_SANDBOX;

const PEER: &str = "127.0.0.1";
const HOLD: Duration = Duration::from_secs(60);

/// What `admit` answered: the pattern of the entry that allowed the request, or the status.
type Answer = Result<String, StatusCode>;

fn policy(version: u64, hosts: &[(&str, u16)], deny: &[&str], refused: &[(&str, u16)]) -> Policy {
    let ip: IpAddr = PEER.parse().unwrap();
    let hosts = hosts.iter().map(|(host, port)| rule(host, *port)).collect();
    let refused = refused
        .iter()
        .map(|(host, port)| ((*host).to_string(), *port))
        .collect();
    Policy::new(
        version,
        [(
            ip,
            Sandbox {
                run_id: "run-1".into(),
                task_key: "DF-1".into(),
                run_number: 1,
                project_key: "DF".into(),
                persona_id: "persona".into(),
                hosts,
            },
        )],
    )
    .with_refusals(deny.iter().map(ToString::to_string), [(ip, refused)])
}

/// A proxy that holds, with its policy channel and report queue; nothing listens.
struct Held {
    proxy: Arc<Proxy>,
    policy: watch::Sender<Option<Arc<Policy>>>,
    flows: Arc<FlowLog>,
    queue: mpsc::Receiver<pb::Denial>,
    root: CancellationToken,
}

impl Held {
    fn new(hold: Duration, queue_capacity: usize, policy: Policy) -> Self {
        let (policy_tx, policy_rx) = watch::channel(Some(Arc::new(policy)));
        let flows = Arc::new(FlowLog::new(100));
        let (reports, queue) = DenialReports::new(queue_capacity, hold);
        let proxy = Proxy::new(
            "gw-0",
            policy_rx,
            Arc::new(StubResolver::of(&[
                ("pypi.org", PUBLIC_IP),
                ("example.com", PUBLIC_IP),
            ])),
            Arc::new(RedirectDialer {
                to: "127.0.0.1:1".parse().unwrap(),
            }),
            BlockedRanges::new([]).unwrap(),
            flows.clone(),
            Arc::default(),
        )
        .with_denial_reports(Arc::new(reports))
        .with_hold(hold);
        Self {
            proxy: Arc::new(proxy),
            policy: policy_tx,
            flows,
            queue,
            root: CancellationToken::new(),
        }
    }

    /// Starts a `CONNECT host:port` of the sandbox and lets it run until it waits.
    async fn connect(&self, host: &str, port: u16) -> JoinHandle<Answer> {
        let proxy = self.proxy.clone();
        let root = self.root.clone();
        let host = host.to_string();
        let attempt = tokio::spawn(async move {
            let target = Target { host, port };
            let request = policy::Request::Connect {
                host: &target.host,
                port,
            };
            let answered = proxy
                .admit(PEER.parse().unwrap(), request, "CONNECT", &target, &root)
                .await;
            match answered {
                Ok(admitted) => Ok(admitted.flow.event.matched_rule.clone()),
                Err(response) => Err(response.status()),
            }
        });
        settle().await;
        attempt
    }

    fn send(&self, policy: Policy) {
        self.policy.send_replace(Some(Arc::new(policy)));
    }

    fn denied_events(&self) -> Vec<FlowEvent> {
        self.flows.subscribe(&FlowFilter::default()).0
    }

    fn reports(&mut self) -> Vec<pb::Denial> {
        std::iter::from_fn(|| self.queue.try_recv().ok()).collect()
    }
}

/// Lets every task that can run, run until it waits.
async fn settle() {
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }
}

async fn advance(by: Duration) {
    tokio::time::advance(by).await;
    settle().await;
}

fn answer(attempt: &JoinHandle<Answer>) -> bool {
    attempt.is_finished()
}

#[tokio::test(start_paused = true)]
async fn a_request_is_held_and_allowed_by_an_entry_that_arrives_during_the_hold() {
    let mut held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let started = Instant::now();
    let attempt = held.connect("pypi.org", 443).await;
    assert!(!answer(&attempt));

    advance(Duration::from_secs(20)).await;
    held.send(policy(2, &[("pypi.org", 443)], &[], &[]));
    settle().await;
    assert_eq!(attempt.await.unwrap(), Ok("pypi.org".into()));
    assert_eq!(started.elapsed(), Duration::from_secs(20));
    assert!(held.denied_events().is_empty(), "the flow goes on");
    let reports = held.reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].hold_until.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_snapshot_that_does_not_decide_the_request_keeps_the_hold() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("pypi.org", 443).await;
    held.send(policy(2, &[("other.org", 443)], &[], &[]));
    settle().await;
    assert!(!answer(&attempt));
    advance(HOLD).await;
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));
}

#[tokio::test(start_paused = true)]
async fn a_hold_that_times_out_ends_with_403_and_one_denied_event() {
    let mut held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("example.com", 443).await;
    advance(Duration::from_millis(59_999)).await;
    assert!(!answer(&attempt));
    advance(Duration::from_millis(1)).await;
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));

    let events = held.denied_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].verdict(), Verdict::Denied);
    assert_eq!(events[0].reason, "not-allowlisted");
    assert_eq!(held.reports().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn without_a_hold_duration_the_request_is_denied_at_once_and_reported_without_deadline() {
    let mut held = Held::new(Duration::ZERO, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("example.com", 443).await;
    assert!(answer(&attempt));
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));
    let reports = held.reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].hold_until.is_none());
    assert_eq!(held.proxy.holds.active(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_run_that_leaves_the_registry_ends_the_hold_as_unknown_source() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("pypi.org", 443).await;
    held.send(Policy::new(2, []));
    settle().await;
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));
    assert_eq!(held.denied_events()[0].reason, "unknown-source");
}

#[tokio::test(start_paused = true)]
async fn a_pod_ip_reused_by_another_run_never_decides_under_its_policy() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("pypi.org", 443).await;
    let mut reused = policy(2, &[("pypi.org", 443)], &[], &[]);
    // Same pod IP, another run whose allowlist covers the host.
    let ip: IpAddr = PEER.parse().unwrap();
    let mut sandbox = reused.sandbox(ip).unwrap().clone();
    sandbox.run_id = "run-2".into();
    reused = Policy::new(2, [(ip, sandbox)]);
    held.send(reused);
    settle().await;
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));
    assert_eq!(held.denied_events()[0].reason, "unknown-source");
}

#[tokio::test(start_paused = true)]
async fn a_refusal_that_arrives_during_the_hold_ends_it_at_once() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let denied_pair = held.connect("example.com", 443).await;
    let other_port = held.connect("example.com", 8443).await;
    let started = Instant::now();
    held.send(policy(2, &[], &[], &[("example.com", 443)]));
    settle().await;
    assert_eq!(denied_pair.await.unwrap(), Err(StatusCode::FORBIDDEN));
    assert!(!answer(&other_port), "another port was not refused");
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(held.denied_events()[0].reason, "not-allowlisted");

    held.send(policy(3, &[], &["example.com"], &[]));
    settle().await;
    assert_eq!(other_port.await.unwrap(), Err(StatusCode::FORBIDDEN));
}

#[tokio::test(start_paused = true)]
async fn an_entry_beats_a_refusal_during_the_hold() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("example.com", 443).await;
    held.send(policy(
        2,
        &[("example.com", 443)],
        &["example.com"],
        &[("example.com", 443)],
    ));
    settle().await;
    assert_eq!(attempt.await.unwrap(), Ok("example.com".into()));
}

#[tokio::test(start_paused = true)]
async fn a_snapshot_after_the_denial_is_decided_whole_by_the_hold() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let mut changes = held.proxy.policy.clone();
    let denied_under = changes.borrow_and_update().clone();
    // Arrives between the decision and the refusal check: an entry and a refusal of the pair.
    held.send(policy(
        2,
        &[("example.com", 443)],
        &[],
        &[("example.com", 443)],
    ));
    let target = Target {
        host: "example.com".into(),
        port: 443,
    };
    let attempt = Attempt {
        peer: PEER.parse().unwrap(),
        request: policy::Request::Connect {
            host: &target.host,
            port: 443,
        },
        target: &target,
    };
    let answer = held
        .proxy
        .deny_or_hold(
            &attempt,
            policy::Denial::NotAllowlisted,
            Some("run-1"),
            denied_under.as_deref(),
            changes,
            &held.root,
        )
        .await;
    assert_eq!(
        answer.ok(),
        Some("example.com".to_string()),
        "the entry wins"
    );
}

#[tokio::test(start_paused = true)]
async fn deny_rules_and_refused_pairs_are_denied_at_once_without_a_report() {
    let mut held = Held::new(
        HOLD,
        16,
        policy(1, &[], &["*.datadoghq.com"], &[("example.com", 443)]),
    );
    for (host, port) in [
        ("http-intake.logs.us5.datadoghq.com", 443),
        ("http-intake.logs.us5.datadoghq.com", 8080),
        ("example.com", 443),
    ] {
        let attempt = held.connect(host, port).await;
        assert!(answer(&attempt), "{host}:{port}");
        assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));
    }
    assert!(held.reports().is_empty());
    assert_eq!(held.proxy.holds.active(), 0);
    // The refusal is for the pair only.
    let attempt = held.connect("example.com", 80).await;
    assert!(!answer(&attempt));
    held.root.cancel();
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::SERVICE_UNAVAILABLE));
}

#[tokio::test(start_paused = true)]
async fn a_host_that_is_not_an_exact_name_is_not_held() {
    let mut held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("*.example.com", 443).await;
    assert!(answer(&attempt));
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));
    assert!(held.reports().is_empty());
    assert_eq!(held.proxy.holds.active(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_request_whose_report_cannot_be_queued_is_denied_at_once_and_the_next_is_reported() {
    let mut held = Held::new(HOLD, 1, policy(1, &[], &[], &[]));
    let first = held.connect("a.example.com", 443).await;
    assert!(!answer(&first), "the first report fits");
    let second = held.connect("b.example.com", 443).await;
    assert!(answer(&second), "the queue is full");
    assert_eq!(second.await.unwrap(), Err(StatusCode::FORBIDDEN));
    assert_eq!(held.proxy.holds.active(), 1);

    assert_eq!(held.reports().len(), 1);
    let third = held.connect("b.example.com", 443).await;
    assert!(!answer(&third), "the dropped report was not remembered");
    let reports = held.reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].host, "b.example.com");
    assert!(reports[0].hold_until.is_some());
    held.root.cancel();
    for attempt in [first, third] {
        assert_eq!(attempt.await.unwrap(), Err(StatusCode::SERVICE_UNAVAILABLE));
    }
}

#[tokio::test(start_paused = true)]
async fn overlapping_holds_end_together_at_the_first_deadline_and_share_one_report() {
    let mut held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let first = held.connect("pypi.org", 443).await;
    advance(Duration::from_secs(30)).await;
    let second = held.connect("pypi.org", 443).await;
    assert_eq!(held.reports().len(), 1, "the second joins the first hold");

    advance(Duration::from_millis(29_999)).await;
    assert!(!answer(&first) && !answer(&second));
    advance(Duration::from_millis(1)).await;
    assert_eq!(first.await.unwrap(), Err(StatusCode::FORBIDDEN));
    assert_eq!(second.await.unwrap(), Err(StatusCode::FORBIDDEN));
    assert_eq!(held.proxy.holds.active(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_entry_releases_overlapping_holds_together() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let first = held.connect("pypi.org", 443).await;
    let second = held.connect("pypi.org", 443).await;
    held.send(policy(2, &[("pypi.org", 443)], &[], &[]));
    settle().await;
    assert_eq!(first.await.unwrap(), Ok("pypi.org".into()));
    assert_eq!(second.await.unwrap(), Ok("pypi.org".into()));
}

#[tokio::test(start_paused = true)]
async fn a_retry_after_a_timed_out_hold_is_held_and_reported_again() {
    let mut held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let first = held.connect("pypi.org", 443).await;
    advance(HOLD).await;
    assert_eq!(first.await.unwrap(), Err(StatusCode::FORBIDDEN));
    advance(Duration::from_secs(5)).await;
    let retry = held.connect("pypi.org", 443).await;
    assert!(!answer(&retry));
    assert_eq!(held.reports().len(), 2);
    held.root.cancel();
    assert_eq!(retry.await.unwrap(), Err(StatusCode::SERVICE_UNAVAILABLE));
}

#[tokio::test(start_paused = true)]
async fn a_sandbox_holds_32_requests_and_the_rest_is_denied_at_once() {
    let mut held = Held::new(HOLD, 64, policy(1, &[], &[], &[]));
    let mut attempts = Vec::new();
    for i in 0..40 {
        attempts.push(held.connect(&format!("h{i}.example.com"), 443).await);
    }
    let finished = attempts.iter().filter(|a| answer(a)).count();
    assert_eq!(finished, 40 - MAX_PER_SANDBOX);
    assert_eq!(held.proxy.holds.active(), MAX_PER_SANDBOX);
    // The 8 denied at once were reported without deadline.
    let reports = held.reports();
    assert_eq!(
        reports.iter().filter(|r| r.hold_until.is_none()).count(),
        40 - MAX_PER_SANDBOX
    );

    advance(HOLD).await;
    for attempt in attempts {
        assert_eq!(attempt.await.unwrap(), Err(StatusCode::FORBIDDEN));
    }
}

#[tokio::test(start_paused = true)]
async fn a_held_request_answers_503_with_a_denied_event_when_the_proxy_stops() {
    let held = Held::new(HOLD, 16, policy(1, &[], &[], &[]));
    let attempt = held.connect("example.com", 443).await;
    held.root.cancel();
    settle().await;
    assert_eq!(attempt.await.unwrap(), Err(StatusCode::SERVICE_UNAVAILABLE));
    let events = held.denied_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].verdict(), Verdict::Denied);
    assert_eq!(events[0].reason, "not-allowlisted");
}

fn reports_of(hold: Duration) -> (Arc<DenialReports>, mpsc::Receiver<pb::Denial>) {
    let (reports, queue) = DenialReports::new(16, hold);
    (Arc::new(reports), queue)
}

/// How long one real-socket scenario may take before the test fails instead of hanging.
const SCENARIO_TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::test]
async fn a_connect_approved_during_the_hold_gets_its_tunnel_and_one_allowed_event() -> Result<()> {
    tokio::time::timeout(SCENARIO_TIMEOUT, approved_connect())
        .await
        .context("the approved CONNECT scenario timed out")?
}

async fn approved_connect() -> Result<()> {
    let (upstream, tls) = tls_echo_server("pypi.org").await?;
    let (reports, mut queue) = reports_of(HOLD);
    let harness = Harness::start_holding(
        Some(policy_of("127.0.0.1", vec![])),
        &[("pypi.org", PUBLIC_IP)],
        upstream,
        reports,
        HOLD,
    )
    .await?;
    let proxy = harness.proxy;
    let client = tokio::spawn(async move { request(proxy, &connect_head("pypi.org", 443)).await });
    let report = queue.recv().await.unwrap();
    assert!(report.hold_until.is_some());
    assert!(!client.is_finished(), "the CONNECT is held");

    harness
        .policy
        .send_replace(Some(policy_of("127.0.0.1", vec![rule("pypi.org", 443)])));
    let (stream, response) = client.await??;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let mut tls = tls.connect("pypi.org".try_into()?, stream).await?;
    tls.write_all(b"ping").await?;
    let mut echoed = [0; 4];
    tls.read_exact(&mut echoed).await?;
    assert_eq!(&echoed, b"ping");
    drop(tls);

    let event = harness.closed_event(0).await;
    assert_eq!(event.verdict(), Verdict::Allowed);
    assert_eq!(event.matched_rule, "pypi.org");
    assert_eq!(harness.events().len(), 2, "one opened and one closed event");
    Ok(())
}

#[tokio::test]
async fn plain_http_approved_during_the_hold_is_forwarded() -> Result<()> {
    tokio::time::timeout(SCENARIO_TIMEOUT, approved_plain_http())
        .await
        .context("the approved plain HTTP scenario timed out")?
}

async fn approved_plain_http() -> Result<()> {
    let (origin, mut heads) = http_origin().await?;
    let (reports, mut queue) = reports_of(HOLD);
    let harness = Harness::start_holding(
        Some(policy_of("127.0.0.1", vec![])),
        &[("deb.debian.org", PUBLIC_IP)],
        origin,
        reports,
        HOLD,
    )
    .await?;
    let proxy = harness.proxy;
    let client = tokio::spawn(async move {
        request(
            proxy,
            "GET http://deb.debian.org/ HTTP/1.1\r\nHost: deb.debian.org\r\n\r\n",
        )
        .await
    });
    queue.recv().await.unwrap();
    assert!(!client.is_finished(), "the request is held");

    harness.policy.send_replace(Some(policy_of(
        "127.0.0.1",
        vec![rule("deb.debian.org", 80)],
    )));
    let (mut stream, response) = client.await??;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let mut body = String::new();
    stream.read_to_string(&mut body).await?;
    assert_eq!(body, "hello");
    assert!(heads.recv().await.unwrap().starts_with("GET / HTTP/1.1"));
    assert_eq!(harness.closed_event(0).await.verdict(), Verdict::Allowed);
    Ok(())
}
