//! The iteration 1 flow through the web UI (`just e2e-local`): assignment, pull request, tools,
//! follow-up, completion and the rate limit; demo steps 2 to 5 of iteration 2 (push checks,
//! network access request, stop and cancel); and blocking questions. Needs the environment of
//! `E2eEnv`, so the tests are ignored by default.

#![expect(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    reason = "the bodies of the tests are functions of their own, which clippy.toml does not exempt like the #[test] functions"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use df_core::{RequestId, RunOutcome, RunState, TaskId, TaskStatus};
use df_db::push_checks::PushCheck;
use df_db::requests::{RequestKind, RequestState};
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};
use serde_json::Value;

/// How long the retry may take after the approval, until the UI shows it.
const RETRY_BOUND: Duration = Duration::from_secs(10);
/// What the first turn of the `network-access` script says before it fetches.
const NEED: &str = data::NETWORK_NEED;
/// What the fake agent says once the fetch of the first turn got through.
const FETCHED: &str = "Fetched https://pypi.org/";
/// What the second turn of the `network-access` script (the decision message) says.
const NOTED: &str = "Noted the decision.";
const CONVERSATION_QUESTION: &str = "Which inputs should the next turn receive?";
const QUEUED_FOLLOW_UP: &str = "Please keep this queued follow-up with the question answer.";
const QUESTION_ANSWER: &str = "Both the queued follow-up and this answer.";
const HUMAN_AUTHOR: &str = "E2E Admin";
const COMBINED_INPUT: &str = "Received the queued follow-up and question answer with author lines.";
const FIRST_BLOCKING_QUESTION: &str = "Which greeting should the file contain?";
const FIRST_BLOCKING_ANSWER: &str = "Hello, blocking world.";
/// What the second turn says once the first answer reached it.
const FIRST_ANSWER_SEEN: &str = "Got the first answer in the same run.";
const SECOND_BLOCKING_QUESTION: &str = "Should I also add a test?";
const SECOND_BLOCKING_ANSWER: &str = "Yes, add a test.";
/// What run 2 says once the second answer started it.
const SECOND_ANSWER_SEEN: &str = "Continued after the second answer.";

async fn answer_question(world: &World, id: RequestId, question: &str, answer: &str) -> Result<()> {
    let card = format!("#request-{id}");
    world
        .session
        .expect_region_text(&card, question, UI_TIMEOUT)
        .await?;
    world
        .session
        .page
        .locator(format!("{card} textarea[name=text]"))
        .fill(answer, None)
        .await
        .context("fill the question answer")?;
    world
        .session
        .page
        .locator(format!("{card} form button[type=submit]"))
        .click(None)
        .await
        .context("answer the question")?;
    world
        .session
        .expect_region_text(&card, answer, UI_TIMEOUT)
        .await
}

/// Waits until the agent asked question `text` on task `key`; returns the request.
async fn question(world: &World, key: &str, text: &str) -> Result<RequestId> {
    let task_id = TaskId::from_uuid(db::task_id(&world.pool, key).await?);
    eventually(&format!("question `{text}`"), RUN_TIMEOUT, || async {
        Ok(df_db::requests::list_for_task(&world.pool, task_id)
            .await?
            .into_iter()
            .find(|r| r.kind == RequestKind::Question && r.question_text() == text)
            .map(|r| r.id))
    })
    .await
}

fn branch_of(key: &str) -> String {
    format!("factory/task/{key}")
}

/// The pull request of the branch of task `key`, once it exists.
async fn pull_of_task(world: &World, key: &str) -> Result<Option<Value>> {
    world
        .forgejo
        .pull_of(data::BASE_BRANCH, &branch_of(key))
        .await
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn assigned_task_gets_a_draft_pr_with_the_shaped_title_and_an_issue_comment() -> Result<()> {
    fixture::run(
        "assigned_task_gets_a_draft_pr_with_the_shaped_title_and_an_issue_comment",
        assigned_task_body,
    )
    .await
}

async fn assigned_task_body(world: Arc<World>) -> Result<()> {
    // The task links an issue of its own, so the comment the script writes on it is this test's.
    let issue = world
        .forgejo
        .create_issue(&world.unique("Add a greeting"), "Greet the user.")
        .await?;
    let key = world
        .session
        .create_task(
            &world.env,
            data::PROJECT_KEY,
            "Add a greeting file",
            Some(issue),
        )
        .await?;

    world
        .session
        .expect_text("Pushed the greeting. Tell me what to change.", RUN_TIMEOUT)
        .await?;
    world.wait_for_status(&key, TaskStatus::Waiting).await?;

    // The `model` step went through the gateway: the fake upstream only answers with the key the
    // gateway injects (the sandbox has the placeholder), and the gateway reported its usage.
    world
        .session
        .expect_text("Hello from the fake upstream.", RUN_TIMEOUT)
        .await?;
    // The sandbox holds the placeholder, never the provider's key: the `model` step put the whole
    // environment of the harness into the transcript.
    world
        .session
        .expect_text("Model key in the sandbox: df-placeholder", RUN_TIMEOUT)
        .await?;
    assert!(
        db::transcript_items_containing(&world.pool, &key, "Sandbox environment:").await? >= 1,
        "the environment dump is in the transcript"
    );
    assert!(
        db::transcript_items_containing(&world.pool, &key, "ANTHROPIC_BASE_URL=").await? >= 1,
        "the dump has the harness variables"
    );
    assert_eq!(
        db::transcript_items_containing(&world.pool, &key, data::MODEL_API_KEY).await?,
        0,
        "the provider key reached the sandbox"
    );
    assert_eq!(
        db::transcript_items_containing(&world.pool, &key, &world.env.forgejo_token).await?,
        0,
        "the forge token reached the sandbox"
    );
    eventually(
        "the usage record of the model call",
        RUN_TIMEOUT,
        || async {
            let (known, unknown) = db::model_usage(&world.pool, &key).await?;
            Ok((known >= 1 && unknown == 0).then_some(()))
        },
    )
    .await?;

    let branch = branch_of(&key);
    assert!(world.forgejo.branch_exists(&branch).await?, "{branch}");
    // The `pr.sync` outbox job opens the draft PR after the run, so it can lag the status.
    let pull = eventually("the pull request of the task", RUN_TIMEOUT, || {
        pull_of_task(&world, &key)
    })
    .await?;
    assert_eq!(pull["base"]["ref"], data::BASE_BRANCH);
    assert_eq!(pull["draft"], true, "{:?}", pull["title"]);
    // `update_pull_request` of the script; a draft carries the `WIP: ` prefix of the plugin.
    assert_eq!(pull["title"], "WIP: Add a greeting");
    let (number, _url) = eventually("the task links its pull request", UI_TIMEOUT, || {
        db::task_pull_request(&world.pool, &key)
    })
    .await?;
    assert_eq!(number, pull["number"].as_i64().context("number")?);
    // The task page links the pull request.
    world
        .session
        .expect_region_text("#task-details", &format!("PR #{number}"), RUN_TIMEOUT)
        .await?;

    // `comment_on_issue` of the script.
    let comments = world.forgejo.comments(issue).await?;
    assert!(
        comments
            .iter()
            .any(|c| c["body"] == "First pass pushed; waiting for feedback."),
        "{comments:?}"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn follow_up_resumes_the_session_and_completing_marks_the_pr_ready() -> Result<()> {
    fixture::run(
        "follow_up_resumes_the_session_and_completing_marks_the_pr_ready",
        follow_up_body,
    )
    .await
}

async fn follow_up_body(world: Arc<World>) -> Result<()> {
    // No issue: the comment on issue 1 belongs to the demo flow, not to this test.
    let key = world
        .session
        .create_task(&world.env, data::PROJECT_KEY, "Add a greeting file", None)
        .await?;
    world.wait_for_status(&key, TaskStatus::Waiting).await?;
    // The task is `waiting` once the turn ends; the run ends (and records the harness session)
    // shortly after.
    let first_run = eventually("run 1 to end", RUN_TIMEOUT, || async {
        let runs = db::runs(&world.pool, &key).await?;
        Ok(runs.iter().all(|run| run.outcome.is_some()).then_some(runs))
    })
    .await?;
    assert_eq!(first_run.len(), 1, "{first_run:?}");
    // The `pr.sync` outbox job opens the draft PR after the run, so it can lag the status.
    let pull = eventually("the draft PR of run 1", RUN_TIMEOUT, || {
        pull_of_task(&world, &key)
    })
    .await?;
    let number = pull["number"].as_u64().context("number")?;
    // The review thread `read_pull_request_feedback` of run 2 returns first, from a member of
    // the repository: the tool labels its author `member`, not `bot`.
    let review = world
        .reviewer
        .submit_line_comment(number, "greeting.txt", 1, "Please add a test.")
        .await?;

    // The page has been open since the task was created, so the stream has replaced the
    // composer's Send button at least once (queued → running → waiting): the shortcut must
    // still find it, and pressing it twice sends the message once.
    world
        .session
        .send_message_with_shortcut("also add a test for the greeting")
        .await?;

    // `#transcript` holds delivered messages only; the queued row is in `#pending`.
    world
        .session
        .expect_region_text(
            "#transcript",
            "also add a test for the greeting",
            RUN_TIMEOUT,
        )
        .await?;

    assert_eq!(
        db::messages_containing(&world.pool, &key, "also add a test for the greeting").await?,
        1,
        "a double Ctrl+Enter sent the message twice"
    );

    // `complete_task` ends run 2 as `completed` and puts the task in review.
    world.wait_for_status(&key, TaskStatus::InReview).await?;
    world
        .session
        .expect_text("Adding the requested test.", RUN_TIMEOUT)
        .await?;
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[1].outcome, Some(RunOutcome::Completed));
    assert_eq!(
        runs[1].harness_session_id, first_run[0].harness_session_id,
        "run 2 resumes the session of run 1"
    );
    // The same pull request, now ready (the `pr.sync` outbox job), with the commit of run 2.
    // The lookup by branch finds one pull request: a second one for the branch would not open.
    let pull = eventually("the PR marked ready", RUN_TIMEOUT, || async {
        Ok(pull_of_task(&world, &key)
            .await?
            .filter(|pr| pr["draft"] == false))
    })
    .await?;
    assert_eq!(
        pull["number"].as_u64(),
        Some(number),
        "the same PR: {pull:?}"
    );
    assert_eq!(pull["title"], "Add a greeting");
    let commits = world.forgejo.commits(&branch_of(&key)).await?;
    assert!(
        commits.iter().any(|c| c["commit"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("Add greeting test"))),
        "{commits:?}"
    );
    // The feedback run 2 read names the reviewer with the role `member` (`factory-tools`, "Review
    // feedback"; roles of the forge permission lookup).
    assert!(
        db::transcript_items_containing_both(&world.pool, &key, data::FORGE_REVIEWER, "member")
            .await?
            > 0,
        "the feedback of run 2 labels {} as a member",
        data::FORGE_REVIEWER
    );
    // `comment_on_pull_request` of run 2 replied in the thread it read.
    let thread = world.forgejo.review_comments(number, review).await?;
    assert!(
        thread
            .iter()
            .any(|c| c["body"] == "Added greeting_test.txt."
                && c["path"] == "greeting.txt"
                && c["position"] == 1),
        "{thread:?}"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn rate_limited_run_shows_the_limit_and_the_next_message_continues() -> Result<()> {
    fixture::run(
        "rate_limited_run_shows_the_limit_and_the_next_message_continues",
        rate_limited_run_body,
    )
    .await
}

async fn rate_limited_run_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::RATE_LIMIT_PROJECT_KEY,
            "Do some work",
            None,
        )
        .await?;

    world.wait_for_status(&key, TaskStatus::RateLimited).await?;
    // The status of the task.
    world
        .session
        .expect_region_text("#task-details", "rate limited", UI_TIMEOUT)
        .await?;
    // The run card shows the end reason and the time to retry at.
    world.session.open_runs().await?;
    world
        .session
        .expect_region_text("#runs", "rate limited", UI_TIMEOUT)
        .await?;
    world
        .session
        .expect_region_text("#runs", "retry at", UI_TIMEOUT)
        .await?;
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs[0].outcome, Some(RunOutcome::RateLimited), "{runs:?}");
    assert!(runs[0].has_retry_after, "{runs:?}");

    world.session.send_message("please continue").await?;

    world
        .session
        .expect_text("Continuing after the rate limit.", RUN_TIMEOUT)
        .await?;
    world.wait_for_status(&key, TaskStatus::Waiting).await?;
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 2, "{runs:?}");
    Ok(())
}

/// A rate-limited task resumes at the retry time reported by the run (5 s in the script of project
/// `RT`; `rate-limit.yaml` keeps 60 s for the test that sends a message before the retry time) and
/// the next run starts without a message.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn rate_limited_task_resumes_at_the_retry_time_without_a_message() -> Result<()> {
    fixture::run(
        "rate_limited_task_resumes_at_the_retry_time_without_a_message",
        rate_limited_resume_body,
    )
    .await
}

async fn rate_limited_resume_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::RATE_LIMIT_SHORT_PROJECT_KEY,
            "Do some work",
            None,
        )
        .await?;

    world.wait_for_status(&key, TaskStatus::RateLimited).await?;
    world
        .session
        .expect_region_text("#task-details", "Resumes at", UI_TIMEOUT)
        .await?;

    // No message: the scheduler starts run 2 once the retry time has passed.
    world
        .session
        .expect_text("Continuing after the rate limit.", RUN_TIMEOUT)
        .await?;
    world.wait_for_status(&key, TaskStatus::Waiting).await?;
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 2, "{runs:?}");
    Ok(())
}

/// Demo step 4 of iteration 2: the proxy denies `pypi.org`, the control plane raises a
/// `network-access` request from the gateway's report, the board member approves it for the
/// task and the agent's retry in the same turn gets through.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn denied_host_is_requested_and_the_approval_lets_the_retry_through() -> Result<()> {
    fixture::run(
        "denied_host_is_requested_and_the_approval_lets_the_retry_through",
        denied_host_body,
    )
    .await
}

async fn denied_host_body(world: Arc<World>) -> Result<()> {
    let (host, port) = (data::NETWORK_HOST, data::NETWORK_PORT);
    let key = world
        .session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            "Fetch the package index",
            None,
        )
        .await?;
    world.session.expect_text(NEED, RUN_TIMEOUT).await?;

    let request = eventually("a network-access request", RUN_TIMEOUT, || async {
        db::network_request(&world.pool, &key, host, port).await
    })
    .await?;
    assert_eq!(request.state, RequestState::Pending, "{request:?}");
    assert!(request.raised_by_control_plane, "{request:?}");
    assert!(!request.blocking, "{request:?}");
    assert!(
        request.reason.contains(&format!("{host}:{port}")),
        "{request:?}"
    );
    assert_eq!(
        db::http_host_scopes(&world.pool, &key, host, port).await?,
        Vec::<String>::new()
    );
    // The fetch of run 1 is still retrying. The run row stays `preparing` during the first turn,
    // so the task status tells that it runs.
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0].outcome, None, "{runs:?}");
    assert_eq!(
        db::task_status(&world.pool, &key).await?,
        TaskStatus::Running
    );

    world
        .session
        .approve_request(
            &world.env,
            &request.id.to_string(),
            &format!("network access to {host}:{port}"),
            Some("task"),
        )
        .await?;
    let approved_at = Instant::now();

    let decided = eventually("the approval", UI_TIMEOUT, || async {
        let request = db::network_request(&world.pool, &key, host, port).await?;
        Ok(request.filter(|r| r.state != RequestState::Pending))
    })
    .await?;
    assert_eq!(decided.id, request.id);
    assert_eq!(decided.state, RequestState::Approved);
    assert_eq!(decided.scope.as_deref(), Some("task"));
    assert_eq!(
        db::http_host_scopes(&world.pool, &key, host, port).await?,
        ["task"]
    );
    world.session.open_task(&world.env, &key).await?;
    // Bound from demo step 4 ("about a second"), measured from the approval, UI polling included.
    // Playwright reads a zero timeout as no limit.
    let left = RETRY_BOUND
        .saturating_sub(approved_at.elapsed())
        .max(Duration::from_millis(1));
    world
        .session
        .expect_region_text("#transcript", FETCHED, left)
        .await?;
    // The decision message is the next prompt of the same session in run 1.
    world
        .session
        .expect_region_text("#transcript", NOTED, RUN_TIMEOUT)
        .await?;

    // Run 1 fetched: a restart (a new run, or a new session after a failed resume) would replay
    // the first turn of the script, so the transcript would say it needs the index twice.
    let transcript = world.session.region_text("#transcript").await?;
    assert_eq!(transcript.matches(NEED).count(), 1, "{transcript}");
    assert_eq!(transcript.matches(FETCHED).count(), 1, "{transcript}");
    assert_eq!(transcript.matches(NOTED).count(), 1, "{transcript}");
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 1, "{runs:?}");
    Ok(())
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn queued_follow_up_and_question_answer_share_one_turn_with_author_lines() -> Result<()> {
    fixture::run(
        "queued_follow_up_and_question_answer_share_one_turn_with_author_lines",
        queued_follow_up_body,
    )
    .await
}

async fn queued_follow_up_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            "[conversation-flow] Combine a queued follow-up and a question answer.",
            None,
        )
        .await?;
    world.session.expect_text(NEED, RUN_TIMEOUT).await?;
    let gate = eventually("the held first-turn fetch", RUN_TIMEOUT, || async {
        db::network_request(&world.pool, &key, data::NETWORK_HOST, data::NETWORK_PORT).await
    })
    .await?;
    assert_eq!(gate.state, RequestState::Pending);
    let task_id = TaskId::from_uuid(db::task_id(&world.pool, &key).await?);
    let question = df_db::requests::list_for_task(&world.pool, task_id)
        .await?
        .into_iter()
        .find(|request| {
            request.kind == RequestKind::Question
                && request.question_text() == CONVERSATION_QUESTION
        })
        .context("the script must ask the question before its held fetch")?;
    assert_eq!(
        db::task_status(&world.pool, &key).await?,
        TaskStatus::Running
    );
    assert_eq!(db::turn_prompt_ids(&world.pool, &key).await?.len(), 1);

    world.session.send_message(QUEUED_FOLLOW_UP).await?;
    world
        .session
        .expect_region_text("#pending", QUEUED_FOLLOW_UP, UI_TIMEOUT)
        .await?;
    answer_question(&world, question.id, CONVERSATION_QUESTION, QUESTION_ANSWER).await?;
    let queued = df_db::list_undelivered_messages(&world.pool, task_id).await?;
    assert_eq!(queued.len(), 2, "{queued:?}");
    assert!(queued.iter().all(|message| message.forwarded_at.is_none()));
    assert_eq!(queued[0].author.display_name(), HUMAN_AUTHOR);
    assert_eq!(queued[1].author.display_name(), "Request decision");
    assert!(!queued[1].content.is_empty());
    assert!(queued[1].content.iter().all(|block| block.hidden));
    let required_ids: Vec<String> = queued
        .iter()
        .map(|message| message.id.to_string())
        .collect();

    world
        .session
        .approve_request(
            &world.env,
            &gate.id.to_string(),
            &format!(
                "network access to {}:{}",
                data::NETWORK_HOST,
                data::NETWORK_PORT
            ),
            Some("task"),
        )
        .await?;
    world.session.open_task(&world.env, &key).await?;
    world
        .session
        .expect_region_text("#transcript", COMBINED_INPUT, RUN_TIMEOUT)
        .await?;
    world.wait_for_status(&key, TaskStatus::Waiting).await?;
    let turns = db::turn_prompt_ids(&world.pool, &key).await?;
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(
        turns[1].len(),
        3,
        "the gate decision is the third input: {turns:?}"
    );
    assert_eq!(
        turns[1].iter().take(2).cloned().collect::<Vec<_>>(),
        required_ids
    );
    let transcript = world.session.region_text("#transcript").await?;
    assert_eq!(
        transcript.matches(COMBINED_INPUT).count(),
        1,
        "{transcript}"
    );
    assert_eq!(db::runs(&world.pool, &key).await?.len(), 1);
    println!(
        "{key}: one next TurnStarted {:?}; ACP matched {HUMAN_AUTHOR}: and Request decision: with the question answer",
        turns[1]
    );
    Ok(())
}

/// A blocking question answered through the request card while the run holds its turn (the
/// network gate of the script) continues in the same run. A second one left unanswered ends the
/// run `blocked` at the idle `Release` (`runs.keepAliveSeconds: 0` in the e2e values), and its
/// answer starts run 2.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn blocking_question_continues_the_run_and_an_unanswered_one_blocks_until_answered()
-> Result<()> {
    fixture::run(
        "blocking_question_continues_the_run_and_an_unanswered_one_blocks_until_answered",
        blocking_question_body,
    )
    .await
}

async fn blocking_question_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            "[blocking-question] Ask before fetching.",
            None,
        )
        .await?;
    let first = question(&world, &key, FIRST_BLOCKING_QUESTION).await?;
    let gate = eventually("the held first-turn fetch", RUN_TIMEOUT, || async {
        db::network_request(&world.pool, &key, data::NETWORK_HOST, data::NETWORK_PORT).await
    })
    .await?;

    answer_question(
        &world,
        first,
        FIRST_BLOCKING_QUESTION,
        FIRST_BLOCKING_ANSWER,
    )
    .await?;
    world
        .session
        .approve_request(
            &world.env,
            &gate.id.to_string(),
            &format!(
                "network access to {}:{}",
                data::NETWORK_HOST,
                data::NETWORK_PORT
            ),
            Some("task"),
        )
        .await?;
    world.session.open_task(&world.env, &key).await?;
    world
        .session
        .expect_region_text("#transcript", FIRST_ANSWER_SEEN, RUN_TIMEOUT)
        .await?;
    // Only the second answer can start run 2, so the first one reached run 1.
    assert_eq!(db::runs(&world.pool, &key).await?.len(), 1);

    let second = question(&world, &key, SECOND_BLOCKING_QUESTION).await?;
    world.wait_for_status(&key, TaskStatus::Blocked).await?;
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0].outcome, Some(RunOutcome::Blocked), "{runs:?}");

    world.session.open_task(&world.env, &key).await?;
    answer_question(
        &world,
        second,
        SECOND_BLOCKING_QUESTION,
        SECOND_BLOCKING_ANSWER,
    )
    .await?;
    world
        .session
        .expect_region_text("#transcript", SECOND_ANSWER_SEEN, RUN_TIMEOUT)
        .await?;
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 2, "{runs:?}");
    Ok(())
}

/// Demo step 5 of iteration 2, first half: the board member stops the run during its first turn,
/// the task waits and its pending request stays; cancelling the task then closes the request.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn stopping_a_run_makes_the_task_wait_and_cancelling_it_closes_its_requests() -> Result<()> {
    fixture::run(
        "stopping_a_run_makes_the_task_wait_and_cancelling_it_closes_its_requests",
        stopping_a_run_body,
    )
    .await
}

async fn stopping_a_run_body(world: Arc<World>) -> Result<()> {
    let (host, port) = (data::NETWORK_HOST, data::NETWORK_PORT);
    let key = world
        .session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            "Fetch the package index",
            None,
        )
        .await?;
    world.session.expect_text(NEED, RUN_TIMEOUT).await?;
    let request = eventually("a network-access request", RUN_TIMEOUT, || async {
        db::network_request(&world.pool, &key, host, port).await
    })
    .await?;
    assert_eq!(request.state, RequestState::Pending, "{request:?}");

    world.session.stop_run().await?;

    // The runtime finalizes and reports `cancelled`: the task waits, the request is untouched.
    world.wait_for_status(&key, TaskStatus::Waiting).await?;
    let runs = db::runs(&world.pool, &key).await?;
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0].state, RunState::Cancelled, "{runs:?}");
    assert_eq!(runs[0].outcome, Some(RunOutcome::Cancelled), "{runs:?}");
    world
        .session
        .expect_region_text("#task-details", "waiting", UI_TIMEOUT)
        .await?;
    let after_stop = db::network_request(&world.pool, &key, host, port)
        .await?
        .context("the request still exists")?;
    assert_eq!(after_stop.state, RequestState::Pending, "{after_stop:?}");

    world.session.cancel_task().await?;

    world.wait_for_status(&key, TaskStatus::Cancelled).await?;
    world
        .session
        .expect_region_text("#task-details", "cancelled", UI_TIMEOUT)
        .await?;
    let closed = db::network_request(&world.pool, &key, host, port)
        .await?
        .context("the request still exists")?;
    assert_eq!(closed.state, RequestState::Closed, "{closed:?}");
    assert_eq!(closed.close_reason.as_deref(), Some("task-cancelled"));
    Ok(())
}

/// Demo step 5 of iteration 2, second half: cancelling a task with a draft PR leaves the PR
/// as it is.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn cancelling_a_task_leaves_its_pull_request_untouched() -> Result<()> {
    fixture::run(
        "cancelling_a_task_leaves_its_pull_request_untouched",
        cancelling_body,
    )
    .await
}

async fn cancelling_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(&world.env, data::PROJECT_KEY, "Add a greeting file", None)
        .await?;
    world.wait_for_status(&key, TaskStatus::Waiting).await?;
    // The `pr.sync` outbox job opens the draft PR after the run, so it can lag the status.
    let before = eventually("the draft PR", RUN_TIMEOUT, || pull_of_task(&world, &key)).await?;
    assert_eq!(before["draft"], true, "{before:?}");

    world.session.cancel_task().await?;

    world.wait_for_status(&key, TaskStatus::Cancelled).await?;
    let after = pull_of_task(&world, &key)
        .await?
        .context("the pull request of the task")?;
    assert_eq!(after["number"], before["number"], "{after:?}");
    assert_eq!(after["draft"], true, "{after:?}");
    assert_eq!(after["state"], "open", "{after:?}");
    Ok(())
}

/// Demo step 2 of iteration 2: the Git proxy rejects the agent's commit with a token, raises a
/// `push-check-exception` request and tells the agent (`push.rejected`). The agent amends its
/// unpushed commit, the next push passes and closes the request as obsolete.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn committed_secret_is_rejected_and_the_amended_commit_closes_the_request() -> Result<()> {
    fixture::run(
        "committed_secret_is_rejected_and_the_amended_commit_closes_the_request",
        committed_secret_body,
    )
    .await
}

async fn committed_secret_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::SECRET_PROJECT_KEY,
            "Add the deploy configuration",
            None,
        )
        .await?;
    let token = data::test_token();

    let request = eventually("a push-check-exception request", RUN_TIMEOUT, || async {
        Ok(db::exception_requests(&world.pool, &key)
            .await?
            .into_iter()
            .next())
    })
    .await?;
    let [finding] = request.findings.as_slice() else {
        panic!("one finding: {request:?}");
    };
    assert_eq!(finding.check, PushCheck::SecretScan, "{finding:?}");
    assert_eq!(finding.path, data::SECRET_PATH);
    assert_eq!(finding.line, Some(data::SECRET_LINE));
    assert_eq!(finding.rule.as_deref(), Some("betterleaks.github-pat"));
    assert_eq!(finding.preview, "ghp_********");

    let closed = eventually("the request to close", RUN_TIMEOUT, || async {
        let requests = db::exception_requests(&world.pool, &key).await?;
        Ok(requests
            .into_iter()
            .find(|r| r.id == request.id && r.state != RequestState::Pending))
    })
    .await?;
    assert_eq!(closed.state, RequestState::Closed, "{closed:?}");
    assert_eq!(closed.close_reason.as_deref(), Some("push-accepted"));
    let requests = db::exception_requests(&world.pool, &key).await?;
    assert!(
        requests.iter().all(|r| r.state != RequestState::Pending),
        "{requests:?}"
    );

    // The rejection reached the push record and the agent, masked.
    let pushes = db::pushes(&world.pool, &key).await?;
    let rejected = pushes
        .iter()
        .flat_map(|p| &p.refs)
        .find(|r| r.reason.starts_with("df:secret-scan"))
        .with_context(|| format!("a df:secret-scan rejection: {pushes:?}"))?;
    let location = format!("{}:{}", data::SECRET_PATH, data::SECRET_LINE);
    assert!(rejected.reason.contains(&location), "{rejected:?}");
    assert!(pushes.iter().any(|p| p.verdict == "accepted"), "{pushes:?}");
    let messages = db::push_rejected_messages(&world.pool, &key).await?;
    assert!(!messages.is_empty());
    assert!(
        messages
            .iter()
            .all(|m| m.contains("df:secret-scan") && m.contains("ghp_********")),
        "{messages:?}"
    );
    assert!(
        pushes.iter().all(|p| !format!("{p:?}").contains(&token)),
        "a push record holds the token"
    );
    assert!(
        messages.iter().all(|m| !m.contains(&token)),
        "a message holds the token"
    );

    // The forge has the amended commit only: no token on the branch.
    let branch = branch_of(&key);
    let config = world.forgejo.file(&branch, data::SECRET_PATH).await?;
    assert!(!config.contains(&token), "{config}");
    assert!(config.contains("DEPLOY_TOKEN"), "{config}");
    let commits = world.forgejo.commits(&branch).await?;
    let added = commits
        .iter()
        .filter(|c| {
            c["commit"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("Add deploy configuration"))
        })
        .count();
    assert_eq!(added, 1, "{commits:?}");
    Ok(())
}

/// Demo step 6 of iteration 3: project `HP` hides `secret/**`. The agent does not find
/// `secret/value.txt`, commits its removal from the index anyway, and the Git proxy rejects every
/// push with `df:hidden-path`, which the agent's transcript shows.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_push_changing_a_hidden_path_is_rejected_and_the_agent_is_told() -> Result<()> {
    fixture::run(
        "a_push_changing_a_hidden_path_is_rejected_and_the_agent_is_told",
        hidden_path_body,
    )
    .await
}

async fn hidden_path_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::HIDDEN_PROJECT_KEY,
            "Clean up secrets",
            None,
        )
        .await?;
    let branch = branch_of(&key);

    let rejected = eventually("a push rejected as hidden path", RUN_TIMEOUT, || async {
        let pushes = db::pushes(&world.pool, &key).await?;
        Ok(pushes
            .into_iter()
            .flat_map(|p| p.refs)
            .find(|r| r.reason.starts_with("df:hidden-path")))
    })
    .await?;
    assert!(rejected.reason.contains(data::HIDDEN_PATH), "{rejected:?}");
    let messages = eventually("the rejection message", RUN_TIMEOUT, || async {
        let messages = db::push_rejected_messages(&world.pool, &key).await?;
        Ok((!messages.is_empty()).then_some(messages))
    })
    .await?;
    assert!(
        messages
            .iter()
            .all(|m| m.contains("df:hidden-path") && m.contains(data::HIDDEN_PATH)),
        "{messages:?}"
    );
    // The agent looked for the file first and did not find it, and was told about the rejection.
    for text in [
        format!("{} is missing", data::HIDDEN_PATH),
        "df:hidden-path".to_owned(),
    ] {
        eventually(
            &format!("transcript event containing `{text}`"),
            RUN_TIMEOUT,
            || async {
                let events = db::transcript_items_containing(&world.pool, &key, &text).await?;
                Ok((events >= 1).then_some(()))
            },
        )
        .await?;
    }
    // No exception can pass it: no request, and the forge still has the file.
    assert!(db::exception_requests(&world.pool, &key).await?.is_empty());
    assert!(
        db::pushes(&world.pool, &key)
            .await?
            .iter()
            .all(|p| p.verdict != "accepted")
    );
    let file = world
        .forgejo
        .file(data::BASE_BRANCH, data::HIDDEN_PATH)
        .await?;
    assert_eq!(file, "secret\n");
    assert!(!world.forgejo.branch_exists(&branch).await?);
    Ok(())
}

/// Demo step 3 of iteration 2: the agent edits the CI workflow, a protected path in mode
/// `approval`. Every push of the commit is rejected until the board member approves the
/// `push-check-exception` request; after the next turn the same commit passes.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn protected_path_passes_after_the_exception_is_approved() -> Result<()> {
    fixture::run(
        "protected_path_passes_after_the_exception_is_approved",
        protected_path_body,
    )
    .await
}

async fn protected_path_body(world: Arc<World>) -> Result<()> {
    let key = world
        .session
        .create_task(
            &world.env,
            data::PROTECTED_PROJECT_KEY,
            "Run the tests in CI",
            None,
        )
        .await?;
    let branch = branch_of(&key);

    let request = eventually("a push-check-exception request", RUN_TIMEOUT, || async {
        Ok(db::exception_requests(&world.pool, &key)
            .await?
            .into_iter()
            .next())
    })
    .await?;
    assert_eq!(request.state, RequestState::Pending, "{request:?}");
    let [finding] = request.findings.as_slice() else {
        panic!("one finding: {request:?}");
    };
    assert_eq!(finding.check, PushCheck::ProtectedPath, "{finding:?}");
    assert_eq!(finding.path, data::PROTECTED_PATH);
    let fingerprint = format!("path:{}", data::PROTECTED_PATH);
    assert_eq!(finding.fingerprint, fingerprint);
    let pushes = db::pushes(&world.pool, &key).await?;
    assert!(pushes.iter().all(|p| p.verdict == "rejected"), "{pushes:?}");
    assert!(
        pushes
            .iter()
            .flat_map(|p| &p.refs)
            .all(|r| r.reason.starts_with("df:protected-path")),
        "{pushes:?}"
    );

    world
        .session
        .approve_request(
            &world.env,
            &request.id.to_string(),
            data::PROTECTED_PATH,
            None,
        )
        .await?;

    let decided = eventually("the approval", UI_TIMEOUT, || async {
        let requests = db::exception_requests(&world.pool, &key).await?;
        Ok(requests
            .into_iter()
            .find(|r| r.id == request.id && r.state != RequestState::Pending))
    })
    .await?;
    assert_eq!(decided.state, RequestState::Approved, "{decided:?}");
    assert_eq!(db::push_exceptions(&world.pool, &key).await?, [fingerprint]);

    // The decision message starts the next turn; the runtime pushes the same commit again.
    eventually("an accepted push", RUN_TIMEOUT, || async {
        let pushes = db::pushes(&world.pool, &key).await?;
        Ok(pushes.iter().any(|p| p.verdict == "accepted").then_some(()))
    })
    .await?;
    let commits = world.forgejo.commits(&branch).await?;
    assert!(
        commits.iter().any(|c| c["commit"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("Run the tests in CI"))),
        "{commits:?}"
    );
    let workflow = world.forgejo.file(&branch, data::PROTECTED_PATH).await?;
    assert!(workflow.contains("echo test"), "{workflow}");
    let requests = db::exception_requests(&world.pool, &key).await?;
    assert!(
        requests.iter().all(|r| r.state != RequestState::Pending),
        "{requests:?}"
    );
    Ok(())
}
