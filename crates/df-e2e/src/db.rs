//! The database of the instance, read by the tests for what the UI does not show.

#![expect(
    clippy::disallowed_methods,
    reason = "SQL: fixtures read the database directly (AGENTS.md, \"Database access\"); no Locator in this module"
)]

use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use df_core::system_reason::PUSH_REJECTED;
use df_core::{RunOutcome, RunState, TaskStatus};
use df_db::git_pushes::RefUpdate;
use df_db::push_checks::{ExceptionFinding, PUSH_CHECK_EXCEPTION, request_findings};
use df_db::requests::RequestState;
use df_proto::transcript::v1::{
    Diff, Event, ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolKind, event,
    tool_call_content,
};
use sqlx::Executor;
use sqlx::postgres::{PgPool, PgPoolOptions};
use uuid::Uuid;

use crate::wait::{RUN_TIMEOUT, UI_TIMEOUT, eventually, status_reached};

/// Schema of the control plane tables unless `E2E_DATABASE_SCHEMA` says otherwise.
pub const DEFAULT_SCHEMA: &str = "dark_factory";

/// Connects to `url` with the search path set to the control plane schema.
pub async fn connect(url: &str) -> Result<PgPool> {
    let schema =
        std::env::var("E2E_DATABASE_SCHEMA").unwrap_or_else(|_unset| DEFAULT_SCHEMA.into());
    let schema = df_db::validate_sql_identifier(&schema)?.to_owned();
    PgPoolOptions::new()
        .max_connections(2)
        .after_connect(move |conn, _meta| {
            let query = format!("SET search_path TO \"{schema}\"");
            Box::pin(async move {
                // `schema` was validated by `validate_sql_identifier`.
                conn.execute(sqlx::AssertSqlSafe(query)).await?;
                // Bounds every lookup of the suite: a stalled query fails instead of hanging the job.
                conn.execute("SET statement_timeout = '30s'").await?;
                Ok(())
            })
        })
        .connect(url)
        .await
        .context("connect to the database")
}

/// A run of a task as the tests compare them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRow {
    pub number: i64,
    pub state: RunState,
    pub outcome: Option<RunOutcome>,
    /// Whether the run carries the time to retry after (rate limit).
    pub has_retry_after: bool,
    pub harness_session_id: String,
}

/// Inserts the `oauth` credential reference `name`, marked "authorization needed" (its refresh
/// token was rejected), and returns its ID. Delete it with [`delete_credential`]: its board alert
/// shows on every page until then.
pub async fn oauth_credential_needing_authorization(pool: &PgPool, name: &str) -> Result<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO credential_refs (id, name, kind, authorization_needed_since,
                                      authorization_needed_reason)
         VALUES ($1, $2, 'oauth', now(), 'refresh-rejected')",
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .context("insert the marked credential reference")?;
    Ok(id)
}

/// Makes credential reference `name` the forge credential of project `key`.
pub async fn use_credential_for_project(pool: &PgPool, key: &str, name: &str) -> Result<()> {
    let updated = sqlx::query(
        "UPDATE projects SET forge_credential_id = (SELECT id FROM credential_refs WHERE name = $2)
         WHERE key = $1",
    )
    .bind(key)
    .bind(name)
    .execute(pool)
    .await
    .context("set the forge credential of the project")?;
    anyhow::ensure!(updated.rows_affected() == 1, "no project `{key}`");
    Ok(())
}

/// The access token of the grant of the `oauth` credential reference `name`, opened with the data
/// key the Secret of the release namespace holds.
pub async fn oauth_access_token(env: &crate::E2eEnv, pool: &PgPool, name: &str) -> Result<String> {
    use secrecy::ExposeSecret as _;
    let grant: Uuid = sqlx::query_scalar(
        "SELECT g.id FROM oauth_grants g
         JOIN oauth_clients c ON c.id = g.oauth_client_id
         JOIN credential_refs r ON r.id = c.credential_ref_id
         WHERE r.name = $1",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .context("find the grant of the credential reference")?;
    let secrets = df_core::SecretStores::new(
        df_core::SecretStoreRouter::new(std::sync::Arc::new(crate::kube_secrets::KubectlSecrets {
            context: env.kube_context.clone(),
            namespace: env.namespace.clone(),
        })),
        std::time::Duration::ZERO,
        df_core::GeneratedSecrets::Kubernetes,
    );
    let keys = df_db::data_keys::DataKeys::new(
        pool.clone(),
        secrets.default_store,
        df_core::config::DataKeyConfig::default(),
    );
    let grant = df_db::oauth_grants::get(pool, &keys, grant)
        .await
        .context("open the grant")?
        .context("the grant is gone")?;
    Ok(grant.tokens.access_token.expose_secret().to_owned())
}

/// Creates the model provider `name` with one API (`wire_api`, `upstream_url`), the credential
/// reference `credential` and one model `model`, bypassing the form (it requires HTTPS URLs).
pub async fn create_model_provider(
    pool: &PgPool,
    name: &str,
    credential: &str,
    wire_api: &str,
    upstream_url: &str,
    model: &str,
) -> Result<()> {
    let id = Uuid::now_v7();
    let credential = credential_id(pool, credential).await?;
    let context = || format!("create model provider {name}");
    sqlx::query("INSERT INTO model_providers (id, name, credential_ref_id, credential_scheme) VALUES ($1, $2, $3, 'x-api-key')")
        .bind(id)
        .bind(name)
        .bind(credential)
        .execute(pool)
        .await
        .with_context(context)?;
    sqlx::query(
        "INSERT INTO model_provider_apis (provider_id, wire_api, upstream_url) VALUES ($1, $2, $3)",
    )
    .bind(id)
    .bind(wire_api)
    .bind(upstream_url)
    .execute(pool)
    .await
    .with_context(context)?;
    sqlx::query(
        "INSERT INTO model_provider_models (provider_id, model_id, wire_api) VALUES ($1, $2, $3)",
    )
    .bind(id)
    .bind(model)
    .bind(wire_api)
    .execute(pool)
    .await
    .with_context(context)?;
    Ok(())
}

/// Deletes the model provider `name` and, with it, its APIs and models.
pub async fn delete_model_provider(pool: &PgPool, name: &str) -> Result<()> {
    sqlx::query("DELETE FROM model_providers WHERE name = $1")
        .bind(name)
        .execute(pool)
        .await
        .with_context(|| format!("delete model provider {name}"))?;
    Ok(())
}

/// The id of credential reference `name`.
pub async fn credential_id(pool: &PgPool, name: &str) -> Result<Uuid> {
    sqlx::query_scalar("SELECT id FROM credential_refs WHERE name = $1")
        .bind(name)
        .fetch_one(pool)
        .await
        .with_context(|| format!("find credential reference {name}"))
}

/// Enables the MCP server `name`, which a test created in the server form, for project `key`.
/// Returns the id of the server.
pub async fn enable_mcp_server_by_name(pool: &PgPool, name: &str, key: &str) -> Result<Uuid> {
    let server = df_db::mcp_servers::list_mcp_servers(pool)
        .await?
        .into_iter()
        .find(|server| server.input.name == name)
        .with_context(|| format!("MCP server {name}"))?;
    // Next to the servers that are already enabled (another test of the binary may hold some).
    let _one_writer = MCP_ENABLED.lock().await;
    let project = df_db::catalog::get_project_by_key(pool, key)
        .await?
        .with_context(|| format!("project {key}"))?;
    let mut enabled = df_db::mcp_servers::project_mcp_server_ids(pool, project.id).await?;
    enabled.push(server.id);
    enable_mcp_servers(pool, key, &enabled).await?;
    Ok(server.id)
}

/// Serializes the changes of the enabled servers of one project by the tests of a binary: each
/// reads the set and writes it back.
static MCP_ENABLED: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// [`remove_mcp_servers`] for the tests that use [`enable_mcp_server_by_name`] in parallel.
pub async fn remove_oauth_mcp_server(pool: &PgPool, name: &str) -> Result<()> {
    let _one_writer = MCP_ENABLED.lock().await;
    remove_mcp_servers(pool, &[name]).await
}

/// Makes the token of the grant of credential reference `name` two minutes old, so that a
/// rejection of it is refreshed (a token rejected less than a minute after it was obtained is
/// not, `oauth-grants`).
pub async fn age_oauth_grant(pool: &PgPool, name: &str) -> Result<()> {
    sqlx::query(
        "UPDATE oauth_grants SET obtained_at = obtained_at - interval '2 minutes'
         WHERE oauth_client_id IN (SELECT c.id FROM oauth_clients c
             JOIN credential_refs r ON r.id = c.credential_ref_id WHERE r.name = $1)",
    )
    .bind(name)
    .execute(pool)
    .await
    .context("age the grant")?;
    Ok(())
}

/// Deletes credential reference `id`.
pub async fn delete_credential(pool: &PgPool, id: Uuid) -> Result<()> {
    sqlx::query("DELETE FROM credential_refs WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .context("delete the credential reference")?;
    Ok(())
}

/// Status of task `key`.
pub async fn task_status(pool: &PgPool, key: &str) -> Result<TaskStatus> {
    let status = sqlx::query_scalar!("SELECT status FROM tasks WHERE key = $1", key)
        .fetch_one(pool)
        .await
        .with_context(|| format!("status of task {key}"))?;
    Ok(status.parse()?)
}

/// Puts project `key` back on an explicit image without builds, bypassing the UI: the start of a
/// test that switches it to "Build from repository" itself. A build of an earlier test would
/// count as the image of the project.
pub async fn reset_image_source(pool: &PgPool, key: &str) -> Result<()> {
    sqlx::query(
        "UPDATE image_builds SET state = 'cancelled', finished_at = now()
         WHERE state IN ('queued', 'preparing', 'running')
           AND project_id = (SELECT id FROM projects WHERE key = $1)",
    )
    .bind(key)
    .execute(pool)
    .await
    .with_context(|| format!("cancel the builds of project {key}"))?;
    sqlx::query("UPDATE image_builds SET state = 'cancelled' WHERE state = 'succeeded' AND project_id = (SELECT id FROM projects WHERE key = $1)")
        .bind(key)
        .execute(pool)
        .await
        .with_context(|| format!("retire the builds of project {key}"))?;
    sqlx::query("UPDATE projects SET image_source = 'image', image = $2 WHERE key = $1")
        .bind(key)
        .bind(crate::data::PROJECT_IMAGE)
        .execute(pool)
        .await
        .with_context(|| format!("image source of project {key}"))?;
    Ok(())
}

/// Number and state of the newest build of project `key`, if it has one.
pub async fn latest_build(
    pool: &PgPool,
    key: &str,
) -> Result<Option<(i64, df_core::ImageBuildState)>> {
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT b.number, b.state FROM image_builds b JOIN projects p ON p.id = b.project_id
         WHERE p.key = $1 ORDER BY b.number DESC LIMIT 1",
    )
    .bind(key)
    .fetch_optional(pool)
    .await
    .with_context(|| format!("newest build of project {key}"))?;
    row.map(|(number, state)| Ok((number, state.parse()?)))
        .transpose()
}

/// Waits until a build of project `key` that is newer than `after` (0: any) is in `state`; fails
/// at once when it ended in another final state.
pub async fn wait_for_build(
    pool: &PgPool,
    key: &str,
    after: i64,
    state: df_core::ImageBuildState,
) -> Result<i64> {
    eventually(
        &format!("a build of {key} after #{after} to be {state}"),
        RUN_TIMEOUT,
        || async {
            let Some((number, found)) = latest_build(pool, key).await? else {
                return Ok(None);
            };
            if number <= after {
                return Ok(None);
            }
            if found == state {
                return Ok(Some(number));
            }
            if found.is_terminal() {
                anyhow::bail!("build #{number} ended as `{found}`, not `{state}`");
            }
            Ok(None)
        },
    )
    .await
}

/// The image the newest run of task `key` was provisioned with.
pub async fn run_image(pool: &PgPool, key: &str) -> Result<Option<String>> {
    let run = latest_run_id(pool, key).await?;
    Ok(df_db::runs::run_image(pool, df_core::RunId::from_uuid(run)).await?)
}

/// The fixed time `seed_retained_build` records on a build, so the test names the text the build
/// page shows for it (`short_time` reads "Dec 20 04:05").
pub const RETENTION_DELETED_AT: &str = "2026-12-20 04:05:06+00";

/// Marks build `number` of project `key` as retained away (change `image-build-retention`, design
/// D8): its stored log is deleted and its log and image are recorded as deleted at
/// `RETENTION_DELETED_AT`, so the build page shows the retention notes. Bypasses the retention
/// scan, which the e2e environment cannot trigger (design D9).
pub async fn seed_retained_build(pool: &PgPool, key: &str, number: i64) -> Result<()> {
    sqlx::query(
        "DELETE FROM image_build_logs WHERE build_id = (
             SELECT b.id FROM image_builds b JOIN projects p ON p.id = b.project_id
             WHERE p.key = $1 AND b.number = $2)",
    )
    .bind(key)
    .bind(number)
    .execute(pool)
    .await
    .with_context(|| format!("delete the stored log of build {key}#{number}"))?;
    let updated = sqlx::query(
        "UPDATE image_builds b SET log_deleted_at = $3::timestamptz,
             image_deleted_at = $3::timestamptz
         FROM projects p WHERE p.id = b.project_id AND p.key = $1 AND b.number = $2",
    )
    .bind(key)
    .bind(number)
    .bind(RETENTION_DELETED_AT)
    .execute(pool)
    .await
    .with_context(|| format!("record the retention of build {key}#{number}"))?;
    if updated.rows_affected() != 1 {
        anyhow::bail!("build {key}#{number} not found");
    }
    Ok(())
}

/// The description of the persona with `handle`.
pub async fn persona_description(pool: &PgPool, handle: &str) -> Result<String> {
    sqlx::query_scalar("SELECT description FROM personas WHERE handle = $1")
        .bind(handle)
        .fetch_one(pool)
        .await
        .with_context(|| format!("description of persona {handle}"))
}

/// Sets the description of the persona with `handle`, bypassing the UI: puts a seeded persona back
/// the way the seed made it.
pub async fn set_persona_description(pool: &PgPool, handle: &str, description: &str) -> Result<()> {
    sqlx::query("UPDATE personas SET description = $2 WHERE handle = $1")
        .bind(handle)
        .bind(description)
        .execute(pool)
        .await
        .with_context(|| format!("description of persona {handle}"))?;
    Ok(())
}

/// Creates the instance skill `skill` as the suite's admin.
pub async fn create_skill(pool: &PgPool, skill: &df_core::skill::Skill) -> Result<()> {
    df_db::skills::create_skill(pool, admin(), skill)
        .await
        .with_context(|| format!("create skill {}", skill.name))?;
    Ok(())
}

/// Title and title source of task `key`.
pub async fn task_title(pool: &PgPool, key: &str) -> Result<(String, String)> {
    sqlx::query_as("SELECT title, title_source FROM tasks WHERE key = $1")
        .bind(key)
        .fetch_one(pool)
        .await
        .with_context(|| format!("title of task {key}"))
}

/// The key of the task that the last firing of the routine `name` created, once it fired.
pub async fn routine_last_task(pool: &PgPool, name: &str) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT t.key FROM routines r JOIN tasks t ON t.id = r.last_task_id WHERE r.name = $1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .with_context(|| format!("last task of routine {name}"))
}

/// The date of the last firing of routine `name` in its timezone, like `2026-11-04`.
pub async fn routine_fired_on(pool: &PgPool, name: &str) -> Result<String> {
    sqlx::query_scalar(
        "SELECT to_char(last_fired_at AT TIME ZONE timezone, 'YYYY-MM-DD')
         FROM routines WHERE name = $1 AND last_fired_at IS NOT NULL",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .with_context(|| format!("date of the last firing of routine {name}"))
}

/// Deletes routine `name`, if it exists, so it fires no more.
pub async fn delete_routine(pool: &PgPool, name: &str) -> Result<()> {
    sqlx::query("DELETE FROM routines WHERE name = $1")
        .bind(name)
        .execute(pool)
        .await
        .with_context(|| format!("delete routine {name}"))?;
    Ok(())
}

/// The database's clock: the boundary for rows whose `created_at` the database sets.
pub async fn now(pool: &PgPool) -> Result<SystemTime> {
    let micros: i64 = sqlx::query_scalar("SELECT (extract(epoch FROM now()) * 1000000)::bigint")
        .fetch_one(pool)
        .await
        .context("the database clock")?;
    Ok(UNIX_EPOCH + std::time::Duration::from_micros(u64::try_from(micros)?))
}

/// Whether a routine `name` exists.
pub async fn routine_exists(pool: &PgPool, name: &str) -> Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM routines WHERE name = $1)")
        .bind(name)
        .fetch_one(pool)
        .await
        .with_context(|| format!("routine {name}"))
}

/// Waits until task `key` has `status`; fails at once when the task ended in another final status
/// (see [`status_reached`]).
pub async fn wait_for_status(pool: &PgPool, key: &str, status: TaskStatus) -> Result<()> {
    eventually(
        &format!("task {key} to be {status}"),
        RUN_TIMEOUT,
        || async { status_reached(task_status(pool, key).await?, status) },
    )
    .await
}

/// Waits until task `key` has no run in flight and is `waiting`: every run has an outcome.
pub async fn wait_idle(pool: &PgPool, key: &str) -> Result<()> {
    eventually(&format!("task {key} to be idle"), RUN_TIMEOUT, || async {
        let runs = runs(pool, key).await?;
        let ended = runs.iter().all(|run| run.outcome.is_some());
        let waiting = task_status(pool, key).await? == TaskStatus::Waiting;
        Ok((ended && waiting).then_some(()))
    })
    .await
}

/// Queues the board member's message `text` on task `key` (`df_db::tasks::queue_message`), so the
/// task's page and, when `key` is a subtask, its parent's page get their live updates. The author
/// is the e2e board member of `deploy/e2e/dex.yaml`.
pub async fn queue_message(pool: &PgPool, key: &str, text: &str) -> Result<()> {
    let task = df_core::TaskId::from_uuid(task_id(pool, key).await?);
    let author = df_core::Principal::human(df_core::UserId::new(), "E2E Admin");
    let content = vec![df_db::tasks::text_block(text.to_owned(), false)];
    df_db::tasks::queue_message(pool, task, author, content)
        .await
        .with_context(|| format!("queue the message on {key}"))?;
    Ok(())
}

/// The id of task `key`.
pub async fn task_id(pool: &PgPool, key: &str) -> Result<Uuid> {
    sqlx::query_scalar!("SELECT id FROM tasks WHERE key = $1", key)
        .fetch_one(pool)
        .await
        .with_context(|| format!("id of task {key}"))
}

/// Id of the newest run of task `key`.
pub async fn latest_run_id(pool: &PgPool, key: &str) -> Result<Uuid> {
    sqlx::query_scalar!(
        "SELECT r.id FROM runs r JOIN tasks t ON t.id = r.task_id
         WHERE t.key = $1 ORDER BY r.number DESC LIMIT 1",
        key
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("newest run of task {key}"))
}

/// Appends a completed tool call to the transcript of the newest run of task `key`, written like
/// the events of the runtime. For a test that needs a streak of tool calls at a time it chooses
/// (the fake agent cannot pause between calls). `seq` counts up from a number the runtime never
/// reaches, so it cannot collide with the runtime's own events of the run.
pub async fn append_tool_call(
    pool: &PgPool,
    key: &str,
    seq: u64,
    call_id: &str,
    title: &str,
) -> Result<()> {
    let call = ToolCall {
        tool_call_id: call_id.to_owned(),
        title: title.to_owned(),
        kind: ToolKind::Read.into(),
        status: ToolCallStatus::Completed.into(),
        raw_input_json: serde_json::json!({ "path": "src/lib.rs" }).to_string(),
        ..ToolCall::default()
    };
    append_call(pool, key, seq, call).await
}

/// Like [`append_tool_call`] for a completed edit tool call that carries `diffs`.
pub async fn append_edit_tool_call(
    pool: &PgPool,
    key: &str,
    seq: u64,
    call_id: &str,
    title: &str,
    diffs: Vec<Diff>,
) -> Result<()> {
    let call = ToolCall {
        tool_call_id: call_id.to_owned(),
        title: title.to_owned(),
        kind: ToolKind::Edit.into(),
        status: ToolCallStatus::Completed.into(),
        content: diffs
            .into_iter()
            .map(|diff| ToolCallContent {
                kind: Some(tool_call_content::Kind::Diff(diff)),
            })
            .collect(),
        ..ToolCall::default()
    };
    append_call(pool, key, seq, call).await
}

/// Like [`append_tool_call`] for a call that is still running, with a command input.
pub async fn append_running_tool_call(
    pool: &PgPool,
    key: &str,
    seq: u64,
    call_id: &str,
    title: &str,
) -> Result<()> {
    let call = ToolCall {
        tool_call_id: call_id.to_owned(),
        title: title.to_owned(),
        kind: ToolKind::Execute.into(),
        status: ToolCallStatus::InProgress.into(),
        raw_input_json: serde_json::json!({ "command": "cargo test" }).to_string(),
        ..ToolCall::default()
    };
    append_call(pool, key, seq, call).await
}

/// Finishes the running call `call_id` of task `key` with the output `output`, as the runtime's
/// update (see [`append_tool_call`] for the numbering).
pub async fn finish_tool_call(
    pool: &PgPool,
    key: &str,
    seq: u64,
    call_id: &str,
    output: &str,
) -> Result<()> {
    let task = df_core::TaskId::from_uuid(task_id(pool, key).await?);
    let run = df_core::RunId::from_uuid(latest_run_id(pool, key).await?);
    let update = Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "e2e-streak".to_owned(),
        kind: Some(event::Kind::ToolCallUpdate(ToolCallUpdate {
            tool_call_id: call_id.to_owned(),
            status: Some(ToolCallStatus::Completed.into()),
            raw_output_json: Some(serde_json::json!(output).to_string()),
            ..ToolCallUpdate::default()
        })),
    };
    df_db::transcript::testing::store_event(pool, task, run, 1_000_000 + seq, update)
        .await
        .context("finish the tool call")?;
    Ok(())
}

/// Appends `text` to the agent message `message` of the newest run of task `key` as the runtime's
/// chunk `seq` (see [`append_tool_call`] for the numbering): the control plane's draft write of
/// the message. Returns the id of the message item.
pub async fn append_agent_text(
    pool: &PgPool,
    key: &str,
    seq: u64,
    message: &str,
    text: &str,
) -> Result<i64> {
    let task = df_core::TaskId::from_uuid(task_id(pool, key).await?);
    let run = df_core::RunId::from_uuid(latest_run_id(pool, key).await?);
    let event: Event = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1,
        "turnId": "e2e-stream",
        "agentMessageChunk": {"messageId": message, "content": {"text": {"text": text}}},
    }))?;
    df_db::transcript::testing::store_event(pool, task, run, 1_000_000 + seq, event)
        .await
        .context("append the agent text")?
        .context("the chunk was stored once")
}

/// Publishes the live text `delta` of message item `item`, which follows its first `offset`
/// bytes: what the agent session sends before the draft write that contains it.
pub async fn publish_text_delta(
    pool: &PgPool,
    key: &str,
    item: i64,
    offset: usize,
    delta: &str,
) -> Result<()> {
    let delta = df_db::notify::TranscriptDelta {
        task_id: df_core::TaskId::from_uuid(task_id(pool, key).await?),
        item_id: item,
        offset,
        delta: delta.to_owned(),
    };
    df_db::notify::publish_delta(pool, &delta)
        .await
        .context("publish the text delta")
}

async fn append_call(pool: &PgPool, key: &str, seq: u64, call: ToolCall) -> Result<()> {
    let task = df_core::TaskId::from_uuid(task_id(pool, key).await?);
    let run = df_core::RunId::from_uuid(latest_run_id(pool, key).await?);
    let call = Event {
        schema_version: 1,
        occurred_at: None,
        turn_id: "e2e-streak".to_owned(),
        kind: Some(event::Kind::ToolCall(call)),
    };
    df_db::transcript::testing::store_event(pool, task, run, 1_000_000 + seq, call)
        .await
        .context("append the tool call")?;
    Ok(())
}

/// The keys of the tasks created by task `parent`, in creation order.
pub async fn children(pool: &PgPool, parent: &str) -> Result<Vec<String>> {
    sqlx::query_scalar!(
        "SELECT c.key FROM tasks c JOIN tasks p ON p.id = c.parent_id \
         WHERE p.key = $1 ORDER BY c.created_at",
        parent
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("children of task {parent}"))
}

/// The key of the child of task `parent` whose description contains `text` (the marker of the
/// prompt the coordinator created it with), or `None` while the coordinator has not created it.
pub async fn child_described(pool: &PgPool, parent: &str, text: &str) -> Result<Option<String>> {
    sqlx::query_scalar!(
        "SELECT c.key FROM tasks c JOIN tasks p ON p.id = c.parent_id \
         WHERE p.key = $1 AND strpos(c.description, $2) > 0 ORDER BY c.created_at LIMIT 1",
        parent,
        text
    )
    .fetch_optional(pool)
    .await
    .with_context(|| format!("child of task {parent} described by `{text}`"))
}

/// The key of the base task of task `key`, if it has one.
pub async fn base_task_of(pool: &PgPool, key: &str) -> Result<Option<String>> {
    sqlx::query_scalar!(
        "SELECT b.key FROM tasks t JOIN tasks b ON b.id = t.base_task_id WHERE t.key = $1",
        key
    )
    .fetch_optional(pool)
    .await
    .with_context(|| format!("base task of task {key}"))
}

/// Whether the merge of the pull request of task `key` is recorded (`tasks.pr_merged_at`).
pub async fn pull_request_merged(pool: &PgPool, key: &str) -> Result<bool> {
    sqlx::query_scalar!(
        r#"SELECT pr_merged_at IS NOT NULL AS "merged!" FROM tasks WHERE key = $1"#,
        key
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("merge of the pull request of task {key}"))
}

/// Number of messages an agent queued on task `key`.
pub async fn agent_messages(pool: &PgPool, key: &str) -> Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM task_messages m JOIN tasks t ON t.id = m.task_id
         WHERE t.key = $1 AND m.author ->> 'kind' = 'agent'"#,
        key
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("agent messages of task {key}"))
}

/// The keys of the tasks of project `project` with exactly `description` created at or after
/// `since` (the submit of a creation): what that creation may have left although its page never
/// opened. The description carries the suffix of the test, so no other test's task matches; the
/// time only leaves out an earlier task of the same test.
pub async fn tasks_submitted_since(
    pool: &PgPool,
    project: &str,
    description: &str,
    since: SystemTime,
) -> Result<Vec<String>> {
    // Microseconds, the resolution of the column. `bigint * interval` is computed in float8,
    // which holds every epoch microsecond (below 2^53) exactly.
    let micros = i64::try_from(since.duration_since(UNIX_EPOCH)?.as_micros())?;
    sqlx::query_scalar!(
        "SELECT t.key FROM tasks t JOIN projects p ON p.id = t.project_id \
         WHERE p.key = $1 AND t.description = $2 \
         AND t.created_at >= TIMESTAMPTZ 'epoch' + $3::bigint * interval '1 microsecond' \
         ORDER BY t.created_at",
        project,
        description,
        micros
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("tasks of {project} described `{description}` since the submit"))
}

/// The prompt IDs each turn of task `key` started with, oldest turn first.
pub async fn turn_prompt_ids(pool: &PgPool, key: &str) -> Result<Vec<Vec<String>>> {
    let events = sqlx::query_scalar!(
        "SELECT e.payload FROM transcript_items e JOIN tasks t ON t.id = e.task_id \
         WHERE t.key = $1 AND e.kind = 'turn_started' ORDER BY e.id",
        key
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("turns of task {key}"))?;
    events
        .into_iter()
        .map(|event| {
            let ids = event
                .pointer("/turnStarted/promptIds")
                .with_context(|| format!("prompt IDs in {event}"))?;
            serde_json::from_value(ids.clone()).context("decode the turn's prompt IDs")
        })
        .collect()
}

/// Number of runs of task `key` that ended `completed`.
pub async fn completed_runs(pool: &PgPool, key: &str) -> Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM runs r JOIN tasks t ON t.id = r.task_id
         WHERE t.key = $1 AND r.outcome = $2"#,
        key,
        RunOutcome::Completed.as_str()
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("completed runs of task {key}"))
}

/// Number of successful `read_artifact` calls for artifact `name` of task `of`, made by any task.
pub async fn artifact_reads(pool: &PgPool, of: &str, name: &str) -> Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM tool_calls WHERE tool_name = 'read_artifact'
         AND arguments ->> 'task' = $1 AND arguments ->> 'name' = $2
         AND result IS NOT NULL AND COALESCE((result ->> 'isError')::boolean, false) = false"#,
        of,
        name
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("reads of {name} of task {of}"))
}

/// Number of audit entries `action` about the runs of task `key` (`resource_id` is the run id).
pub async fn run_audit_entries(pool: &PgPool, key: &str, action: &str) -> Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM audit_log a JOIN runs r ON r.id::text = a.resource_id
         JOIN tasks t ON t.id = r.task_id WHERE t.key = $1 AND a.action = $2"#,
        key,
        action
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("{action} audit entries of task {key}"))
}

/// Number of audit entries `action` about persona `handle` (`resource_id` is the handle).
pub async fn persona_audit_entries(pool: &PgPool, handle: &str, action: &str) -> Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE resource_id = $1 AND action = $2")
        .bind(handle)
        .bind(action)
        .fetch_one(pool)
        .await
        .with_context(|| format!("{action} audit entries of persona {handle}"))
}

/// Usage records of the runs of task `key`: `(known, unknown)`.
pub async fn model_usage(pool: &PgPool, key: &str) -> Result<(i64, i64)> {
    let usage = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE u.usage_known) AS "known!",
         count(*) FILTER (WHERE NOT u.usage_known) AS "unknown!"
         FROM model_usage u JOIN runs r ON r.id = u.run_id JOIN tasks t ON t.id = r.task_id
         WHERE t.key = $1"#,
        key
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("model usage of task {key}"))?;
    Ok((usage.known, usage.unknown))
}

/// Number of transcript items of task `key` that contain `text`.
pub async fn transcript_items_containing(pool: &PgPool, key: &str, text: &str) -> Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM transcript_items e JOIN tasks t ON t.id = e.task_id
         WHERE t.key = $1 AND strpos(e.payload::text, $2) > 0"#,
        key,
        text
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("transcript of task {key}"))
}

/// Number of transcript items of task `key` that contain both `first` and `second`.
pub async fn transcript_items_containing_both(
    pool: &PgPool,
    key: &str,
    first: &str,
    second: &str,
) -> Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM transcript_items e JOIN tasks t ON t.id = e.task_id
         WHERE t.key = $1 AND strpos(e.payload::text, $2) > 0
           AND strpos(e.payload::text, $3) > 0"#,
        key,
        first,
        second
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("transcript of task {key}"))
}

/// The summaries of the memories of project `key`, newest change first.
pub async fn memory_summaries(pool: &PgPool, key: &str) -> Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT m.summary FROM memories m JOIN projects p ON p.id = m.project_id
         WHERE p.key = $1 ORDER BY m.updated_at DESC, m.id DESC",
    )
    .bind(key)
    .fetch_all(pool)
    .await
    .with_context(|| format!("memories of project {key}"))
}

/// Number of messages of task `key` whose content contains `text`.
pub async fn messages_containing(pool: &PgPool, key: &str, text: &str) -> Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM task_messages m JOIN tasks t ON t.id = m.task_id
         WHERE t.key = $1 AND strpos(m.content::text, $2) > 0"#,
        key,
        text
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("messages of task {key}"))
}

/// The pull request number and URL linked to task `key`.
pub async fn task_pull_request(pool: &PgPool, key: &str) -> Result<Option<(i64, String)>> {
    let row = sqlx::query!("SELECT pr_number, pr_url FROM tasks WHERE key = $1", key)
        .fetch_one(pool)
        .await
        .with_context(|| format!("pull request of task {key}"))?;
    Ok(row.pr_number.zip(row.pr_url))
}

/// The runs of task `key`, oldest first.
pub async fn runs(pool: &PgPool, key: &str) -> Result<Vec<RunRow>> {
    let rows = sqlx::query!(
        r#"SELECT r.number, r.state, r.outcome, r.retry_after IS NOT NULL AS "has_retry_after!",
         r.harness_session_id FROM runs r
         JOIN tasks t ON t.id = r.task_id WHERE t.key = $1 ORDER BY r.number"#,
        key
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("runs of task {key}"))?;
    rows.into_iter()
        .map(|row| {
            Ok(RunRow {
                number: row.number,
                state: row.state.parse()?,
                outcome: row.outcome.map(|outcome| outcome.parse()).transpose()?,
                has_retry_after: row.has_retry_after,
                harness_session_id: row.harness_session_id,
            })
        })
        .collect()
}

/// A `network-access` request as the tests compare them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkRequest {
    pub id: Uuid,
    pub state: RequestState,
    /// Raised by the control plane (no run), not by the agent.
    pub raised_by_control_plane: bool,
    pub blocking: bool,
    pub reason: String,
    /// The scope of the approval.
    pub scope: Option<String>,
    /// Why a closed request was closed (`task-cancelled`, ...).
    pub close_reason: Option<String>,
    /// When the gateway stops holding a connection for the request, once it reported a hold.
    pub held_until: Option<SystemTime>,
}

/// The newest `network-access` request of task `key` for `host:port`.
pub async fn network_request(
    pool: &PgPool,
    key: &str,
    host: &str,
    port: u16,
) -> Result<Option<NetworkRequest>> {
    let fingerprint = format!("{host}:{port}");
    let row = sqlx::query!(
        r#"SELECT r.id, r.state, r.run_id IS NULL AS "raised_by_control_plane!", r.blocking, r.reason,
         r.decision ->> 'scope' AS scope, r.close_reason,
         extract(epoch FROM r.held_until)::float8 AS "held_until_epoch?" FROM agent_requests r
         JOIN tasks t ON t.id = r.task_id
         WHERE t.key = $1 AND r.approval_type = 'network-access' AND r.fingerprint = $2
         ORDER BY r.created_at DESC LIMIT 1"#,
        key,
        fingerprint
    )
    .fetch_optional(pool)
    .await
    .with_context(|| format!("network-access request of task {key}"))?;
    row.map(|row| {
        Ok(NetworkRequest {
            id: row.id,
            state: row.state.parse()?,
            raised_by_control_plane: row.raised_by_control_plane,
            blocking: row.blocking,
            reason: row.reason,
            scope: row.scope,
            close_reason: row.close_reason,
            held_until: row
                .held_until_epoch
                .map(|seconds| UNIX_EPOCH + std::time::Duration::from_secs_f64(seconds)),
        })
    })
    .transpose()
}

/// A `push-check-exception` request as the tests compare them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExceptionRequest {
    pub id: Uuid,
    pub state: RequestState,
    pub close_reason: Option<String>,
    pub findings: Vec<ExceptionFinding>,
}

/// The `push-check-exception` requests of task `key`, oldest first.
pub async fn exception_requests(pool: &PgPool, key: &str) -> Result<Vec<ExceptionRequest>> {
    let rows = sqlx::query!(
        "SELECT r.id, r.state, r.close_reason, r.payload FROM agent_requests r \
         JOIN tasks t ON t.id = r.task_id \
         WHERE t.key = $1 AND r.approval_type = $2 ORDER BY r.created_at",
        key,
        PUSH_CHECK_EXCEPTION
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("push-check-exception requests of task {key}"))?;
    rows.into_iter()
        .map(|row| {
            Ok(ExceptionRequest {
                id: row.id,
                state: row.state.parse()?,
                close_reason: row.close_reason,
                findings: request_findings(&row.payload),
            })
        })
        .collect()
}

/// The fingerprints of the push check exceptions of task `key`.
pub async fn push_exceptions(pool: &PgPool, key: &str) -> Result<Vec<String>> {
    sqlx::query_scalar!(
        "SELECT e.fingerprint FROM push_check_exceptions e \
         JOIN tasks t ON t.id = e.task_id WHERE t.key = $1 ORDER BY e.fingerprint",
        key
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("push check exceptions of task {key}"))
}

/// A push of a task through the Git proxy as the tests compare them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRow {
    pub verdict: String,
    pub refs: Vec<RefUpdate>,
}

/// The pushes of the runs of task `key`, oldest first.
pub async fn pushes(pool: &PgPool, key: &str) -> Result<Vec<PushRow>> {
    let rows = sqlx::query!(
        "SELECT g.verdict, g.refs FROM git_pushes g JOIN runs r ON r.id = g.run_id \
         JOIN tasks t ON t.id = r.task_id WHERE t.key = $1 ORDER BY g.created_at",
        key
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("pushes of task {key}"))?;
    rows.into_iter()
        .map(|row| {
            Ok(PushRow {
                verdict: row.verdict,
                refs: serde_json::from_value(row.refs).context("refs of a push")?,
            })
        })
        .collect()
}

/// The public signing key (OpenSSH format) of the persona with `handle`; `None` while it has none.
pub async fn persona_signing_key(pool: &PgPool, handle: &str) -> Result<Option<String>> {
    sqlx::query_scalar!(
        "SELECT signing_public_key FROM personas WHERE handle = $1",
        handle
    )
    .fetch_one(pool)
    .await
    .with_context(|| format!("signing key of persona {handle}"))
}

/// The text of the `push.rejected` messages queued on task `key`, oldest first.
pub async fn push_rejected_messages(pool: &PgPool, key: &str) -> Result<Vec<String>> {
    system_messages(pool, key, PUSH_REJECTED).await
}

/// The text of the messages the control plane queued on task `key` for `reason` (`push.rejected`,
/// `webhook`, ...), oldest first.
pub async fn system_messages(pool: &PgPool, key: &str, reason: &str) -> Result<Vec<String>> {
    sqlx::query_scalar!(
        r#"SELECT m.content::text AS "content!" FROM task_messages m JOIN tasks t ON t.id = m.task_id
         WHERE t.key = $1 AND m.author ->> 'kind' = 'system' AND m.author ->> 'reason' = $2
         ORDER BY m.queued_at"#,
        key,
        reason
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("{reason} messages of task {key}"))
}

/// The id of the newest `create-issue` request of task `key`.
pub async fn create_issue_request(pool: &PgPool, key: &str) -> Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT r.id FROM agent_requests r JOIN tasks t ON t.id = r.task_id \
         WHERE t.key = $1 AND r.approval_type = 'create-issue' ORDER BY r.created_at DESC LIMIT 1",
    )
    .bind(key)
    .fetch_optional(pool)
    .await
    .with_context(|| format!("create-issue request of task {key}"))
}

/// The number of the issue the control plane created for the approved `create-issue` request `id`;
/// `None` until the job recorded it.
pub async fn created_issue_number(pool: &PgPool, id: Uuid) -> Result<Option<u64>> {
    let number: Option<String> =
        sqlx::query_scalar("SELECT decision ->> 'issue_number' FROM agent_requests WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .with_context(|| format!("decision of request {id}"))?;
    number
        .map(|n| n.parse().with_context(|| format!("issue number `{n}`")))
        .transpose()
}

/// The number of the issue task `key` is linked to.
pub async fn linked_issue(pool: &PgPool, key: &str) -> Result<Option<i64>> {
    sqlx::query_scalar("SELECT issue_number FROM tasks WHERE key = $1")
        .bind(key)
        .fetch_one(pool)
        .await
        .with_context(|| format!("linked issue of task {key}"))
}

/// The scopes of the `http-host` allowlist entries for exactly `host:port` that cover task `key`
/// (`task` for an entry of the task itself).
pub async fn http_host_scopes(
    pool: &PgPool,
    key: &str,
    host: &str,
    port: u16,
) -> Result<Vec<String>> {
    sqlx::query_scalar!(
        "SELECT e.scope FROM egress_allowlist e, tasks t \
         WHERE t.key = $1 AND e.kind = 'http-host' AND e.host = $2 AND e.port = $3 \
         AND (e.scope = 'instance' OR e.project_id = t.project_id OR e.task_id = t.id) \
         ORDER BY e.scope",
        key,
        host,
        i32::from(port)
    )
    .fetch_all(pool)
    .await
    .with_context(|| format!("allowlist entries for {host}:{port} of task {key}"))
}

/// Waits until the agent of task `key` asked the question with `text`; returns its row.
pub async fn question(pool: &PgPool, key: &str, text: &str) -> Result<df_db::requests::RequestRow> {
    let task = df_core::TaskId::from_uuid(task_id(pool, key).await?);
    eventually(
        &format!("question `{text}` of {key}"),
        RUN_TIMEOUT,
        || async {
            Ok(df_db::requests::list_for_task(pool, task)
                .await?
                .into_iter()
                .find(|r| r.question_text() == text))
        },
    )
    .await
}

/// The request `id` as stored now.
pub async fn request(pool: &PgPool, id: df_core::RequestId) -> Result<df_db::requests::RequestRow> {
    df_db::requests::get_request(pool, id)
        .await?
        .with_context(|| format!("request {id}"))
}

/// Waits until the question `id` is answered; returns the row.
pub async fn answered_question(
    pool: &PgPool,
    id: df_core::RequestId,
) -> Result<df_db::requests::RequestRow> {
    eventually(
        &format!("question {id} to be answered"),
        UI_TIMEOUT,
        || async {
            let row = request(pool, id).await?;
            Ok((row.state == RequestState::Answered).then_some(row))
        },
    )
    .await
}

/// Raises a text question on task `key` the way its agent's `ask_question` call does (the same
/// storage call), for a test that needs one more request at a chosen moment.
pub async fn raise_text_question(
    pool: &PgPool,
    key: &str,
    text: &str,
) -> Result<df_core::RequestId> {
    let task = df_core::TaskId::from_uuid(task_id(pool, key).await?);
    let actor = df_core::Principal::system("e2e");
    let (row, _) = df_db::requests::raise_question(
        pool,
        df_db::requests::Raise {
            task_id: task,
            run_id: None,
            actor: &actor,
            blocking: false,
        },
        df_core::QuestionSpec::text_question(text),
        df_db::requests::Addressee::Human,
    )
    .await?;
    Ok(row.id)
}

/// The admin the suite changes the configuration as when it writes to the database directly.
fn admin() -> df_db::catalog::Actor<'static> {
    static ADMIN: LazyLock<(df_core::Principal, Vec<String>)> =
        LazyLock::new(|| (df_core::Principal::system("e2e"), vec!["admin".to_owned()]));
    df_db::catalog::Actor {
        principal: &ADMIN.0,
        roles: &ADMIN.1,
    }
}

/// Makes `names` the MCP servers of the suite: any server of that name is disabled everywhere and
/// deleted first (so a repeated run starts clean), then each is registered with the credential
/// reference `fake-mcp` (bearer) and the URL of the fake MCP server for its name, with "Private
/// network" because the fake runs on a cluster address. Returns the ids in the order of `names`.
pub async fn register_mcp_servers(pool: &PgPool, names: &[&str]) -> Result<Vec<Uuid>> {
    let actor = admin();
    remove_mcp_servers(pool, names).await?;
    let credential = df_db::catalog::list_credential_refs(pool)
        .await?
        .into_iter()
        .find(|c| c.name == crate::data::MCP_CREDENTIAL_NAME)
        .context("the seeded credential reference of the MCP servers")?;
    let mut ids = Vec::new();
    for name in names {
        let saved = df_db::mcp_servers::save_mcp_server(
            pool,
            actor,
            None,
            &df_db::mcp_servers::McpServerInput {
                name: (*name).to_owned(),
                url: crate::data::fake_mcp_url(name),
                credential_ref_id: credential.id.as_uuid(),
                scheme: df_core::mcp::McpCredentialScheme::Bearer,
                private_network: true,
            },
        )
        .await
        .with_context(|| format!("register MCP server {name}"))?;
        ids.push(saved.id);
    }
    Ok(ids)
}

/// Disables the MCP servers `names` for every project and deletes them.
pub async fn remove_mcp_servers(pool: &PgPool, names: &[&str]) -> Result<()> {
    let actor = admin();
    let existing = df_db::mcp_servers::list_mcp_servers(pool).await?;
    for server in existing
        .iter()
        .filter(|s| names.contains(&s.input.name.as_str()))
    {
        for key in &server.projects {
            let project = df_db::catalog::get_project_by_key(pool, key)
                .await?
                .with_context(|| format!("project {key}"))?;
            let keep: Vec<Uuid> = df_db::mcp_servers::project_mcp_server_ids(pool, project.id)
                .await?
                .into_iter()
                .filter(|id| *id != server.id)
                .collect();
            df_db::mcp_servers::set_project_mcp_servers(pool, actor, project.id, &keep).await?;
        }
        df_db::mcp_servers::delete_mcp_server(pool, actor, server.id).await?;
    }
    Ok(())
}

/// Enables exactly the servers `ids` for project `key`.
pub async fn enable_mcp_servers(pool: &PgPool, key: &str, ids: &[Uuid]) -> Result<()> {
    let project = df_db::catalog::get_project_by_key(pool, key)
        .await?
        .with_context(|| format!("project {key}"))?;
    df_db::mcp_servers::set_project_mcp_servers(pool, admin(), project.id, ids)
        .await
        .with_context(|| format!("enable MCP servers for {key}"))?;
    Ok(())
}

/// The MCP call records of the runs of task `key`, oldest first: server, tool and outcome.
pub async fn mcp_calls(
    pool: &PgPool,
    key: &str,
) -> Result<Vec<(String, String, df_core::mcp::McpCallOutcome)>> {
    let task = df_core::TaskId::from_uuid(task_id(pool, key).await?);
    let mut calls: Vec<_> = df_db::task_views::list_runs(pool, task)
        .await?
        .into_iter()
        .flat_map(|run| run.mcp_calls)
        .collect();
    calls.sort_by_key(|call| call.started_at);
    Ok(calls
        .into_iter()
        .map(|call| (call.server_name, call.tool, call.outcome))
        .collect())
}

/// Allows project `project` to reach `host:443` through the proxy, when no rule does yet. The
/// seed has no such rule: its allowlist stays empty.
pub async fn allow_host(pool: &PgPool, project: &str, host: &str) -> Result<()> {
    let principal = df_core::Principal::system("e2e test");
    let actor = df_db::catalog::Actor {
        principal: &principal,
        roles: &[],
    };
    let rule = df_db::egress::EntryKind::HttpHost {
        host: host.to_owned(),
        port: 443,
    };
    match df_db::egress::add_entry(pool, actor, Some(project), &rule).await {
        Ok(_) | Err(df_db::DbError::Conflict(_)) => Ok(()),
        Err(error) => Err(error).with_context(|| format!("allow {host} for project {project}")),
    }
}

/// How the first run of task `key` ended and the reason it was given, once it has ended. Runs the
/// sandbox quota rejected are skipped: the scheduler tries again, and no sandbox existed.
pub async fn first_run_end(pool: &PgPool, key: &str) -> Result<Option<(RunOutcome, String)>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT r.outcome, r.detail FROM runs r JOIN tasks t ON t.id = r.task_id
         WHERE t.key = $1 AND r.outcome IS NOT NULL AND r.detail <> $2
         ORDER BY r.number LIMIT 1",
    )
    .bind(key)
    .bind(df_core::CAPACITY_DETAIL)
    .fetch_optional(pool)
    .await
    .with_context(|| format!("end of the first run of task {key}"))?;
    row.map(|(outcome, detail)| Ok((outcome.parse()?, detail)))
        .transpose()
}

/// The address of the pod of the newest run of task `key`, once it is known.
pub async fn pod_ip(pool: &PgPool, key: &str) -> Result<Option<String>> {
    let run = latest_run_id(pool, key).await?;
    sqlx::query_scalar("SELECT pod_ip FROM runs WHERE id = $1")
        .bind(run)
        .fetch_one(pool)
        .await
        .with_context(|| format!("pod address of task {key}"))
}

/// The names of the artifacts of task `key`.
pub async fn artifact_names(pool: &PgPool, key: &str) -> Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT a.name FROM task_artifacts a JOIN tasks t ON t.id = a.task_id
         WHERE t.key = $1 ORDER BY a.name",
    )
    .bind(key)
    .fetch_all(pool)
    .await
    .with_context(|| format!("artifacts of task {key}"))
}
