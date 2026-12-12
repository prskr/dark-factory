//! Held connections (`egress-held-connections`, `just e2e-local`): the gateway holds the fetch of
//! the `network-access` script while its request is pending, so an approval lets the call
//! through and a denial ends it at once. The marker [`HELD_FETCH`] makes the script fetch once
//! with a client timeout longer than the hold before its retrying fetch, so the first outcome in
//! the transcript is that of the held connection, never of a retry. A held connection records no
//! event on the traffic page until the hold ends. Needs the environment of `E2eEnv`, so the tests
//! are ignored by default.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use df_db::requests::RequestState;
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};

/// What the card of a request shows while the gateway holds a connection for it.
const WAITING: &str = "The agent is waiting";
/// Prompt marker of the script's single-attempt fetch (`network-access.yaml`).
const HELD_FETCH: &str = "[held-fetch]";
/// What the transcript says about the single attempt when it fails.
const NOT_FETCHED: &str = "Could not fetch https://pypi.org/";
/// The retry after the approval is bounded like in demo step 4. The hold is 60 s by default, so a
/// result within this bound comes from the held connection, not from a hold that ran out.
const APPROVAL_BOUND: Duration = Duration::from_secs(20);
/// A denial ends the hold within about a second; the bound adds the UI's polling and is far
/// below the 60 s a hold that ignored the denial would last.
const DENY_BOUND: Duration = Duration::from_secs(20);

/// The events of the traffic page of task `key` with the verdict segment `verdict`.
async fn rows(world: &World, key: &str, verdict: &str) -> Result<usize> {
    world
        .session
        .open_traffic_page(&world.env, key, verdict)
        .await?;
    world.session.flow_rows().await
}

/// Starts the task whose fetch is held and returns its key and its pending request, once the
/// request card on the task page shows the countdown.
async fn held_request(world: &World, title: &str) -> Result<(String, db::NetworkRequest)> {
    let (host, port) = (data::NETWORK_HOST, data::NETWORK_PORT);
    let key = world
        .session
        .create_task(
            &world.env,
            data::NETWORK_PROJECT_KEY,
            &format!("{HELD_FETCH} {title}"),
            None,
        )
        .await?;
    world
        .session
        .expect_text(data::NETWORK_NEED, RUN_TIMEOUT)
        .await?;
    let request = eventually("a network-access request", RUN_TIMEOUT, || async {
        db::network_request(&world.pool, &key, host, port).await
    })
    .await?;
    assert_eq!(request.state, RequestState::Pending, "{request:?}");
    world.session.open_task(&world.env, &key).await?;
    world
        .session
        .expect_region_text(&format!("#request-{}", request.id), WAITING, UI_TIMEOUT)
        .await?;
    Ok((key, request))
}

/// Held connection, approved within the hold: the card shows the countdown, no event is recorded
/// while the connection is held, and the approval lets the fetch through.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn an_approval_within_the_hold_lets_the_fetch_through() -> Result<()> {
    fixture::run(
        "an_approval_within_the_hold_lets_the_fetch_through",
        approval_body,
    )
    .await
}

async fn approval_body(world: Arc<World>) -> Result<()> {
    let (host, port) = (data::NETWORK_HOST, data::NETWORK_PORT);
    let (key, request) = held_request(&world, "Held fetch, approved.").await?;
    assert_eq!(
        rows(&world, &key, "all").await?,
        0,
        "a held connection records no event yet"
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
    world.session.open_task(&world.env, &key).await?;
    world
        .session
        .expect_region_text("#transcript", "Fetched https://pypi.org/", APPROVAL_BOUND)
        .await?;
    // The single attempt got through: the retrying fetch only runs after it.
    let transcript = world.session.region_text("#transcript").await?;
    assert!(!transcript.contains(NOT_FETCHED), "{transcript}");
    // The fetch got through on a connection that was held, not after refusals: no blocked event.
    assert_eq!(rows(&world, &key, "blocked").await?, 0);
    Ok(())
}

/// Denying during the hold ends it with 403 at once instead of after the hold.
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_denial_during_the_hold_ends_it_at_once() -> Result<()> {
    fixture::run("a_denial_during_the_hold_ends_it_at_once", denial_body).await
}

async fn denial_body(world: Arc<World>) -> Result<()> {
    let (key, request) = held_request(&world, "Held fetch, denied.").await?;
    assert_eq!(rows(&world, &key, "all").await?, 0);

    // The deadline of the original hold, stored when the request was raised from the hold report;
    // a retry held later would move the stored value forward, so it is read before the click.
    let deadline = request
        .held_until
        .context("the request has no hold deadline (held_until)")?;

    let clicked = world
        .session
        .deny_request(&world.env, &request.id.to_string())
        .await?;
    let clicked_at = SystemTime::now() - clicked.elapsed();
    assert!(
        clicked_at < deadline,
        "the denial came after the hold's deadline {deadline:?}, so the hold had run out already"
    );

    // The held single attempt is refused within the bound from the click, long before the 60 s
    // hold would have run out; its client timeout (90 s) is longer than the hold. The denial
    // leaves the inbox open, the transcript is on the task page.
    world.session.open_task(&world.env, &key).await?;
    let left = DENY_BOUND.saturating_sub(clicked.elapsed());
    world
        .session
        .expect_region_text("#transcript", NOT_FETCHED, left)
        .await?;
    // A zero `left` still accepts text that is there already: the bound holds from the click.
    assert!(
        clicked.elapsed() <= DENY_BOUND,
        "the refusal was seen {:?} after the click, beyond {DENY_BOUND:?}",
        clicked.elapsed()
    );
    // The denial ended the hold: the refusal is there before the original deadline, so the hold
    // did not run out by itself.
    assert!(
        SystemTime::now() < deadline,
        "the refusal came after the hold's deadline {deadline:?}, so the hold ran out by itself"
    );
    // Flow events reach the traffic page on their own path, possibly after the transcript.
    eventually(
        "the blocked event of the held fetch",
        UI_TIMEOUT,
        || async { Ok((rows(&world, &key, "blocked").await? > 0).then_some(())) },
    )
    .await?;
    Ok(())
}
