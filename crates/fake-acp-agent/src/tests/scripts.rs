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
