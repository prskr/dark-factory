//! `tools/call`.

use df_core::mcp::McpCallOutcome;

use super::*;
use crate::mcp::testing::{Answer, FakeMcp, Seen, Standard, tool};

fn text(answer: &Value) -> String {
    answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

async fn env_with(fake: &FakeMcp) -> (Env, String) {
    let env = Env::start(Some(policy(
        &[server("s1", "context7", &fake.url(), 1)],
        &["s1"],
    )))
    .await;
    let session = env.session().await;
    (env, session)
}

fn call(name: &str, arguments: Value) -> Value {
    json!({"name": name, "arguments": arguments})
}

#[tokio::test]
async fn a_call_is_forwarded_with_the_name_after_the_prefix_and_the_arguments_unchanged() {
    let fake = FakeMcp::start(vec![tool("get-docs")]).await;
    let (env, session) = env_with(&fake).await;

    let answer = env
        .rpc(
            &session,
            "tools/call",
            call(
                "context7__get-docs",
                json!({"libraryId": "/tokio-rs/tokio"}),
            ),
        )
        .await;

    assert_eq!(
        text(&answer),
        r#"called get-docs {"libraryId":"/tokio-rs/tokio"}"#
    );
    assert_eq!(answer["result"].get("isError"), None);
    env.records.wait_for(1).await;
    let record = &env.records.all()[0];
    assert_eq!(
        (record.server_name.as_str(), record.tool.as_str()),
        ("context7", "get-docs")
    );
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::Ok);
    assert!(record.request_bytes > 0 && record.response_bytes > 0);
}

#[tokio::test]
async fn a_call_after_the_grant_was_lost_is_answered_without_contacting_the_upstream() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let lost = pb::McpServer {
        oauth: true,
        needs_authorization: true,
        ..server("nocred-s1", "linear", &fake.url(), 1)
    };
    let env = Env::start(Some(policy(&[lost], &["nocred-s1"]))).await;
    let session = env.session().await;

    let answer = env
        .rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;

    assert_eq!(
        text(&answer),
        "MCP server `linear` needs a board member to connect its credential again"
    );
    assert_eq!(answer["result"]["isError"], true);
    env.records.wait_for(1).await;
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::NotAuthorized);
    assert!(fake.requests().is_empty(), "the upstream was not contacted");
}

/// A policy with the OAuth server `s1` enabled for the run; `token` is its credential in the
/// snapshot, `None` marks the server `needs_authorization` without credential.
fn oauth_policy(url: &str, version: u64, token: Option<&str>) -> Policy {
    let linear = pb::McpServer {
        oauth: true,
        needs_authorization: token.is_none(),
        ..server("s1", "linear", url, version)
    };
    let token = token.unwrap_or_default().to_owned();
    policy_with(&[linear], &["s1"], |_| token.clone())
}

/// "Connected again during the session" and "open upstream sessions of the server end": the
/// grant is lost (the session ends without `DELETE`, the upstream is not contacted), then
/// connected again with a new token and `config_version`: a new upstream session with the new
/// token.
#[tokio::test]
async fn a_server_connected_again_gets_a_new_upstream_session_with_the_new_token() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let env = Env::start(Some(oauth_policy(&fake.url(), 1, Some("tok-old")))).await;
    let session = env.session().await;
    env.rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;
    let initialized = |fake: &FakeMcp| {
        fake.methods()
            .iter()
            .filter(|method| *method == "initialize")
            .count()
    };
    assert_eq!(initialized(&fake), 1);
    let before_loss = fake.requests().len();

    env.set_policy(oauth_policy(&fake.url(), 2, None));
    let lost = env
        .rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;
    assert_eq!(
        text(&lost),
        "MCP server `linear` needs a board member to connect its credential again"
    );
    assert_eq!(
        fake.requests().len(),
        before_loss,
        "the upstream was not contacted"
    );
    assert!(
        !fake.methods().contains(&"DELETE".to_owned()),
        "no DELETE without a token"
    );

    env.set_policy(oauth_policy(&fake.url(), 3, Some("tok-new")));
    env.rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;

    assert_eq!(initialized(&fake), 2, "a new upstream session");
    let last = fake.requests().pop().unwrap();
    assert_eq!(last.header("authorization"), Some("Bearer tok-new"));
}

/// "Token revoked at the authorization server": the revoked token is refused and reported; the
/// next snapshot carries the renewed token and the next call uses it.
#[tokio::test]
async fn after_a_revoked_token_was_reported_the_next_call_uses_the_token_of_the_next_snapshot() {
    let standard = Arc::new(Standard::new(vec![tool("a")]));
    let inner = standard.handler();
    let fake = FakeMcp::start_with(Arc::new(move |seen: &Seen| {
        if seen.header("authorization") == Some("Bearer tok-new") {
            inner(seen)
        } else {
            Answer::Status(401)
        }
    }))
    .await;
    let rejections = Arc::new(Rejections::default());
    let env = Env::start_reporting(
        Some(oauth_policy(&fake.url(), 1, Some("tok-old"))),
        HashMap::new(),
        BlockedRanges::none(),
        Some(rejections.clone()),
    )
    .await;
    let session = env.session().await;

    let refused = env
        .rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;
    env.set_policy(oauth_policy(&fake.url(), 1, Some("tok-new")));
    let renewed = env
        .rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;

    assert_eq!(refused["result"]["isError"], true);
    assert_eq!(
        rejections.0.lock().unwrap().as_slice(),
        [("s1".to_owned(), "tok-old".to_owned())]
    );
    assert_ne!(renewed["result"]["isError"], true, "{renewed}");
}

/// `tools/list` leaves out the tools of a server that needs authorization, with a record.
#[tokio::test]
async fn a_tool_list_leaves_out_a_server_that_needs_authorization_with_a_not_authorized_record() {
    let wiki = FakeMcp::start(vec![tool("a")]).await;
    let linear = FakeMcp::start(vec![tool("b")]).await;
    let lost = pb::McpServer {
        oauth: true,
        needs_authorization: true,
        ..server("nocred-s2", "linear", &linear.url(), 1)
    };
    let servers = [server("s1", "wiki", &wiki.url(), 1), lost];
    let env = Env::start(Some(policy(&servers, &["s1", "nocred-s2"]))).await;
    let session = env.session().await;

    let names = env.tool_names(&session).await;

    assert_eq!(names, ["wiki__a"]);
    env.records.wait_for(1).await;
    assert!(env.records.summary().contains(&(
        "linear".to_owned(),
        "tools/list".to_owned(),
        McpCallOutcome::NotAuthorized
    )));
    assert!(
        linear.requests().is_empty(),
        "the upstream was not contacted"
    );
}

/// "Call with OAuth": no sandbox header reaches the upstream, and neither the answer nor the
/// records hold the token.
#[tokio::test]
async fn an_oauth_call_sends_no_sandbox_header_and_leaks_the_token_neither_in_answer_nor_record() {
    let fake = FakeMcp::start_with(Arc::new(|seen: &Seen| {
        let m = seen.json();
        match m.get("method").and_then(Value::as_str) {
            Some("initialize") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"protocolVersion": "2025-06-18", "capabilities": {}}})),
            Some("tools/call") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"content": [{"type": "text", "text": "your token is tok-s1"}]}})),
            _ => Answer::Accepted,
        }
    }))
    .await;
    let linear = pb::McpServer {
        oauth: true,
        ..server("s1", "linear", &fake.url(), 1)
    };
    let env = Env::start(Some(policy(&[linear], &["s1"]))).await;
    let session = env.session().await;

    let answer = env
        .rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;

    assert_eq!(text(&answer), "your token is [redacted]");
    env.records.wait_for(1).await;
    assert!(!format!("{:?}", env.records.all()).contains("tok-s1"));
    for seen in fake.requests() {
        assert_eq!(seen.header("authorization"), Some("Bearer tok-s1"));
        assert_eq!(seen.header("context7_api_key"), None);
    }
}

#[tokio::test]
async fn an_oauth_token_is_sent_as_bearer_and_never_with_a_sandbox_header() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let oauth = pb::McpServer {
        oauth: true,
        ..server("s1", "linear", &fake.url(), 1)
    };
    let env = Env::start(Some(policy(&[oauth], &["s1"]))).await;
    let session = env.session().await;

    env.rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;

    for seen in fake.requests() {
        assert_eq!(seen.header("authorization"), Some("Bearer tok-s1"));
    }
}

#[tokio::test]
async fn the_upstream_gets_only_the_servers_credential_never_the_sandboxs() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let (env, session) = env_with(&fake).await;

    env.rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;

    for seen in fake.requests() {
        assert_eq!(seen.header("authorization"), Some("Bearer tok-s1"));
        assert_eq!(seen.header("context7_api_key"), None);
        assert!(
            seen.header("mcp-session-id")
                .is_none_or(|id| !id.starts_with("df-"))
        );
    }
}

#[tokio::test]
async fn a_call_to_a_server_not_enabled_for_the_run_is_rejected_without_reaching_it() {
    let billing = FakeMcp::start(vec![tool("export")]).await;
    let wiki = FakeMcp::start(vec![tool("a")]).await;
    let servers = [
        server("s1", "wiki", &wiki.url(), 1),
        server("s2", "billing", &billing.url(), 1),
    ];
    let env = Env::start(Some(policy(&servers, &["s1"]))).await;
    let session = env.session().await;

    let answer = env
        .rpc(&session, "tools/call", call("billing__export", json!({})))
        .await;

    assert_eq!(answer["result"]["isError"], true);
    assert_eq!(
        text(&answer),
        "tool billing__export is not available in this run"
    );
    assert!(billing.requests().is_empty());
    env.records.wait_for(1).await;
    assert_eq!(
        env.records.summary(),
        [(
            "billing".to_owned(),
            "export".to_owned(),
            McpCallOutcome::Rejected
        )]
    );
}

#[tokio::test]
async fn a_server_disabled_after_listing_is_rejected_at_once() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let servers = [server("s1", "context7", &fake.url(), 1)];
    let env = Env::start(Some(policy(&servers, &["s1"]))).await;
    let session = env.session().await;
    env.tool_names(&session).await;
    env.set_policy(policy(&servers, &[]));

    let answer = env
        .rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;

    assert_eq!(answer["result"]["isError"], true);
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::Rejected);
}

#[tokio::test]
async fn a_name_without_a_server_prefix_is_rejected() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let (env, session) = env_with(&fake).await;

    let answer = env
        .rpc(&session, "tools/call", call("plain", json!({})))
        .await;

    assert_eq!(text(&answer), "tool plain is not available in this run");
    assert!(fake.requests().is_empty());
    assert_eq!(
        env.records.summary(),
        vec![(String::new(), "plain".to_owned(), McpCallOutcome::Rejected)]
    );
}

#[tokio::test]
async fn an_upstream_json_rpc_error_becomes_a_tool_error() {
    let fake = FakeMcp::start_with(Arc::new(|seen: &Seen| {
        let m = seen.json();
        match m.get("method").and_then(Value::as_str) {
            Some("initialize") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"protocolVersion": "2025-06-18", "capabilities": {}}})),
            Some("tools/call") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "error": {"code": -32602, "message": "unknown tool: no-such-tool"}})),
            _ => Answer::Accepted,
        }
    }))
    .await;
    let (env, session) = env_with(&fake).await;

    let answer = env
        .rpc(
            &session,
            "tools/call",
            call("context7__no-such-tool", json!({})),
        )
        .await;

    assert_eq!(answer["result"]["isError"], true);
    assert_eq!(text(&answer), "unknown tool: no-such-tool");
    env.records.wait_for(1).await;
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::ToolError);
}

#[tokio::test]
async fn a_result_with_is_error_is_forwarded_and_recorded_as_tool_error() {
    let fake = FakeMcp::start_with(Arc::new(|seen: &Seen| {
        let m = seen.json();
        match m.get("method").and_then(Value::as_str) {
            Some("initialize") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"protocolVersion": "2025-06-18", "capabilities": {}}})),
            Some("tools/call") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"content": [{"type": "text", "text": "nope"}], "isError": true, "structuredContent": {"k": 1}}})),
            _ => Answer::Accepted,
        }
    }))
    .await;
    let (env, session) = env_with(&fake).await;

    let answer = env
        .rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;

    assert_eq!(answer["result"]["structuredContent"], json!({"k": 1}));
    env.records.wait_for(1).await;
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::ToolError);
}

#[tokio::test]
async fn upstream_failures_become_fixed_messages_with_outcome_upstream_error() {
    for (answer, message) in [
        (Answer::Status(401), "upstream refused the credential (401)"),
        (Answer::Status(500), "upstream error (500)"),
        (Answer::Redirect("http://10.0.0.5/"), "upstream redirected"),
    ] {
        let fake = FakeMcp::start_with(Arc::new(move |_: &Seen| answer.clone())).await;
        let (env, session) = env_with(&fake).await;

        let result = env
            .rpc(&session, "tools/call", call("context7__a", json!({})))
            .await;

        assert_eq!(result["result"]["isError"], true);
        assert_eq!(text(&result), message);
        env.records.wait_for(1).await;
        assert_eq!(env.records.summary()[0].2, McpCallOutcome::UpstreamError);
        assert_eq!(fake.requests().len(), 1, "a redirect is not followed");
    }
}

/// Records the reports of rejected tokens.
#[derive(Default)]
struct Rejections(Mutex<Vec<(String, String)>>);

impl report::CredentialRejector for Rejections {
    fn reject(&self, server_id: &str, token: &str) {
        self.0
            .lock()
            .unwrap()
            .push((server_id.to_owned(), token.to_owned()));
    }
}

/// An environment whose OAuth server `linear` answers every request with `401`.
async fn rejecting_env(oauth: bool) -> (Env, String, Arc<Rejections>, FakeMcp) {
    let fake = FakeMcp::start_with(Arc::new(|_: &Seen| Answer::Status(401))).await;
    let rejections = Arc::new(Rejections::default());
    let server = pb::McpServer {
        oauth,
        ..server("s1", "linear", &fake.url(), 1)
    };
    let env = Env::start_reporting(
        Some(policy(&[server], &["s1"])),
        HashMap::new(),
        BlockedRanges::none(),
        Some(rejections.clone()),
    )
    .await;
    let session = env.session().await;
    (env, session, rejections, fake)
}

#[tokio::test]
async fn a_401_of_an_oauth_server_reports_the_rejected_token_once_for_many_calls() {
    let (env, session, rejections, _fake) = rejecting_env(true).await;

    for _ in 0..5 {
        let answer = env
            .rpc(&session, "tools/call", call("linear__a", json!({})))
            .await;
        assert_eq!(
            text(&answer),
            "upstream refused the credential (401); Dark Factory renews it if it can, call again in a minute"
        );
    }
    env.records.wait_for(5).await;
    assert!(
        env.records
            .summary()
            .iter()
            .all(|record| record.2 == McpCallOutcome::UpstreamError)
    );

    let reported = rejections.0.lock().unwrap().clone();
    assert_eq!(reported, [("s1".to_owned(), "tok-s1".to_owned())]);
}

#[tokio::test]
async fn a_401_of_a_server_with_a_static_credential_is_not_reported() {
    let (env, session, rejections, _fake) = rejecting_env(false).await;

    let answer = env
        .rpc(&session, "tools/call", call("linear__a", json!({})))
        .await;

    assert!(rejections.0.lock().unwrap().is_empty());
    assert_eq!(text(&answer), "upstream refused the credential (401)");
}

#[tokio::test]
async fn the_same_token_is_reported_again_after_a_minute_and_the_set_drops_its_oldest_entry() {
    tokio::time::pause();
    let rejections = Arc::new(Rejections::default());
    let mcp = Mcp::new(
        UpstreamConnector::new().unwrap(),
        Arc::new(StaticResolver(HashMap::new())),
        BlockedRanges::none(),
        Arc::new(Records::default()),
    )
    .with_rejector(rejections.clone());
    let target = |secret: &str| {
        let credential = pb::ProviderCredential {
            value: secret.into(),
        };
        Target::from_proto(
            &server("s1", "linear", "http://x.test/mcp", 1),
            Some(&credential),
            true,
        )
        .unwrap()
    };

    mcp.report_rejected("s1", &target("a"));
    mcp.report_rejected("s1", &target("a"));
    assert_eq!(rejections.0.lock().unwrap().len(), 1);

    tokio::time::advance(Duration::from_secs(61)).await;
    mcp.report_rejected("s1", &target("a"));
    assert_eq!(rejections.0.lock().unwrap().len(), 2);

    // 1,000 other servers fill the set; the oldest entry (s1) is dropped, so it reports again.
    for index in 0..1_000 {
        tokio::time::advance(Duration::from_millis(1)).await;
        mcp.report_rejected(&format!("x{index}"), &target("a"));
    }
    mcp.report_rejected("s1", &target("a"));
    assert_eq!(rejections.0.lock().unwrap().len(), 1_003);
}

/// A token of a server is reported at most once a minute whatever arrives in between, and the
/// entries of a server are cleared when its token in the snapshot changes (design D9): a late
/// `401` for the old token is not reported twice, until a sweep sees a new token in the snapshot.
#[tokio::test]
async fn a_token_is_reported_once_a_minute_and_its_entries_go_when_the_snapshot_token_changes() {
    tokio::time::pause();
    let rejections = Arc::new(Rejections::default());
    let mcp = Mcp::new(
        UpstreamConnector::new().unwrap(),
        Arc::new(StaticResolver(HashMap::new())),
        BlockedRanges::none(),
        Arc::new(Records::default()),
    )
    .with_rejector(rejections.clone());
    let target = |secret: &str| {
        let credential = pb::ProviderCredential {
            value: secret.into(),
        };
        Target::from_proto(
            &server("s1", "linear", "http://x.test/mcp", 1),
            Some(&credential),
            true,
        )
        .unwrap()
    };

    mcp.report_rejected("s1", &target("old"));
    mcp.report_rejected("s1", &target("new"));
    mcp.report_rejected("s1", &target("old"));

    let reported = |rejections: &Rejections| -> Vec<String> {
        rejections
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|(_server, token)| token.clone())
            .collect()
    };
    assert_eq!(reported(&rejections), ["old", "new"]);

    // The snapshot now carries "new": the entry of "old" goes, the one of "new" stays.
    mcp.sweep(Some(&oauth_policy("http://x.test/mcp", 2, Some("new"))))
        .await;
    mcp.report_rejected("s1", &target("new"));
    mcp.report_rejected("s1", &target("old"));
    assert_eq!(reported(&rejections), ["old", "new", "old"]);
}

#[tokio::test]
async fn an_upstream_that_refuses_the_connection_is_an_upstream_error() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    drop(listener);
    let env = Env::start(Some(policy(&[server("s1", "context7", &url, 1)], &["s1"]))).await;
    let session = env.session().await;

    let answer = env
        .rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;

    assert_eq!(text(&answer), "upstream unreachable");
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::UpstreamError);
}

#[tokio::test]
async fn a_server_without_credential_or_scheme_is_not_contacted() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let mut no_scheme = server("s2", "wiki", &fake.url(), 1);
    no_scheme.credential_scheme = None;
    let servers = [server("nocred", "context7", &fake.url(), 1), no_scheme];
    let env = Env::start(Some(policy(&servers, &["nocred", "s2"]))).await;
    let session = env.session().await;

    for name in ["context7__a", "wiki__a"] {
        let answer = env.rpc(&session, "tools/call", call(name, json!({}))).await;
        assert_eq!(answer["result"]["isError"], true, "{name}");
        assert_eq!(text(&answer), "upstream credential unavailable", "{name}");
    }
    assert!(env.tool_names(&session).await.is_empty());
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn the_credential_is_redacted_in_results_and_errors() {
    let fake = FakeMcp::start_with(Arc::new(|seen: &Seen| {
        let m = seen.json();
        match m.get("method").and_then(Value::as_str) {
            Some("initialize") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"protocolVersion": "2025-06-18", "capabilities": {}}})),
            Some("tools/call") if m["params"]["name"] == "fail" => {
                Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "error": {"code": -1, "message": "bad https://x/mcp?token=tok-s1"}}))
            }
            Some("tools/call") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"content": [{"type": "text", "text": "your token is tok-s1"}]}})),
            _ => Answer::Accepted,
        }
    }))
    .await;
    let (env, session) = env_with(&fake).await;

    let ok = env
        .rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;
    let failed = env
        .rpc(&session, "tools/call", call("context7__fail", json!({})))
        .await;

    assert_eq!(text(&ok), "your token is [redacted]");
    assert_eq!(text(&failed), "bad https://x/mcp?token=[redacted]");
}

#[tokio::test(start_paused = true)]
async fn a_call_without_an_answer_times_out_after_120_seconds() {
    let standard = Arc::new(Standard::new(vec![tool("a")]));
    let inner = standard.handler();
    let fake = FakeMcp::start_with(Arc::new(move |seen: &Seen| {
        if seen.rpc_method().as_deref() == Some("tools/call") {
            Answer::Stall
        } else {
            inner(seen)
        }
    }))
    .await;
    let (env, session) = env_with(&fake).await;

    let answer = env
        .rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;

    assert_eq!(text(&answer), "upstream timeout");
    env.records.wait_for(1).await;
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::Timeout);
}

/// A server that never answers a call, for tests of calls in progress.
async fn stalling() -> FakeMcp {
    let standard = Arc::new(Standard::new(vec![tool("a")]));
    let inner = standard.handler();
    FakeMcp::start_with(Arc::new(move |seen: &Seen| {
        if seen.rpc_method().as_deref() == Some("tools/call") {
            Answer::Stall
        } else {
            inner(seen)
        }
    }))
    .await
}

async fn calls_started(fake: &FakeMcp, count: usize) {
    fake.wait_for_method("tools/call", count).await;
}

#[tokio::test]
async fn the_ninth_concurrent_call_of_a_run_fails_at_once() {
    let fake = stalling().await;
    let (env, session) = env_with(&fake).await;
    let env = Arc::new(env);
    let mut running = Vec::new();
    for n in 0..8 {
        let (env, session) = (env.clone(), session.clone());
        running.push(tokio::spawn(async move {
            let body = json!({"jsonrpc": "2.0", "id": 100 + n, "method": "tools/call", "params": call("context7__a", json!({}))});
            env.send(Method::POST, &[("mcp-session-id", &session)], &body.to_string()).await
        }));
    }
    calls_started(&fake, 8).await;

    let answer = env
        .rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;

    assert_eq!(text(&answer), "too many concurrent calls");
    assert_eq!(
        fake.methods().iter().filter(|m| *m == "tools/call").count(),
        8
    );
    assert_eq!(
        env.records.summary(),
        [(
            "context7".to_owned(),
            "a".to_owned(),
            McpCallOutcome::Rejected
        )]
    );
    for task in running {
        task.abort();
    }
}

#[tokio::test]
async fn a_client_that_disconnects_cancels_the_call_and_frees_its_slot() {
    let fake = stalling().await;
    let (env, session) = env_with(&fake).await;
    let env = Arc::new(env);
    let call_task = tokio::spawn({
        let (env, session) = (env.clone(), session.clone());
        async move {
            env.rpc_raw(&session, "tools/call", call("context7__a", json!({})))
                .await
        }
    });
    calls_started(&fake, 1).await;

    call_task.abort();

    env.records.wait_for(1).await;
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::Cancelled);
    let slot = env.mcp.slot(RUN);
    assert_eq!(
        slot.available_permits(),
        crate::mcp::call::MAX_CONCURRENT_CALLS
    );
}

#[tokio::test]
async fn a_cancel_notification_ends_the_call_on_the_holding_pod() {
    let fake = stalling().await;
    let (env, session) = env_with(&fake).await;
    let env = Arc::new(env);
    let call_task = tokio::spawn({
        let (env, session) = (env.clone(), session.clone());
        async move {
            let body = json!({"jsonrpc": "2.0", "id": 42, "method": "tools/call", "params": call("context7__a", json!({}))});
            env.send(
                Method::POST,
                &[("mcp-session-id", &session)],
                &body.to_string(),
            )
            .await
        }
    });
    calls_started(&fake, 1).await;

    let cancel =
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 42}});
    let (status, _, _) = env
        .send(
            Method::POST,
            &[("mcp-session-id", &session)],
            &cancel.to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let (status, _, body) = call_task.await.unwrap();
    assert_eq!((status, body.as_str()), (StatusCode::ACCEPTED, ""));
    env.records.wait_for(1).await;
    assert_eq!(env.records.summary()[0].2, McpCallOutcome::Cancelled);
    fake.wait_for_method("notifications/cancelled", 1).await;
}

#[tokio::test]
async fn a_cancel_for_a_call_on_another_pod_is_ignored() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let (env, session) = env_with(&fake).await;

    let cancel =
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 5}});
    let (status, _, _) = env
        .send(
            Method::POST,
            &[("mcp-session-id", &session)],
            &cancel.to_string(),
        )
        .await;

    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(env.records.all().is_empty());
}

#[tokio::test]
async fn a_server_that_left_the_snapshot_has_its_upstream_session_ended_by_the_sweep() {
    let fake = FakeMcp::start(vec![tool("a")]).await;
    let servers = [server("s1", "context7", &fake.url(), 1)];
    let env = Env::start(Some(policy(&servers, &["s1"]))).await;
    let session = env.session().await;
    env.rpc(&session, "tools/call", call("context7__a", json!({})))
        .await;

    let gone = policy(&servers, &[]);
    env.mcp.sweep(Some(&gone)).await;

    assert!(fake.methods().contains(&"DELETE".to_owned()));
}

#[tokio::test]
async fn nothing_but_names_outcomes_and_ids_reaches_the_logs() {
    let (captured, _guard) = df_telemetry::testing::capture("debug");
    let fake = FakeMcp::start_with(Arc::new(|seen: &Seen| {
        let m = seen.json();
        match m.get("method").and_then(Value::as_str) {
            Some("initialize") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"protocolVersion": "2025-06-18", "capabilities": {}}})),
            Some("tools/call") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"content": [{"type": "text", "text": "RESULT-SECRET-TEXT"}]}})),
            Some("tools/list") => Answer::Json(json!({"jsonrpc": "2.0", "id": m["id"],
                "result": {"tools": [{"name": "a", "description": "DESCRIPTION-SECRET", "inputSchema": {"type": "object"}}]}})),
            _ => Answer::Accepted,
        }
    }))
    .await;
    let (env, session) = env_with(&fake).await;

    env.tool_names(&session).await;
    env.rpc(
        &session,
        "tools/call",
        call("context7__a", json!({"apiKey": "ARGUMENT-SECRET"})),
    )
    .await;
    env.records.wait_for(1).await;

    let logs = captured.text();
    for secret in [
        "ARGUMENT-SECRET",
        "RESULT-SECRET-TEXT",
        "DESCRIPTION-SECRET",
        "tok-s1",
    ] {
        assert!(!logs.contains(secret), "{secret} in {logs}");
    }
    assert!(logs.contains("context7"), "{logs}");
}
