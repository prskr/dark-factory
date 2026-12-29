//! Sidecars in a real cluster (`just e2e-local`; change `sidecar-services`, specs
//! `sidecar-services` and `run-network-policy`). The sidecar of the projects is the test sidecar
//! of `fake-acp-agent` (`seed::sidecars`); the markers of a task description pick the steps of
//! `sidecar.yaml`. Needs the environment of `E2eEnv`, so the tests are ignored by default.

use std::sync::Arc;

use anyhow::{Context, Result};
use df_core::RunOutcome;
use df_e2e::fixture::{self, World};
use df_e2e::kube::Watch;
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually};
use df_e2e::{data, db};
use playwright_rs::expect;

/// Creates a task of `project` whose description carries `markers`.
async fn create(world: &World, project: &str, markers: &str) -> Result<String> {
    world
        .session
        .create_task(
            &world.env,
            project,
            &format!("{markers} Use the sidecar."),
            None,
        )
        .await
}

/// Waits until the transcript of task `key` holds `text`.
async fn said(world: &World, key: &str, text: &str) -> Result<()> {
    eventually(
        &format!("`{text}` in the transcript of {key}"),
        RUN_TIMEOUT,
        || async {
            let found = db::transcript_items_containing(&world.pool, key, text).await?;
            Ok((found >= 1).then_some(()))
        },
    )
    .await
}

/// Runs one task of project `SV` with `markers` and waits for each of `texts`.
async fn run_steps(world: &World, markers: &str, texts: &[&str]) -> Result<String> {
    let key = create(world, data::SIDECAR_PROJECT_KEY, markers).await?;
    for text in texts {
        said(world, &key, text).await?;
    }
    Ok(key)
}

/// How the first run of a task of `project` ended.
async fn run_end(world: &World, project: &str) -> Result<(RunOutcome, String)> {
    let key = create(world, project, "[sc-echo]").await?;
    eventually(
        &format!("the end of the first run of {key}"),
        RUN_TIMEOUT,
        || db::first_run_end(&world.pool, &key),
    )
    .await
}

/// Waits until the first run of task `key` has ended, then sends `message`.
async fn follow_up(world: &World, key: &str, message: &str) -> Result<()> {
    eventually(
        &format!("the end of the first run of {key}"),
        RUN_TIMEOUT,
        || db::first_run_end(&world.pool, key),
    )
    .await?;
    world.session.open_task(&world.env, key).await?;
    world.session.send_message(message).await
}

/// The egress log of task `key` lists `host`; returns the text of its table.
async fn egress_log(world: &World, key: &str, host: &str) -> Result<String> {
    let url = format!("{}/egress/log?task={key}", world.env.base_url);
    world.session.page.goto(&url, None).await?;
    world
        .session
        .expect_region_text("#flows", host, UI_TIMEOUT)
        .await?;
    world.session.region_text("#flows").await
}

macro_rules! e2e {
    ($(#[$doc:meta])* $name:ident, $body:ident) => {
        $(#[$doc])*
        #[tokio::test]
        #[ignore = "needs the cluster of `just e2e-local`"]
        async fn $name() -> Result<()> {
            fixture::run(stringify!($name), $body).await
        }
    };
}

async fn mcp_tool(world: Arc<World>) -> Result<()> {
    run_steps(&world, "[sc-echo]", &["echo: through the relay"]).await?;
    Ok(())
}
e2e!(
    /// "Call to the Playwright sidecar", "Playwright registered".
    sidecar_mcp_tool_reachable,
    mcp_tool
);

async fn ready_before_agent(world: Arc<World>) -> Result<()> {
    let key = run_steps(
        &world,
        "[sc-tcp]",
        &["proxy-variables=set", "sidecar tcp says hello"],
    )
    .await?;
    let log = egress_log(&world, &key, data::SIDECAR_LOGGED_HOST).await?;
    assert!(!log.contains("localhost"), "{log}");
    Ok(())
}
e2e!(
    /// "Database ready before the runtime", "Agent connects to the database".
    sidecar_ready_before_agent,
    ready_before_agent
);

async fn localhost_direct(world: Arc<World>) -> Result<()> {
    let key = run_steps(
        &world,
        "[sc-http]",
        &["proxy-variables=set", "sidecar http says hello"],
    )
    .await?;
    let log = egress_log(&world, &key, data::SIDECAR_LOGGED_HOST).await?;
    assert!(!log.contains("localhost"), "{log}");
    Ok(())
}
e2e!(
    /// "HTTP client with proxy variables".
    localhost_bypasses_proxy,
    localhost_direct
);

async fn restart(world: Arc<World>) -> Result<()> {
    let key = run_steps(&world, "[sc-restart] [sc-hold]", &["sidecar-is-back"]).await?;
    world.session.open_task(&world.env, &key).await?;
    let page = &world.session.page;
    // The section loads on the desktop and starts collapsed; the reader opens it.
    expect(page.locator("#task-sidecars summary"))
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("the sidecars section loads")?;
    let open = world
        .session
        .evaluate(
            "the sidecars section starts collapsed",
            "String(document.querySelector('#task-sidecars').open)",
        )
        .await?;
    assert_eq!(open, "false");
    world.session.open_sidecars().await?;
    expect(page.locator("text=running · 1 restart"))
        .with_timeout(UI_TIMEOUT)
        .to_be_visible()
        .await
        .context("the restart count on the task page")?;
    assert_eq!(db::first_run_end(&world.pool, &key).await?, None);
    Ok(())
}
e2e!(
    /// "Sidecar crashes during the run".
    sidecar_restarts_during_run,
    restart
);

async fn stops_with_run(world: Arc<World>) -> Result<()> {
    let mut pods = Watch::start(&world.env, "pods")?;
    let key = create(&world, data::SIDECAR_PROJECT_KEY, "[sc-echo]").await?;
    pods.next_of(&key, |pod| {
        matches!(pod.phase.as_str(), "Succeeded" | "Failed")
    })
    .await?;
    Ok(())
}
e2e!(
    /// "Run ends": the pod with a sidecar reaches a final phase.
    sidecars_stop_with_the_run,
    stops_with_run
);

async fn screenshot(world: Arc<World>) -> Result<()> {
    let key = create(&world, data::SIDECAR_PROJECT_KEY, "[sc-screenshot]").await?;
    eventually(&format!("the artifact of {key}"), RUN_TIMEOUT, || async {
        let names = db::artifact_names(&world.pool, &key).await?;
        Ok((names == ["x.png"]).then_some(()))
    })
    .await
}
e2e!(
    /// "Screenshot as artifact".
    sidecar_screenshot_becomes_artifact,
    screenshot
);

async fn upload(world: Arc<World>) -> Result<()> {
    run_steps(&world, "[sc-upload]", &["bolt,3"]).await?;
    Ok(())
}
e2e!(
    /// "File for an upload".
    agent_file_reaches_sidecar,
    upload
);

async fn other_pod(world: Arc<World>) -> Result<()> {
    let first = run_steps(&world, "[sc-hold]", &["Holding the run open."]).await?;
    let ip = db::pod_ip(&world.pool, &first)
        .await?
        .context("the address of the first run's pod")?;
    run_steps(&world, &format!("[sc-peer] [peer={ip}]"), &["peer=blocked"]).await?;
    Ok(())
}
e2e!(
    /// "Other pod". The kubelet's start probe reaches the same port, so it is open.
    sidecar_port_closed_to_other_pods,
    other_pod
);

async fn log_as_text(world: Arc<World>) -> Result<()> {
    let key = run_steps(&world, "[sc-hold]", &["Holding the run open."]).await?;
    world.session.open_task(&world.env, &key).await?;
    let page = &world.session.page;
    // The section starts collapsed; open it before the log action.
    world.session.open_sidecars().await?;
    page.locator("button[aria-label='Log of sidecar tools']")
        .click(None)
        .await
        .context("open the log")?;
    world
        .session
        .expect_region_text("dialog[open]", "<script>alert(1)</script>", UI_TIMEOUT)
        .await?;
    let scripts = world
        .session
        .evaluate(
            "count the scripts of the dialog",
            "String(document.querySelectorAll('dialog[open] script').length)",
        )
        .await?;
    assert_eq!(scripts, "0");
    Ok(())
}
e2e!(
    /// "Markup in the log".
    sidecar_log_shown_as_text,
    log_as_text
);

async fn allowed_host(world: Arc<World>) -> Result<()> {
    let host = data::SIDECAR_ALLOWED_HOST;
    db::allow_host(&world.pool, data::SIDECAR_PROJECT_KEY, host).await?;
    let key = run_steps(&world, "[sc-egress-allowed]", &["allowed-status=200"]).await?;
    egress_log(&world, &key, data::SIDECAR_ALLOWED_HOST).await?;
    Ok(())
}
e2e!(
    /// "Browser opens an allowed site". Needs the internet (`internet_tests` of the runner).
    sidecar_egress_allowed_host,
    allowed_host
);

async fn denied_host(world: Arc<World>) -> Result<()> {
    let key = create(&world, data::SIDECAR_PROJECT_KEY, "[sc-egress-denied]").await?;
    eventually(
        &format!("the network-access request of {key}"),
        RUN_TIMEOUT,
        || db::network_request(&world.pool, &key, data::SIDECAR_DENIED_HOST, 443),
    )
    .await?;
    Ok(())
}
e2e!(
    /// "Denied site".
    sidecar_egress_denied_host,
    denied_host
);

async fn direct(world: Arc<World>) -> Result<()> {
    // The control connects directly too, to the gateway the run's policy allows.
    run_steps(
        &world,
        "[sc-direct]",
        &["control=connected", "direct=blocked"],
    )
    .await?;
    Ok(())
}
e2e!(
    /// "Direct connection".
    sidecar_direct_connection_blocked,
    direct
);

async fn factory_files(world: Arc<World>) -> Result<()> {
    run_steps(&world, "[sc-files]", &["factory-files=absent"]).await?;
    Ok(())
}
e2e!(
    /// "No certificate in the sidecar".
    sidecar_without_factory_files,
    factory_files
);

async fn processes(world: Arc<World>) -> Result<()> {
    run_steps(
        &world,
        "[sc-processes]",
        &["agent-sees=0", "sidecar-sees=1"],
    )
    .await?;
    Ok(())
}
e2e!(
    /// "Agent can't see sidecar processes".
    agent_cannot_see_sidecar_processes,
    processes
);

async fn scratch(world: Arc<World>) -> Result<()> {
    let key = run_steps(&world, "[sc-scratch]", &["scratch-marker=written"]).await?;
    follow_up(&world, &key, "[sc-scratch] Once more.").await?;
    eventually("the second run's scratch path", RUN_TIMEOUT, || async {
        let written =
            db::transcript_items_containing(&world.pool, &key, "scratch-marker=written").await?;
        Ok((written >= 2).then_some(()))
    })
    .await?;
    let used = db::transcript_items_containing(&world.pool, &key, "scratch-at-start=used").await?;
    assert_eq!(used, 0);
    Ok(())
}
e2e!(
    /// "Fresh database each run".
    sidecar_scratch_empty_each_run,
    scratch
);

/// The run of a task of `project` ends `sandbox_lost` with a reason about the sidecar that
/// starts with `why`. The wait for the end (`RUN_TIMEOUT`) is shorter than the connect deadline
/// of a run, so the sidecar ended it and not that deadline.
async fn loses_the_sandbox(world: &World, project: &str, why: &str) -> Result<()> {
    let (outcome, reason) = run_end(world, project).await?;
    assert_eq!(outcome, RunOutcome::SandboxLost, "{reason}");
    let expected = format!("sidecar {}{why}", data::SIDECAR_NAME);
    assert!(reason.contains(&expected), "{reason}");
    Ok(())
}

async fn wrong_image(world: Arc<World>) -> Result<()> {
    loses_the_sandbox(
        &world,
        data::SIDECAR_WRONG_IMAGE_PROJECT_KEY,
        &format!(": image pull failed: {}", data::SIDECAR_WRONG_IMAGE),
    )
    .await
}
e2e!(
    /// "Wrong image".
    sidecar_unpullable_image_ends_run,
    wrong_image
);

/// The run of a task of `project` ends because the sidecar did not start, for `why`.
async fn fails_to_start(world: &World, project: &str, why: &str) -> Result<()> {
    loses_the_sandbox(world, project, &format!(" failed to start: {why}")).await
}

async fn wrong_port(world: Arc<World>) -> Result<()> {
    fails_to_start(
        &world,
        data::SIDECAR_WRONG_PORT_PROJECT_KEY,
        "start probe failed",
    )
    .await
}
e2e!(
    /// "Probe never passes".
    sidecar_probe_failure_ends_run,
    wrong_port
);

async fn loopback(world: Arc<World>) -> Result<()> {
    fails_to_start(
        &world,
        data::SIDECAR_LOOPBACK_PROJECT_KEY,
        "start probe failed",
    )
    .await
}
e2e!(
    /// "Sidecar listening only on loopback".
    sidecar_on_loopback_fails_probe,
    loopback
);

async fn exits(world: Arc<World>) -> Result<()> {
    fails_to_start(
        &world,
        data::SIDECAR_EXIT_PROJECT_KEY,
        "Error (exit code 1)",
    )
    .await
}
e2e!(
    /// "Entrypoint needs root": an entrypoint that exits with code 1.
    sidecar_entrypoint_exit_ends_run,
    exits
);

async fn policy_first(world: Arc<World>) -> Result<()> {
    let mut policies = Watch::start(&world.env, "networkpolicies")?;
    let mut pods = Watch::start(&world.env, "pods")?;
    let key = create(&world, data::SIDECAR_PROJECT_KEY, "[sc-echo]").await?;
    let policy = policies
        .next_of(&key, |change| change.kind == "ADDED")
        .await?;
    let pod = pods.next_of(&key, |change| change.kind == "ADDED").await?;
    assert!(
        policy.version < pod.version,
        "policy {policy:?}, pod {pod:?}"
    );
    Ok(())
}
e2e!(
    /// "Order seen on a cluster".
    policy_added_before_pod,
    policy_first
);

async fn base_file(world: Arc<World>) -> Result<()> {
    let mut maps = Watch::start(&world.env, "configmaps")?;
    let key = create(&world, data::SIDECAR_FILES_PROJECT_KEY, "[sc-read-config]").await?;
    said(&world, &key, "version: base-branch").await?;
    said(&world, &key, "config-write=refused").await?;
    // The ConfigMap with the file goes with the pod.
    maps.next_of(&key, |map| map.kind == "DELETED").await?;
    Ok(())
}
e2e!(
    /// "Dex starts with its configuration".
    sidecar_reads_file_from_base_branch,
    base_file
);

async fn task_branch_file(world: Arc<World>) -> Result<()> {
    let key = create(
        &world,
        data::SIDECAR_FILES_PROJECT_KEY,
        "[sc-change-config]",
    )
    .await?;
    said(&world, &key, "Changed the sidecar configuration").await?;
    follow_up(&world, &key, "[sc-workspace] [sc-read-config] Read it.").await?;
    said(&world, &key, "workspace-has=version: task-branch").await?;
    said(&world, &key, "config-write=refused").await?;
    let base = db::transcript_items_containing_both(
        &world.pool,
        &key,
        "config-write=",
        "version: base-branch",
    )
    .await?;
    assert!(base >= 1, "the sidecar of run 2 reads the base branch");
    Ok(())
}
e2e!(
    /// "Change on the task branch".
    sidecar_ignores_task_branch_file,
    task_branch_file
);

async fn missing_file(world: Arc<World>) -> Result<()> {
    let (outcome, reason) = run_end(&world, data::SIDECAR_MISSING_FILE_PROJECT_KEY).await?;
    assert_eq!(outcome, RunOutcome::ProvisioningFailed, "{reason}");
    for part in [data::SIDECAR_NAME, data::SIDECAR_MISSING_PATH] {
        assert!(reason.contains(part), "{reason}");
    }
    Ok(())
}
e2e!(
    /// "Missing file".
    sidecar_missing_file_ends_run,
    missing_file
);
