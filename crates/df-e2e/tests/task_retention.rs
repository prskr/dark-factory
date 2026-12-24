//! Integration check of the task retention change (openspec `task-retention`, task 9.2): the
//! completed researcher of the seeded research flow (`research.yaml`, project `RS`) is exported —
//! the archive holds the manifest, the transcript and the artifact — and deleted with the
//! subtask it created. Both tombstones show their deleted pages, the Active, Done and All lists
//! hide them (the Deleted filter lists them), and the links to them keep the "deleted" marker.
//! Needs the environment of `E2eEnv`, so the test is ignored by default.

use std::collections::HashMap;

use anyhow::{Context, Result};
use df_core::TaskStatus;
use df_e2e::browser::button;
use df_e2e::fixture::{self, World};
use df_e2e::wait::UI_TIMEOUT;
use df_e2e::{data, db};
use playwright_rs::expect;
use playwright_rs::protocol::{AriaRole, GetByRoleOptions};

/// The follow-up message that makes the researcher play the `[coordinator]` block of
/// `research.yaml` and create a subtask of its own. The script matches markers by substring;
/// this text matches no other block of the script.
const DELEGATE: &str = "[coordinator] Delegate the write-up.";

/// The spec scenarios this test covers (openspec `task-retention`): `task-export` "Export of one
/// task" (scenario "Export a completed task") and "Archive layout", `task-retention` "Manual
/// delete" and "Subtasks are deleted with their parent" (scenario "Parent deleted"), `task-ui`
/// "Deleted task page" (scenario "Open a deleted task"), "Deleted tasks only under the Deleted
/// filter" (scenarios "Deleted subtask in the Deleted filter" and "All filter") and "Links to
/// deleted tasks".
#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_completed_task_is_exported_and_deleted_with_its_subtask() -> Result<()> {
    fixture::run(
        "a_completed_task_is_exported_and_deleted_with_its_subtask",
        |world| async move {
            // The research flow: the coordinator creates the researcher, which writes
            // `findings.md` and completes. A subtask without a pull request (writable workspace,
            // no push) is Done at once, not `in_review`.
            let coordinator = world
                .session
                .create_task(
                    &world.env,
                    data::RESEARCH_PROJECT_KEY,
                    data::RESEARCH_COORDINATOR_PROMPT,
                    None,
                )
                .await?;
            let researcher = world.child_of(&coordinator, data::RESEARCH_MARKER).await?;
            world
                .wait_for_runs(&researcher, 1, TaskStatus::Completed)
                .await?;

            // The follow-up is the researcher's coordinator turn: it creates a subtask of its
            // own, which writes its own `findings.md` and completes, Done at once like its parent.
            world.session.open_task(&world.env, &researcher).await?;
            world.session.send_message(DELEGATE).await?;
            let subtask = world.child_of(&researcher, data::RESEARCH_MARKER).await?;
            world
                .wait_for_runs(&subtask, 1, TaskStatus::Completed)
                .await?;

            // The subtask's completion woke the researcher, whose turn read the artifact and
            // ended (`waiting`). The subtask is already Done; the researcher is marked done by
            // hand, as the export checks a completed task.
            db::wait_idle(&world.pool, &researcher).await?;
            world.mark_done(&researcher).await?;

            export_archive(&world, &researcher).await?;

            // The coordinator's wake-up turn reads the researcher's artifact; let it end before
            // the deletion, so the read does not race it.
            db::wait_idle(&world.pool, &coordinator).await?;

            delete_with_subtask(&world, &researcher, &subtask).await?;
            expect_deleted_page(&world, &subtask).await?;

            // The links to the deleted tasks keep the "deleted" marker: the parent link on the
            // subtask's page (the marker sits next to the link, in the Parent row of the deleted
            // page's details panel, named by its aria-label) and the subtask row of the living
            // coordinator.
            let page = &world.session.page;
            let parent_row = page.locator("#ws-details dd[aria-label=\"Parent\"]");
            expect(parent_row.clone())
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("deleted")
                .await
                .context("the parent link of the deleted subtask carries the marker")?;
            expect(parent_row.locator(format!("a[href=\"/tasks/{researcher}\"]")))
                .with_timeout(UI_TIMEOUT)
                .to_be_visible()
                .await
                .context("the parent row links the deleted researcher")?;

            world.session.open_task(&world.env, &coordinator).await?;
            world.session.open_subtasks_tab().await?;
            let row = page.locator(format!("#panel-subtasks a[href=\"/tasks/{researcher}\"]"));
            expect(row)
                .with_timeout(UI_TIMEOUT)
                .to_contain_text("deleted")
                .await
                .context("the subtask row of the coordinator carries the marker")?;

            expect_hidden_from_lists(&world, &[&researcher, &subtask]).await
        },
    )
    .await
}

/// Exports task `key` through its task menu (the warning dialog and the download) and checks the
/// archive the endpoint streams: the manifest, the transcript and the artifacts.
async fn export_archive(world: &World, key: &str) -> Result<()> {
    let page = &world.session.page;
    world.session.open_task(&world.env, key).await?;
    button(page, "Task menu")
        .click(None)
        .await
        .context("open the task menu")?;
    menu(page)
        .get_by_role(
            AriaRole::Menuitem,
            Some(GetByRoleOptions::default().name("Export").exact(true)),
        )
        .click(None)
        .await
        .context("choose Export in the task menu")?;
    let dialog = page.get_by_role(AriaRole::Dialog, None);
    expect(dialog.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("including secrets")
        .await
        .context("the export warning dialog")?;
    let waiter = page
        .expect_download(Some(UI_TIMEOUT.as_secs_f64() * 1000.0))
        .await
        .context("wait for the download")?;
    dialog
        .get_by_role(
            AriaRole::Link,
            Some(GetByRoleOptions::default().name("Download").exact(true)),
        )
        .click(None)
        .await
        .context("download the archive")?;
    let download = waiter.wait().await.context("the download event")?;
    assert_eq!(
        download.suggested_filename(),
        format!("{key}.zip"),
        "the downloaded file is named after the task"
    );

    // The archive itself, fetched through the request context of the session (the control plane
    // is reachable from the browser in the cluster, not from the test host).
    let (status, headers, body) = world
        .session
        .fetch(&world.env, &format!("/tasks/{key}/export"))
        .await?;
    assert_eq!(status, 200, "the export of {key} answers 200");
    let disposition = headers
        .get("content-disposition")
        .context("the Content-Disposition header of the export")?;
    assert!(
        disposition.contains("attachment") && disposition.contains(&format!("{key}.zip")),
        "unexpected Content-Disposition: {disposition}"
    );
    check_archive(key, &body)
}

/// The open task menu of the current page.
fn menu(page: &playwright_rs::protocol::Page) -> playwright_rs::protocol::Locator {
    page.get_by_role(
        AriaRole::Menu,
        Some(GetByRoleOptions::default().name("Task menu")),
    )
}

/// The entries of the archive of task `key`: the manifest (naming the task and the format), the
/// transcript and the artifact of the research flow.
fn check_archive(key: &str, body: &[u8]) -> Result<()> {
    let entries = zip_entries(body)?;
    for name in [
        "manifest.json".to_string(),
        "transcript.jsonl".to_string(),
        "conversation.md".to_string(),
        format!("artifacts/{}", data::RESEARCH_ARTIFACT),
    ] {
        let path = format!("{key}/{name}");
        assert!(entries.contains_key(&path), "the archive misses {path}");
    }
    let manifest: serde_json::Value = serde_json::from_slice(
        entries
            .get(&format!("{key}/manifest.json"))
            .context("manifest.json in the archive")?,
    )?;
    assert_eq!(
        manifest
            .get("task")
            .and_then(|task| task.get("key"))
            .and_then(serde_json::Value::as_str),
        Some(key),
        "the manifest names the exported task"
    );
    assert_eq!(
        manifest.get("format").and_then(serde_json::Value::as_str),
        Some(df_db::task_export::FORMAT_NAME),
        "the manifest names the export format"
    );
    let transcript = entries
        .get(&format!("{key}/transcript.jsonl"))
        .context("transcript.jsonl in the archive")?;
    let lines = std::str::from_utf8(transcript)?.lines().count();
    assert!(lines > 0, "the transcript of {key} is not empty");
    Ok(())
}

/// The entries of a zip archive, by name.
fn zip_entries(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec()))
        .context("open the exported archive")?;
    let mut entries = HashMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).context("read an archive entry")?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut data).context("read an archive entry")?;
        entries.insert(entry.name()?.into_owned(), data);
    }
    Ok(entries)
}

/// Deletes task `key` through its task menu; the confirmation names the subtask `subtask` that
/// is deleted with it. Ends on the deleted page of `key`, which the answer redirects to.
async fn delete_with_subtask(world: &World, key: &str, subtask: &str) -> Result<()> {
    let page = &world.session.page;
    world.session.open_task(&world.env, key).await?;
    button(page, "Task menu")
        .click(None)
        .await
        .context("open the task menu")?;
    menu(page)
        .get_by_role(
            AriaRole::Menuitem,
            Some(GetByRoleOptions::default().name("Delete").exact(true)),
        )
        .click(None)
        .await
        .context("choose Delete in the task menu")?;
    let dialog = page.get_by_role(AriaRole::Dialog, None);
    expect(dialog.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text(&format!("Deletes {key} and its subtasks"))
        .await
        .context("the delete confirmation names the subtasks")?;
    expect(dialog.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text(subtask)
        .await
        .context("the delete confirmation lists the subtask")?;
    dialog
        .get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name("Delete").exact(true)),
        )
        .click(None)
        .await
        .context("confirm the deletion")?;
    // The answer redirects to the task page, which now renders the tombstone.
    expect_deleted_page_here(world, key).await
}

/// Opens the page of task `key` and checks its deleted page.
async fn expect_deleted_page(world: &World, key: &str) -> Result<()> {
    world.session.open_task(&world.env, key).await?;
    expect_deleted_page_here(world, key).await
}

/// The deleted page of task `key` on the current page: the banner, and no transcript, message
/// input or task menu.
async fn expect_deleted_page_here(world: &World, key: &str) -> Result<()> {
    let page = &world.session.page;
    let banner = page.locator("section[aria-label=\"Task\"] [role=\"status\"]");
    expect(banner.clone())
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("Deleted on")
        .await
        .with_context(|| format!("the deleted banner of {key}"))?;
    expect(banner)
        .with_timeout(UI_TIMEOUT)
        .to_contain_text("transcript, messages and artifacts were removed")
        .await
        .with_context(|| format!("the deleted banner of {key} names what was removed"))?;
    for (selector, what) in [
        ("#transcript", "no transcript"),
        ("#message", "no message input"),
    ] {
        expect(page.locator(selector))
            .with_timeout(UI_TIMEOUT)
            .to_have_count(0)
            .await
            .with_context(|| format!("the deleted page of {key} has {what}"))?;
    }
    expect(button(page, "Task menu"))
        .with_timeout(UI_TIMEOUT)
        .to_have_count(0)
        .await
        .with_context(|| format!("the deleted page of {key} has no task menu"))?;
    Ok(())
}

/// The deleted tasks are listed under the Deleted filter (with their final status) and hidden
/// from the Active, Done and All lists.
async fn expect_hidden_from_lists(world: &World, keys: &[&str]) -> Result<()> {
    let page = &world.session.page;
    for (filter, listed) in [
        ("deleted", true),
        ("active", false),
        ("done", false),
        ("all", false),
    ] {
        page.goto(
            &format!("{}/tasks?status={filter}", world.env.base_url),
            None,
        )
        .await
        .with_context(|| format!("open the {filter} list"))?;
        for key in keys {
            let row = page.locator(format!("#row-{key}"));
            if listed {
                expect(row)
                    .with_timeout(UI_TIMEOUT)
                    .to_contain_text("completed")
                    .await
                    .with_context(|| format!("the Deleted list shows {key} with its status"))?;
            } else {
                expect(row)
                    .with_timeout(UI_TIMEOUT)
                    .to_have_count(0)
                    .await
                    .with_context(|| format!("the {filter} list hides {key}"))?;
            }
        }
    }
    Ok(())
}
