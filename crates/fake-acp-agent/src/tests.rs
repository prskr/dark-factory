//! Integration and unit tests for `fake-acp-agent`.

#![expect(
    clippy::too_many_lines,
    reason = "scenario tests set up and check a whole run"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    ContentBlock, ContentChunk, InitializeRequest, NewSessionRequest, PlanEntryStatus,
    PromptRequest, SessionNotification, SessionUpdate, StopReason, TextContent,
};
use agent_client_protocol::{Channel, Client};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Mutex, Notify};

use crate::agent::{AgentState, build_agent, fetch_attempt_limit, sleep_unless_cancelled};
use crate::script::Script;

#[test]
fn test_script_yaml_parsing() {
    let yaml = r#"
sessions:
  new:
    - - say: "Hello from fake agent"
      - think: "Planning next steps"
      - tool_call:
          id: "call_42"
          title: "Inspect workspace"
          output: "ok"
      - plan:
          entries:
            - content: "Step 1"
              status: completed
      - end: end_turn
  loaded:
    - - say: "Resumed session turn"
      - end: end_turn
"#;

    let script = Script::from_yaml_str(yaml).expect("should parse valid YAML script");
    assert_eq!(script.sessions.new.len(), 1);
    assert_eq!(script.sessions.new[0].steps.len(), 5);
    assert_eq!(script.sessions.loaded.len(), 1);
    assert_eq!(script.sessions.loaded[0].steps.len(), 2);
}

#[test]
fn shipped_scripts_parse() {
    let demo = Script::from_yaml_str(include_str!("../scripts/demo.yaml")).unwrap();
    assert_eq!(demo.sessions.new.len(), 1);
    assert_eq!(demo.sessions.loaded.len(), 1);
    let limited = Script::from_yaml_str(include_str!("../scripts/rate-limit.yaml")).unwrap();
    assert!(matches!(
        limited.sessions.new[0].steps.last(),
        Some(crate::script::Step::End(
            crate::script::EndStep::RateLimited(_)
        ))
    ));
    let retry_after = |script: &Script| match script.sessions.new[0].steps.last() {
        Some(crate::script::Step::End(crate::script::EndStep::RateLimited(step))) => {
            step.retry_after_seconds
        }
        other => panic!("not a rate limit: {other:?}"),
    };
    assert_eq!(retry_after(&limited), Some(60));
    let short = Script::from_yaml_str(include_str!("../scripts/rate-limit-short.yaml")).unwrap();
    assert_eq!(retry_after(&short), Some(5), "a few seconds, not a minute");
    assert_eq!(short.sessions.loaded.len(), limited.sessions.loaded.len());
    let network = Script::from_yaml_str(include_str!("../scripts/network-access.yaml")).unwrap();
    assert!(
        network.sessions.new[0]
            .steps
            .iter()
            .any(|step| matches!(step, crate::script::Step::Fetch(_)))
    );
    // The decision message is the next prompt of the same session, not a resumed one; only the
    // second blocking question's answer starts a resumed run.
    assert_eq!(network.sessions.new.len(), 2);
    assert_eq!(network.sessions.loaded.len(), 1);
    // The fix turn answers the `push.rejected` message in the same or in a resumed session.
    let secret = Script::from_yaml_str(include_str!("../scripts/push-secret.yaml")).unwrap();
    assert_eq!(secret.sessions.new.len(), 2);
    assert_eq!(secret.sessions.loaded, secret.sessions.new[1..]);
    let protected = Script::from_yaml_str(include_str!("../scripts/push-protected.yaml")).unwrap();
    assert_eq!(protected.sessions.new.len(), 1);
    let hidden = Script::from_yaml_str(include_str!("../scripts/push-hidden.yaml")).unwrap();
    assert_eq!(hidden.sessions.new.len(), 1);
    let landlock = Script::from_yaml_str(include_str!("../scripts/landlock.yaml")).unwrap();
    assert_eq!(landlock.sessions.new.len(), 1);
    let delegation = Script::from_yaml_str(include_str!("../scripts/delegation.yaml")).unwrap();
    assert_eq!(delegation.sessions.new.len(), 4);
    assert_eq!(delegation.sessions.loaded.len(), 4);
    assert_eq!(delegation.sessions.new[0], delegation.sessions.loaded[3]);
    let chat = Script::from_yaml_str(include_str!("../scripts/chat.yaml")).unwrap();
    assert_eq!(chat.sessions.new.len(), 4);
    assert_eq!(chat.sessions.loaded.len(), 4);
    assert_eq!(chat.sessions.new[0], chat.sessions.loaded[3]);
    let research = Script::from_yaml_str(include_str!("../scripts/research.yaml")).unwrap();
    assert_eq!(research.sessions.new.len(), 3);
    assert_eq!(research.sessions.loaded.len(), 3);
    let webhook = Script::from_yaml_str(include_str!("../scripts/webhook.yaml")).unwrap();
    assert_eq!(webhook.sessions.new.len(), 1);
    assert_eq!(webhook.sessions.loaded.len(), 1);
    let existing_branch =
        Script::from_yaml_str(include_str!("../scripts/existing-branch.yaml")).unwrap();
    assert_eq!(existing_branch.sessions.new.len(), 1);
    assert_eq!(
        existing_branch.sessions.new,
        existing_branch.sessions.loaded
    );
}

#[tokio::test]
async fn a_shell_command_returns_its_stdout() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        crate::agent::run_shell("echo found", dir.path()).await,
        "found\n"
    );
}

#[tokio::test]
async fn a_failing_shell_command_returns_nothing() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        crate::agent::run_shell("echo no; exit 1", dir.path()).await,
        ""
    );
}

#[test]
fn the_hidden_path_script_has_a_say_shell_step() {
    let script = Script::from_yaml_str(include_str!("../scripts/push-hidden.yaml")).unwrap();

    assert!(
        script.sessions.new[0]
            .steps
            .iter()
            .any(|step| matches!(step, crate::script::Step::SayShell(_)))
    );
}

#[tokio::test]
async fn test_scripted_turn_produces_expected_updates_and_stop_reason() {
    let yaml = r#"
sessions:
  new:
    - - say: "Hello from fake agent"
      - think: "Thinking deeply"
      - tool_call:
          id: "call_1"
          title: "Run diagnostic"
          output: { "status": "all green" }
      - plan:
          entries:
            - content: "Initial task"
              status: completed
      - end: end_turn
"#;

    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(Mutex::new(AgentState::new(
        script,
        temp_dir.path().to_path_buf(),
    )));

    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();

    let updates = Arc::new(Mutex::new(Vec::new()));
    let updates_cb = Arc::clone(&updates);

    let client = Client.v1().on_receive_notification(
        async move |notification: SessionNotification,
                    _cx: ConnectionTo<agent_client_protocol::role::acp::Agent>| {
            updates_cb.lock().await.push(notification.update);
            Ok(())
        },
        agent_client_protocol::on_receive_notification!(),
    );

    // Run client and agent connected over duplex in-memory channel
    let client_task = tokio::spawn(async move {
        client
            .connect_with(transport, async move |cx| {
                // 1. Initialize
                let init_res = cx
                    .send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("initialize failed");
                assert_eq!(init_res.protocol_version, ProtocolVersion::V1);

                // 2. New session
                let new_session_res = cx
                    .send_request(NewSessionRequest::new(temp_dir.path().to_path_buf()))
                    .block_task()
                    .await
                    .expect("new session failed");
                let session_id = new_session_res.session_id;

                // 3. Prompt turn
                let prompt_res = cx
                    .send_request(PromptRequest::new(
                        session_id.clone(),
                        vec![ContentBlock::Text(TextContent::new("Hello agent"))],
                    ))
                    .block_task()
                    .await
                    .expect("prompt turn failed");

                assert_eq!(prompt_res.stop_reason, StopReason::EndTurn);

                Ok(())
            })
            .await
    });

    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res
        .expect("client task panicked")
        .expect("client run failed");

    let received = updates.lock().await.clone();
    assert_eq!(received.len(), 5, "Expected 5 updates emitted during turn");

    // 1. Agent text chunk
    match &received[0] {
        SessionUpdate::AgentMessageChunk(ContentChunk { content, .. }) => match content {
            ContentBlock::Text(TextContent { text, .. }) => {
                assert_eq!(text, "Hello from fake agent");
            }
            other => panic!("Expected text content block, got: {other:?}"),
        },
        other => panic!("Expected AgentMessageChunk, got: {other:?}"),
    }

    // 2. Agent thought chunk
    match &received[1] {
        SessionUpdate::AgentThoughtChunk(ContentChunk { content, .. }) => match content {
            ContentBlock::Text(TextContent { text, .. }) => {
                assert_eq!(text, "Thinking deeply");
            }
            other => panic!("Expected thought content block, got: {other:?}"),
        },
        other => panic!("Expected AgentThoughtChunk, got: {other:?}"),
    }

    // 3. Tool call
    match &received[2] {
        SessionUpdate::ToolCall(call) => {
            assert_eq!(call.tool_call_id.0.as_ref(), "call_1");
            assert_eq!(call.title, "Run diagnostic");
        }
        other => panic!("Expected ToolCall, got: {other:?}"),
    }

    // 4. Tool call update
    match &received[3] {
        SessionUpdate::ToolCallUpdate(update) => {
            assert_eq!(update.tool_call_id.0.as_ref(), "call_1");
            assert_eq!(
                update.fields.status,
                Some(agent_client_protocol::v1::schema::ToolCallStatus::Completed)
            );
        }
        other => panic!("Expected ToolCallUpdate, got: {other:?}"),
    }

    // 5. Plan
    match &received[4] {
        SessionUpdate::Plan(plan) => {
            assert_eq!(plan.entries.len(), 1);
            assert_eq!(plan.entries[0].content, "Initial task");
            assert_eq!(plan.entries[0].status, PlanEntryStatus::Completed);
        }
        other => panic!("Expected Plan, got: {other:?}"),
    }
}

#[tokio::test]
async fn test_scenario_commit_in_a_turn() {
    let temp_repo = tempfile::tempdir().expect("tempdir");
    let repo_path = temp_repo.path();

    // Set up a git repository in repo_path
    let run_cmd = |cmd: &str| {
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .current_dir(repo_path)
            .status()
            .expect("cmd failed");
        assert!(status.success(), "Command failed: {cmd}");
    };

    run_cmd("git init -b main");
    run_cmd("git config user.name 'Test Runner'");
    run_cmd("git config user.email 'test@example.org'");
    run_cmd("git config commit.gpgsign false");

    let yaml = r#"
sessions:
  new:
    - - shell: "echo x > a.txt && git add a.txt && git commit --no-gpg-sign -m add"
      - end: end_turn
"#;

    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(Mutex::new(AgentState::new(
        script,
        temp_session.path().to_path_buf(),
    )));

    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();

    let repo_path_buf = repo_path.to_path_buf();
    let client_task = tokio::spawn(async move {
        Client
            .v1()
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");

                let new_session = cx
                    .send_request(NewSessionRequest::new(repo_path_buf))
                    .block_task()
                    .await
                    .expect("new session");

                let res = cx
                    .send_request(PromptRequest::new(
                        new_session.session_id,
                        vec![ContentBlock::Text(TextContent::new("make a commit"))],
                    ))
                    .block_task()
                    .await
                    .expect("prompt");

                assert_eq!(res.stop_reason, StopReason::EndTurn);
                Ok(())
            })
            .await
    });

    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");

    // Verify commit exists in repository
    let git_log = std::process::Command::new("git")
        .args(["log", "-1", "--pretty=%B"])
        .current_dir(repo_path)
        .output()
        .expect("git log");
    assert!(git_log.status.success());
    let log_msg = String::from_utf8_lossy(&git_log.stdout);
    assert!(log_msg.contains("add"));
}

/// Plays the first turn of `yaml` with the stdio MCP server `factory` that runs the shell script
/// `mock_body`, and returns the session updates of the turn.
async fn play_with_mock_mcp(yaml: &str, mock_body: &str) -> Vec<SessionUpdate> {
    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(Mutex::new(AgentState::new(
        script,
        temp_session.path().to_path_buf(),
    )));

    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();

    let updates = Arc::new(Mutex::new(Vec::new()));
    let updates_cb = Arc::clone(&updates);

    let client = Client.v1().on_receive_notification(
        async move |notification: SessionNotification,
                    _cx: ConnectionTo<agent_client_protocol::role::acp::Agent>| {
            updates_cb.lock().await.push(notification.update);
            Ok(())
        },
        agent_client_protocol::on_receive_notification!(),
    );

    let mock_script = temp_session.path().join("mock_mcp.sh");
    std::fs::write(&mock_script, mock_body).expect("write mock script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mock_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
    }

    let client_task = tokio::spawn(async move {
        client
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");

                let stdio_server =
                    agent_client_protocol::v1::schema::McpServerStdio::new("factory", mock_script);

                let mut new_session_req = NewSessionRequest::new(temp_session.path().to_path_buf());
                new_session_req.mcp_servers =
                    vec![agent_client_protocol::v1::schema::McpServer::Stdio(
                        stdio_server,
                    )];

                let new_session = cx
                    .send_request(new_session_req)
                    .block_task()
                    .await
                    .expect("new session");

                let res = cx
                    .send_request(PromptRequest::new(
                        new_session.session_id,
                        vec![ContentBlock::Text(TextContent::new("call tool"))],
                    ))
                    .block_task()
                    .await
                    .expect("prompt");

                assert_eq!(res.stop_reason, StopReason::EndTurn);
                Ok(())
            })
            .await
    });

    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");

    updates.lock().await.clone()
}

/// Text of the first content block of a `ToolCallUpdate`.
fn tool_result_text(update: &SessionUpdate) -> String {
    let SessionUpdate::ToolCallUpdate(update) = update else {
        panic!("Expected ToolCallUpdate, got: {update:?}");
    };
    match update.fields.content.as_deref() {
        Some(
            [
                agent_client_protocol::v1::schema::ToolCallContent::Content(c),
                ..,
            ],
        ) => match &c.content {
            ContentBlock::Text(t) => t.text.clone(),
            other => panic!("Expected Text block, got: {other:?}"),
        },
        other => panic!("Expected content, got: {other:?}"),
    }
}

#[tokio::test]
async fn test_scenario_factory_tool_call() {
    let yaml = r#"
sessions:
  new:
    - - mcp:
          server: factory
          tool: report_progress
          args:
            summary: "tests pass"
      - end: end_turn
"#;
    let mock_body = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(echo "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *initialize*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"factory\",\"version\":\"1.0\"}}}"
      ;;
    *notifications/initialized*)
      ;;
    *tools/call*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"tests pass\"}],\"isError\":false}}"
      ;;
  esac
done
"#;

    let received = play_with_mock_mcp(yaml, mock_body).await;
    assert_eq!(received.len(), 2, "Expected ToolCall and ToolCallUpdate");

    match &received[0] {
        SessionUpdate::ToolCall(call) => {
            assert_eq!(call.title, "mcp__factory__report_progress");
            assert_eq!(call.name.as_deref(), Some("mcp__factory__report_progress"));
        }
        other => panic!("Expected ToolCall, got: {other:?}"),
    }

    match &received[1] {
        SessionUpdate::ToolCallUpdate(update) => {
            assert_eq!(
                update.fields.status,
                Some(agent_client_protocol::v1::schema::ToolCallStatus::Completed)
            );
        }
        other => panic!("Expected ToolCallUpdate, got: {other:?}"),
    }
    let text = tool_result_text(&received[1]);
    assert!(
        text.contains("tests pass"),
        "Expected result to mention 'tests pass', got: {text}"
    );
}

#[tokio::test]
async fn saved_result_value_is_passed_to_a_later_call_of_the_turn() {
    let yaml = r#"
sessions:
  new:
    - - mcp:
          server: factory
          tool: read_pull_request_feedback
          save:
            thread: /threads/0/id
      - mcp:
          server: factory
          tool: comment_on_pull_request
          args:
            body: "Done"
            thread: "${thread}"
      - end: end_turn
"#;
    // Answers the read with a thread id and the reply by whether it got that id.
    let mock_body = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(echo "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *initialize*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"factory\",\"version\":\"1.0\"}}}"
      ;;
    *notifications/initialized*)
      ;;
    *read_pull_request_feedback*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"feedback\"}],\"structuredContent\":{\"threads\":[{\"id\":\"7:a.txt:1\"}]},\"isError\":false}}"
      ;;
    *'"thread":"7:a.txt:1"'*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"replied in the thread\"}],\"isError\":false}}"
      ;;
    *tools/call*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"wrong thread\"}],\"isError\":true}}"
      ;;
  esac
done
"#;

    let received = play_with_mock_mcp(yaml, mock_body).await;

    assert_eq!(received.len(), 4, "two ToolCall/ToolCallUpdate pairs");
    let reply = tool_result_text(&received[3]);
    assert!(reply.contains("replied in the thread"), "{reply}");
}

#[tokio::test]
async fn a_shell_value_is_passed_to_a_later_call_of_the_turn() {
    let yaml = r#"
sessions:
  new:
    - - shell_var:
          shell: "echo abc123"
          save: sha
      - mcp:
          server: factory
          tool: read_ci_status
          args:
            ref: "${sha}"
      - end: end_turn
"#;
    let mock_body = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(echo "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *initialize*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"factory\",\"version\":\"1.0\"}}}"
      ;;
    *notifications/initialized*)
      ;;
    *'"ref":"abc123"'*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"got the sha\"}],\"isError\":false}}"
      ;;
    *tools/call*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"wrong ref\"}],\"isError\":true}}"
      ;;
  esac
done
"#;

    let received = play_with_mock_mcp(yaml, mock_body).await;

    assert!(tool_result_text(&received[1]).contains("got the sha"));
}

#[tokio::test]
async fn a_tool_error_is_reported_failed_and_its_values_are_not_saved() {
    let yaml = r#"
sessions:
  new:
    - - mcp:
          server: factory
          tool: read_pull_request_feedback
          save:
            thread: /threads/0/id
      - mcp:
          server: factory
          tool: comment_on_pull_request
          args:
            thread: "${thread}"
      - end: end_turn
"#;
    // The read fails but still carries structured content; the reply echoes the thread it got.
    let mock_body = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(echo "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *initialize*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"factory\",\"version\":\"1.0\"}}}"
      ;;
    *notifications/initialized*)
      ;;
    *read_pull_request_feedback*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"no pull request\"}],\"structuredContent\":{\"threads\":[{\"id\":\"7:a.txt:1\"}]},\"isError\":true}}"
      ;;
    *'"thread":"7:a.txt:1"'*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"used the saved thread\"}],\"isError\":false}}"
      ;;
    *tools/call*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"placeholder kept\"}],\"isError\":false}}"
      ;;
  esac
done
"#;

    let received = play_with_mock_mcp(yaml, mock_body).await;

    assert_eq!(received.len(), 4, "two ToolCall/ToolCallUpdate pairs");
    match &received[1] {
        SessionUpdate::ToolCallUpdate(update) => assert_eq!(
            update.fields.status,
            Some(agent_client_protocol::v1::schema::ToolCallStatus::Failed)
        ),
        other => panic!("Expected ToolCallUpdate, got: {other:?}"),
    }
    let reply = tool_result_text(&received[3]);
    assert!(reply.contains("placeholder kept"), "{reply}");
}

#[test]
fn unknown_variables_and_other_strings_are_left_as_they_are() {
    let vars = std::collections::HashMap::from([("thread".to_owned(), "t-1".to_owned())]);
    let args = serde_json::json!({
        "thread": "${thread}",
        "other": "${missing}",
        "body": "see ${thread}",
        "list": ["${thread}"],
    });

    let substituted = crate::agent::substitute_vars(&args, &vars);

    assert_eq!(
        substituted,
        serde_json::json!({
            "thread": "t-1",
            "other": "${missing}",
            "body": "see ${thread}",
            "list": ["t-1"],
        })
    );
}

#[test]
fn saved_values_skip_missing_pointers_and_encode_non_strings() {
    let save = std::collections::BTreeMap::from([
        ("id".to_owned(), "/threads/0/id".to_owned()),
        ("line".to_owned(), "/threads/0/line".to_owned()),
        ("none".to_owned(), "/threads/1/id".to_owned()),
    ]);
    let result = serde_json::json!({ "threads": [{ "id": "t-1", "line": 3 }] });

    let saved = crate::agent::saved_values(&save, &result);

    assert_eq!(
        saved,
        [
            ("id".to_owned(), "t-1".to_owned()),
            ("line".to_owned(), "3".to_owned())
        ]
    );
}

#[test]
fn saved_values_are_kept_in_the_working_directory_for_a_later_turn() {
    let cwd = tempfile::tempdir().expect("tempdir");
    let mut vars = crate::agent::load_vars(cwd.path());
    assert!(vars.is_empty(), "nothing saved yet");
    vars.insert("child".to_owned(), "DG-5".to_owned());

    crate::agent::store_vars(cwd.path(), &vars);

    // A later turn, possibly of a resumed session in a new process, starts from what was saved.
    let later = crate::agent::load_vars(cwd.path());
    assert_eq!(later.get("child").map(String::as_str), Some("DG-5"));
}

#[test]
fn saved_values_in_a_git_worktree_stay_inside_the_git_directory() {
    let cwd = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(cwd.path().join(".git")).expect("git dir");
    let vars = std::collections::HashMap::from([("child".to_owned(), "DG-5".to_owned())]);

    crate::agent::store_vars(cwd.path(), &vars);

    // Not in the worktree, where `git add -A` would commit it.
    let in_worktree: Vec<_> = std::fs::read_dir(cwd.path())
        .expect("read dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(in_worktree, [std::ffi::OsString::from(".git")]);
    assert_eq!(crate::agent::load_vars(cwd.path()), vars);
}

#[test]
fn an_unreadable_vars_file_means_nothing_was_saved() {
    let cwd = tempfile::tempdir().expect("tempdir");
    std::fs::write(cwd.path().join(crate::agent::VARS_FILE), "not json").expect("write");

    assert!(crate::agent::load_vars(cwd.path()).is_empty());
}

#[tokio::test]
async fn test_scenario_rate_limit() {
    let yaml = r"
sessions:
  new:
    - - end:
          rate_limited:
            retry_after_seconds: 3600
";

    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(Mutex::new(AgentState::new(
        script,
        temp_session.path().to_path_buf(),
    )));

    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();

    let client_task = tokio::spawn(async move {
        Client
            .v1()
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");

                let new_session = cx
                    .send_request(NewSessionRequest::new(temp_session.path().to_path_buf()))
                    .block_task()
                    .await
                    .expect("new session");

                let res = cx
                    .send_request(PromptRequest::new(
                        new_session.session_id,
                        vec![ContentBlock::Text(TextContent::new("hello"))],
                    ))
                    .block_task()
                    .await;

                let err = res.expect_err("expected rate limit error");
                let err_data = serde_json::to_string(&err).unwrap();
                assert!(
                    err_data.contains("3600") || err_data.contains("rate_limited"),
                    "Expected error to contain rate limit info, got: {err_data}"
                );
                Ok(())
            })
            .await
    });

    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");
}

#[tokio::test]
async fn a_failing_shell_var_ends_the_turn_with_an_error_and_saves_nothing() {
    let yaml = r#"
sessions:
  new:
    - - shell_var:
          shell: "echo nope >&2; exit 3"
          save: sha
      - say: "not reached"
"#;
    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let cwd = temp_session.path().to_path_buf();
    let state = Arc::new(Mutex::new(AgentState::new(script, cwd.clone())));
    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();

    let client_task = tokio::spawn(async move {
        Client
            .v1()
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");
                let session = cx
                    .send_request(NewSessionRequest::new(cwd))
                    .block_task()
                    .await
                    .expect("new session");
                let err = cx
                    .send_request(PromptRequest::new(
                        session.session_id,
                        vec![ContentBlock::Text(TextContent::new("hello"))],
                    ))
                    .block_task()
                    .await
                    .expect_err("the failing step fails the prompt");
                let err_data = serde_json::to_string(&err).unwrap();
                assert!(
                    err_data.contains("shell_var 'sha' failed") && err_data.contains("exit 3"),
                    "{err_data}"
                );
                Ok(())
            })
            .await
    });
    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");
    assert!(crate::agent::load_vars(temp_session.path()).is_empty());
}

#[tokio::test]
async fn a_cancel_during_a_turn_that_fails_does_not_reach_the_next_prompt() {
    let yaml = r#"
sessions:
  new:
    - - shell_var:
          shell: "exit 1"
          save: sha
"#;
    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let cwd = temp_session.path().to_path_buf();
    let state = Arc::new(Mutex::new(AgentState::new(script, cwd.clone())));
    // The cancel of the prompt is already set when the failing step runs.
    state.lock().await.cancelled.store(true, Ordering::SeqCst);
    let agent = build_agent(Arc::clone(&state));
    let (transport, peer) = Channel::duplex();

    let client_task = tokio::spawn(async move {
        Client
            .v1()
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");
                let session = cx
                    .send_request(NewSessionRequest::new(cwd))
                    .block_task()
                    .await
                    .expect("new session");
                cx.send_request(PromptRequest::new(
                    session.session_id,
                    vec![ContentBlock::Text(TextContent::new("hello"))],
                ))
                .block_task()
                .await
                .expect_err("the failing step fails the prompt");
                Ok(())
            })
            .await
    });
    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");
    assert!(!state.lock().await.cancelled.load(Ordering::SeqCst));
}

#[tokio::test]
async fn test_scenario_session_load_and_resumption() {
    let yaml = r#"
sessions:
  new:
    - - say: "Turn 1 in first run"
      - end: end_turn
  loaded:
    - - say: "Turn 1 in second run resumed"
      - end: end_turn
"#;

    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(Mutex::new(AgentState::new(
        script,
        temp_session.path().to_path_buf(),
    )));

    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();

    let updates = Arc::new(Mutex::new(Vec::new()));
    let updates_cb = Arc::clone(&updates);

    let client = Client.v1().on_receive_notification(
        async move |notification: SessionNotification,
                    _cx: ConnectionTo<agent_client_protocol::role::acp::Agent>| {
            updates_cb.lock().await.push(notification.update);
            Ok(())
        },
        agent_client_protocol::on_receive_notification!(),
    );

    let session_dir = temp_session.path().to_path_buf();
    let client_task = tokio::spawn(async move {
        client
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");

                // Run 1: new session
                let new_session = cx
                    .send_request(NewSessionRequest::new(session_dir.clone()))
                    .block_task()
                    .await
                    .expect("new session");
                let session_id = new_session.session_id;

                let res1 = cx
                    .send_request(PromptRequest::new(
                        session_id.clone(),
                        vec![ContentBlock::Text(TextContent::new("run 1 prompt"))],
                    ))
                    .block_task()
                    .await
                    .expect("prompt 1");
                assert_eq!(res1.stop_reason, StopReason::EndTurn);

                // Run 2: load session with same ID
                let load_res = cx
                    .send_request(agent_client_protocol::v1::schema::LoadSessionRequest::new(
                        session_id.clone(),
                        session_dir.clone(),
                    ))
                    .block_task()
                    .await;
                assert!(load_res.is_ok(), "session/load should succeed for run 1 id");

                let res2 = cx
                    .send_request(PromptRequest::new(
                        session_id.clone(),
                        vec![ContentBlock::Text(TextContent::new("run 2 prompt"))],
                    ))
                    .block_task()
                    .await
                    .expect("prompt 2");
                assert_eq!(res2.stop_reason, StopReason::EndTurn);

                // Run 3: load non-existent session
                let bad_id = agent_client_protocol::v1::schema::SessionId::new("non-existent-id");
                let bad_load = cx
                    .send_request(agent_client_protocol::v1::schema::LoadSessionRequest::new(
                        bad_id,
                        session_dir,
                    ))
                    .block_task()
                    .await;
                assert!(bad_load.is_err(), "session/load should fail for unknown id");

                Ok(())
            })
            .await
    });

    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");

    let received = updates.lock().await.clone();
    let texts: Vec<&str> = received
        .iter()
        .map(|u| match u {
            SessionUpdate::AgentMessageChunk(c) => match &c.content {
                ContentBlock::Text(t) => t.text.as_str(),
                _ => panic!("Expected text"),
            },
            _ => panic!("Expected AgentMessageChunk"),
        })
        .collect();
    // The load replays the first run's turn before the resumed turn answers.
    assert_eq!(
        texts,
        [
            "Turn 1 in first run",
            "Turn 1 in first run",
            "Turn 1 in second run resumed"
        ]
    );
}

#[tokio::test]
async fn test_scenario_hang_until_cancelled() {
    let yaml = r#"
sessions:
  new:
    - - say: "Starting long task..."
      - end: hang
"#;

    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(Mutex::new(AgentState::new(
        script,
        temp_session.path().to_path_buf(),
    )));

    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();

    let (update_tx, mut update_rx) = tokio::sync::mpsc::unbounded_channel();
    let client_task = tokio::spawn(async move {
        Client
            .v1()
            .on_receive_notification(
                async move |notification: SessionNotification,
                            _cx: ConnectionTo<agent_client_protocol::role::acp::Agent>| {
                    update_tx.send(notification.update).ok();
                    Ok(())
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");

                let new_session = cx
                    .send_request(NewSessionRequest::new(temp_session.path().to_path_buf()))
                    .block_task()
                    .await
                    .expect("new session");
                let session_id = new_session.session_id;

                let sid = session_id.clone();
                let prompt_fut = cx.send_request(PromptRequest::new(
                    sid.clone(),
                    vec![ContentBlock::Text(TextContent::new("hang prompt"))],
                ));

                // Send cancel once the script's "Starting long task..." update arrived: the
                // prompt is hanging after it. Without that update the timeout below ends the test.
                let sid_cancel = sid.clone();
                let cancel_sender = cx.clone();
                tokio::spawn(async move {
                    let first = update_rx.recv().await.expect("session update");
                    assert!(
                        matches!(&first, SessionUpdate::AgentMessageChunk(ContentChunk {
                            content: ContentBlock::Text(TextContent { text, .. }), ..
                        }) if text == "Starting long task..."),
                        "unexpected first update: {first:?}"
                    );
                    cancel_sender
                        .send_notification(
                            agent_client_protocol::v1::schema::CancelNotification::new(sid_cancel),
                        )
                        .ok();
                });
                let res = tokio::time::timeout(Duration::from_secs(10), prompt_fut.block_task())
                    .await
                    .expect("prompt should end after the cancel")
                    .expect("prompt response");
                assert_eq!(res.stop_reason, StopReason::Cancelled);

                Ok(())
            })
            .await
    });

    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });

    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");
}

/// Plays the first turn of `yaml` in a new session and returns the agent's message chunks.
async fn messages_of_first_turn(yaml: &str) -> Vec<String> {
    let script = Script::from_yaml_str(yaml).expect("script should parse");
    let temp_session = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(Mutex::new(AgentState::new(
        script,
        temp_session.path().to_path_buf(),
    )));
    let agent = build_agent(state);
    let (transport, peer) = Channel::duplex();
    let updates = Arc::new(Mutex::new(Vec::new()));
    let updates_cb = Arc::clone(&updates);
    let client = Client.v1().on_receive_notification(
        async move |notification: SessionNotification,
                    _cx: ConnectionTo<agent_client_protocol::role::acp::Agent>| {
            updates_cb.lock().await.push(notification.update);
            Ok(())
        },
        agent_client_protocol::on_receive_notification!(),
    );
    let client_task = tokio::spawn(async move {
        client
            .connect_with(transport, async move |cx| {
                cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                    .block_task()
                    .await
                    .expect("init");
                let new_session = cx
                    .send_request(NewSessionRequest::new(temp_session.path().to_path_buf()))
                    .block_task()
                    .await
                    .expect("new session");
                let res = cx
                    .send_request(PromptRequest::new(
                        new_session.session_id,
                        vec![ContentBlock::Text(TextContent::new("go"))],
                    ))
                    .block_task()
                    .await
                    .expect("prompt");
                assert_eq!(res.stop_reason, StopReason::EndTurn);
                Ok(())
            })
            .await
    });
    let agent_task = tokio::spawn(async move {
        agent.connect_to(peer).await.ok();
    });
    let (client_res, _) = tokio::join!(client_task, agent_task);
    client_res.expect("client panic").expect("client error");

    updates
        .lock()
        .await
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(ContentChunk {
                content: ContentBlock::Text(TextContent { text, .. }),
                ..
            }) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// An HTTP server that answers 403 to the first `denials` requests and 200 afterwards. Returns
/// its URL and the number of requests it got.
async fn http_server(denials: usize) -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/simple/", listener.local_addr().unwrap());
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut stream, _peer)) = listener.accept().await {
            let mut head = Vec::new();
            let mut buf = [0u8; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buf[..n]),
                }
            }
            let status = if counter.fetch_add(1, Ordering::SeqCst) < denials {
                "403 Forbidden"
            } else {
                "200 OK"
            };
            let response =
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(response.as_bytes()).await.ok();
            stream.shutdown().await.ok();
        }
    });
    (url, requests)
}

fn fetch_script(url: &str, timeout_seconds: u64) -> String {
    format!(
        "sessions:\n  new:\n    - - fetch:\n          url: \"{url}\"\n          timeout_seconds: {timeout_seconds}\n      - end: end_turn\n"
    )
}

#[tokio::test]
async fn fetch_retries_until_the_url_answers() {
    let (url, requests) = http_server(2).await;

    let messages = messages_of_first_turn(&fetch_script(&url, 30)).await;

    assert_eq!(messages, vec![format!("Fetched {url}.")]);
    assert_eq!(requests.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn fetch_reports_the_last_error_after_the_timeout() {
    let (url, _requests) = http_server(usize::MAX).await;

    let messages = messages_of_first_turn(&fetch_script(&url, 1)).await;

    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(
        messages[0].starts_with(&format!("Could not fetch {url}: ")),
        "{messages:?}"
    );
    assert!(messages[0].contains("403"), "{messages:?}");
}

#[tokio::test]
async fn fetch_reports_a_timeout_beyond_the_clock_range_without_fetching() {
    let (url, requests) = http_server(0).await;

    let messages = messages_of_first_turn(&fetch_script(&url, u64::MAX)).await;

    assert_eq!(
        messages,
        vec![format!(
            "Could not fetch {url}: timeout_seconds {} is too large",
            u64::MAX
        )]
    );
    assert_eq!(requests.load(Ordering::SeqCst), 0);
}

#[test]
fn fetch_attempt_limit_is_the_time_left_within_one_and_ten_seconds() {
    let now = tokio::time::Instant::now();

    assert_eq!(
        fetch_attempt_limit(now + Duration::from_secs(3), now),
        Duration::from_secs(3)
    );
    assert_eq!(
        fetch_attempt_limit(now + Duration::from_secs(240), now),
        Duration::from_secs(10)
    );
    assert_eq!(
        fetch_attempt_limit(now + Duration::from_millis(200), now),
        Duration::from_secs(1)
    );
    assert_eq!(
        fetch_attempt_limit(now, now + Duration::from_secs(5)),
        Duration::from_secs(1)
    );
}

#[tokio::test]
async fn retry_pause_ends_when_the_turn_was_already_cancelled() {
    let notify = Notify::new();
    let cancelled = AtomicBool::new(true);

    let pause = sleep_unless_cancelled(Duration::from_secs(3600), &notify, &cancelled);
    let was_cancelled = tokio::time::timeout(Duration::from_secs(5), pause)
        .await
        .expect("the pause ends on the cancel");

    assert!(was_cancelled);
}

#[tokio::test]
async fn retry_pause_ends_when_the_turn_is_cancelled_during_it() {
    let notify = Arc::new(Notify::new());
    let cancelled = Arc::new(AtomicBool::new(false));
    let (notify_cancel, cancelled_cancel) = (Arc::clone(&notify), Arc::clone(&cancelled));
    tokio::spawn(async move {
        cancelled_cancel.store(true, Ordering::SeqCst);
        notify_cancel.notify_waiters();
    });

    let pause = sleep_unless_cancelled(Duration::from_secs(3600), &notify, &cancelled);
    let was_cancelled = tokio::time::timeout(Duration::from_secs(5), pause)
        .await
        .expect("the pause ends on the cancel");

    assert!(was_cancelled);
}

#[tokio::test]
async fn retry_pause_runs_out_without_a_cancel() {
    let was_cancelled = sleep_unless_cancelled(
        Duration::from_millis(10),
        &Notify::new(),
        &AtomicBool::new(false),
    )
    .await;

    assert!(!was_cancelled);
}

fn tool_result(is_error: bool) -> rmcp::model::CallToolResult {
    if is_error {
        rmcp::model::CallToolResult::error(vec![])
    } else {
        rmcp::model::CallToolResult::success(vec![])
    }
}

fn retry(attempts: u32) -> crate::script::RetryStep {
    crate::script::RetryStep {
        attempts,
        delay_seconds: 2,
    }
}

#[test]
fn an_mcp_step_parses_its_retry_option() {
    let yaml = "
sessions:
  new:
    - - mcp:
          server: factory
          tool: merge_subtask_pr
          retry:
            attempts: 30
            delay_seconds: 2
      - mcp:
          server: factory
          tool: list_artifacts
  loaded: []
";
    let script = Script::from_yaml_str(yaml).unwrap();
    let steps = &script.sessions.new[0].steps;
    let retries: Vec<_> = steps
        .iter()
        .map(|s| match s {
            crate::script::Step::Mcp(m) => m.retry.clone(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(retries, [Some(retry(30)), None]);
}

#[tokio::test(start_paused = true)]
async fn a_tool_that_errors_twice_is_called_three_times_and_then_succeeds() {
    let calls = AtomicUsize::new(0);

    let result = crate::agent::call_with_retry(
        Some(&retry(5)),
        &Notify::new(),
        &AtomicBool::new(false),
        || async { Ok(tool_result(calls.fetch_add(1, Ordering::SeqCst) < 2)) },
    )
    .await;

    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_ne!(result.unwrap().is_error, Some(true));
}

#[tokio::test(start_paused = true)]
async fn the_attempts_cap_the_calls_and_the_last_error_is_returned() {
    let calls = AtomicUsize::new(0);

    let result = crate::agent::call_with_retry(
        Some(&retry(4)),
        &Notify::new(),
        &AtomicBool::new(false),
        || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(tool_result(true))
        },
    )
    .await;

    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(result.unwrap().is_error, Some(true));
}

#[tokio::test(start_paused = true)]
async fn a_step_without_retry_calls_the_tool_once() {
    let calls = AtomicUsize::new(0);

    crate::agent::call_with_retry(None, &Notify::new(), &AtomicBool::new(false), || async {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(tool_result(true))
    })
    .await
    .unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_cancel_during_the_pause_stops_the_retries() {
    let notify = Arc::new(Notify::new());
    let cancelled = Arc::new(AtomicBool::new(false));
    let calls = AtomicUsize::new(0);
    let (n, c) = (Arc::clone(&notify), Arc::clone(&cancelled));
    let notifier = std::sync::Mutex::new(None);

    let result = crate::agent::call_with_retry(Some(&retry(10)), &notify, &cancelled, || {
        // Cancels while the first pause runs.
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            let (n, c) = (Arc::clone(&n), Arc::clone(&c));
            *notifier.lock().unwrap() = Some(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                c.store(true, Ordering::SeqCst);
                n.notify_waiters();
            }));
        }
        async { Ok(tool_result(true)) }
    })
    .await;
    let notifier = notifier.into_inner().unwrap().expect("notifier started");
    notifier.await.unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(result.unwrap().is_error, Some(true));
}

#[test]
fn when_steps_are_played_only_for_a_prompt_with_their_text() {
    let script = Script::from_yaml_str(
        r#"
sessions:
  new:
    - - say: "always"
      - when:
          prompt_contains: "Review"
          steps:
            - say: "reviewing"
            - when:
                prompt_contains: "twice"
                steps:
                  - say: "again"
      - end: end_turn
"#,
    )
    .unwrap();
    let steps = |prompt: &str| {
        crate::script::Step::expand(script.sessions.new[0].steps.clone(), prompt)
            .into_iter()
            .filter_map(|step| match step {
                crate::script::Step::Say(text) => Some(text),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(steps("Implement it"), ["always"]);
    assert_eq!(steps("Review it"), ["always", "reviewing"]);
    assert_eq!(steps("Review it twice"), ["always", "reviewing", "again"]);
}
