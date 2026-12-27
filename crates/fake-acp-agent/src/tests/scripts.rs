//! The YAML of the scripts: the format parses, and every shipped script has the sessions its
//! scenario needs.

use crate::script::{EndStep, Script, Step};

#[test]
fn a_script_parses_into_turns_of_steps_for_new_and_loaded_sessions() {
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
fn every_shipped_script_parses_with_the_sessions_its_scenario_needs() {
    let demo = Script::from_yaml_str(include_str!("../../scripts/demo.yaml")).unwrap();
    assert_eq!(demo.sessions.new.len(), 1);
    assert_eq!(demo.sessions.loaded.len(), 1);
    let limited = Script::from_yaml_str(include_str!("../../scripts/rate-limit.yaml")).unwrap();
    assert!(matches!(
        limited.sessions.new[0].steps.last(),
        Some(Step::End(EndStep::RateLimited(_)))
    ));
    let retry_after = |script: &Script| match script.sessions.new[0].steps.last() {
        Some(Step::End(EndStep::RateLimited(step))) => step.retry_after_seconds,
        other => panic!("not a rate limit: {other:?}"),
    };
    assert_eq!(retry_after(&limited), Some(60));
    let short = Script::from_yaml_str(include_str!("../../scripts/rate-limit-short.yaml")).unwrap();
    assert_eq!(retry_after(&short), Some(5), "a few seconds, not a minute");
    assert_eq!(short.sessions.loaded.len(), limited.sessions.loaded.len());
    let network = Script::from_yaml_str(include_str!("../../scripts/network-access.yaml")).unwrap();
    assert!(
        network.sessions.new[0]
            .steps
            .iter()
            .any(|step| matches!(step, Step::Fetch(_)))
    );
    // The decision message is the next prompt of the same session, not a resumed one; only the
    // second blocking question's answer starts a resumed run.
    assert_eq!(network.sessions.new.len(), 2);
    assert_eq!(network.sessions.loaded.len(), 1);
    // The fix turn answers the `push.rejected` message in the same or in a resumed session.
    let secret = Script::from_yaml_str(include_str!("../../scripts/push-secret.yaml")).unwrap();
    assert_eq!(secret.sessions.new.len(), 2);
    assert_eq!(secret.sessions.loaded, secret.sessions.new[1..]);
    let protected =
        Script::from_yaml_str(include_str!("../../scripts/push-protected.yaml")).unwrap();
    assert_eq!(protected.sessions.new.len(), 1);
    let hidden = Script::from_yaml_str(include_str!("../../scripts/push-hidden.yaml")).unwrap();
    assert_eq!(hidden.sessions.new.len(), 1);
    let landlock = Script::from_yaml_str(include_str!("../../scripts/landlock.yaml")).unwrap();
    assert_eq!(landlock.sessions.new.len(), 1);
    let delegation = Script::from_yaml_str(include_str!("../../scripts/delegation.yaml")).unwrap();
    assert_eq!(delegation.sessions.new.len(), 4);
    assert_eq!(delegation.sessions.loaded.len(), 4);
    assert_eq!(delegation.sessions.new[0], delegation.sessions.loaded[3]);
    let chat = Script::from_yaml_str(include_str!("../../scripts/chat.yaml")).unwrap();
    assert_eq!(chat.sessions.new.len(), 4);
    assert_eq!(chat.sessions.loaded.len(), 4);
    assert_eq!(chat.sessions.new[0], chat.sessions.loaded[3]);
    let sidecar = Script::from_yaml_str(include_str!("../../scripts/sidecar.yaml")).unwrap();
    assert_eq!(sidecar.sessions.new.len(), 1);
    assert_eq!(sidecar.sessions.loaded.len(), 2);
    let research = Script::from_yaml_str(include_str!("../../scripts/research.yaml")).unwrap();
    assert_eq!(research.sessions.new.len(), 3);
    assert_eq!(research.sessions.loaded.len(), 3);
    let webhook = Script::from_yaml_str(include_str!("../../scripts/webhook.yaml")).unwrap();
    assert_eq!(webhook.sessions.new.len(), 1);
    assert_eq!(webhook.sessions.loaded.len(), 1);
    let existing_branch =
        Script::from_yaml_str(include_str!("../../scripts/existing-branch.yaml")).unwrap();
    assert_eq!(existing_branch.sessions.new.len(), 1);
    assert_eq!(
        existing_branch.sessions.new,
        existing_branch.sessions.loaded
    );
}

#[test]
fn the_hidden_path_script_has_a_say_shell_step() {
    let script = Script::from_yaml_str(include_str!("../../scripts/push-hidden.yaml")).unwrap();

    assert!(
        script.sessions.new[0]
            .steps
            .iter()
            .any(|step| matches!(step, Step::SayShell(_)))
    );
}

#[test]
fn the_memory_script_parses_and_a_marked_prompt_remembers() {
    let script = Script::from_yaml_str(include_str!("../../scripts/memory.yaml")).unwrap();

    assert_eq!(script.sessions.new.len(), 1);
    assert_eq!(script.sessions.loaded.len(), 1);
    let steps = Step::expand(
        script.sessions.new[0].steps.clone(),
        "## Memory of project ME\n\n[memory] [summary=s1] Save a memory.",
    );
    let tools: Vec<&str> = steps
        .iter()
        .filter_map(|step| match step {
            Step::Mcp(mcp) => Some(mcp.tool.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(tools, ["remember"]);
}

/// The tools the `chat` script calls for a turn with `prompt`.
fn chat_tools_for(prompt: &str) -> Vec<String> {
    let script = Script::from_yaml_str(include_str!("../../scripts/chat.yaml")).unwrap();
    Step::expand(script.sessions.new[0].steps.clone(), prompt)
        .iter()
        .filter_map(|step| match step {
            Step::Mcp(mcp) => Some(mcp.tool.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_chat_answers_a_question_message_of_its_subtask_and_not_the_decision_that_names_it() {
    let asked = "DF-2 \"Greeting question\" asks you a question (request 0192f3c0-aaaa-7bbb-8ccc-0123456789ab). \
        It is waiting for your answer.\n\nQuestion from the agent of DF-2:\n> Which greeting do you want?";
    let decided = "Request 0192f3c0-aaaa-7bbb-8ccc-0123456789ab (your question \"Which greeting do you want?\") \
        was answered by CH-1 (e2e).";

    assert_eq!(chat_tools_for(asked), ["answer_question"]);
    assert!(chat_tools_for(decided).is_empty());
}

#[test]
fn a_subtask_marker_makes_it_ask_its_parent() {
    assert_eq!(
        chat_tools_for("[pq-sub] Ask your parent which greeting to use."),
        ["ask_question"]
    );
    assert_eq!(
        chat_tools_for("[pq-sub-archive] Ask your parent which farewell to use."),
        ["ask_question"]
    );
    assert_eq!(
        chat_tools_for("[pq-chat] Delegate the greeting question."),
        ["create_task"]
    );
}

/// The steps the `delegation` script plays for a turn with `prompt`.
fn delegation_steps_for(prompt: &str) -> Vec<Step> {
    let script = Script::from_yaml_str(include_str!("../../scripts/delegation.yaml")).unwrap();
    Step::expand(script.sessions.new[0].steps.clone(), prompt)
}

#[test]
fn the_delegation_script_continues_a_stalled_child() {
    // The stall scenario of `crates/df-e2e/tests/delegation.rs`: the coordinator (`[stall-coord]`)
    // creates the child that stalls (`[stall-child]`), the stalled-child message wakes it, and it
    // continues the child (`[stall-continue]`), which then completes.
    let creation = delegation_steps_for("[stall-coord] Get the greeting written.");
    let created = creation
        .iter()
        .find_map(|step| match step {
            Step::Mcp(mcp) if mcp.tool == "create_task" => Some(mcp),
            _ => None,
        })
        .expect("the coordinator creates the child");
    assert!(
        created.args["prompt"]
            .as_str()
            .is_some_and(|prompt| prompt.contains("[stall-child]")),
        "{created:?}"
    );

    let stalled = "DG-9 \"Stalling greeting\" stopped without calling complete_task, and nothing \
        else will continue it. Stall 1 of 3 in a row.";
    let wake_up = delegation_steps_for(stalled);
    let continued = wake_up
        .iter()
        .find_map(|step| match step {
            Step::Mcp(mcp) if mcp.tool == "send_message" => Some(mcp),
            _ => None,
        })
        .expect("the woken coordinator continues the child");
    assert_eq!(continued.args["task"].as_str(), Some("${stall}"));
    assert!(
        continued.args["text"]
            .as_str()
            .is_some_and(|text| text.contains("[stall-continue]")),
        "{continued:?}"
    );

    let completed = delegation_steps_for("[stall-continue] Continue with the tests.");
    assert!(
        completed
            .iter()
            .any(|step| matches!(step, Step::Mcp(mcp) if mcp.tool == "complete_task")),
        "{completed:?}"
    );
}

#[test]
fn every_checked_in_script_loads_under_the_strict_parse() {
    // Keep in step with `scripts/`: Bazel gives the test the files as `compile_data` only.
    let scripts = [
        ("chat", include_str!("../../scripts/chat.yaml")),
        ("delegation", include_str!("../../scripts/delegation.yaml")),
        ("demo", include_str!("../../scripts/demo.yaml")),
        (
            "existing-branch",
            include_str!("../../scripts/existing-branch.yaml"),
        ),
        ("interrupt", include_str!("../../scripts/interrupt.yaml")),
        ("landlock", include_str!("../../scripts/landlock.yaml")),
        ("mcp", include_str!("../../scripts/mcp.yaml")),
        ("memory", include_str!("../../scripts/memory.yaml")),
        (
            "network-access",
            include_str!("../../scripts/network-access.yaml"),
        ),
        (
            "push-hidden",
            include_str!("../../scripts/push-hidden.yaml"),
        ),
        (
            "push-protected",
            include_str!("../../scripts/push-protected.yaml"),
        ),
        (
            "push-secret",
            include_str!("../../scripts/push-secret.yaml"),
        ),
        (
            "push-unsigned",
            include_str!("../../scripts/push-unsigned.yaml"),
        ),
        (
            "rate-limit-short",
            include_str!("../../scripts/rate-limit-short.yaml"),
        ),
        ("rate-limit", include_str!("../../scripts/rate-limit.yaml")),
        ("read-only", include_str!("../../scripts/read-only.yaml")),
        ("research", include_str!("../../scripts/research.yaml")),
        ("task-tree", include_str!("../../scripts/task-tree.yaml")),
        ("webhook", include_str!("../../scripts/webhook.yaml")),
    ];

    for (name, yaml) in scripts {
        let script = Script::from_yaml_str(yaml);
        assert!(script.is_ok(), "{name}: {:?}", script.err());
    }
}

#[test]
fn a_script_with_an_unknown_step_kind_fails_to_load_and_names_it() {
    let yaml = "sessions:\n  new:\n    - - sya: hello\n      - end: end_turn\n";

    let error = Script::from_yaml_str(yaml).unwrap_err().to_string();

    assert!(error.contains("sya"), "{error}");
}

#[test]
fn a_script_with_an_unknown_step_field_fails_to_load_and_names_it() {
    let yaml = "sessions:\n  new:\n    - - tool_call:\n          id: c1\n          colour: red\n      - end: end_turn\n";

    let error = Script::from_yaml_str(yaml).unwrap_err().to_string();

    assert!(error.contains("colour"), "{error}");
}

#[test]
fn a_script_with_an_unknown_session_key_fails_to_load_and_names_it() {
    let yaml = "sessions:\n  new:\n    - - end: end_turn\n  loadd: []\n";

    let error = Script::from_yaml_str(yaml).unwrap_err().to_string();

    assert!(error.contains("loadd"), "{error}");
}
