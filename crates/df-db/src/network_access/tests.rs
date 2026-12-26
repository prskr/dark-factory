use std::collections::HashMap;

use df_core::{PersonaId, Principal, ProjectId, RunId, TaskId, UserId};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::Notification;
use crate::egress::{EntryKind, HostScope, add_entry, create_deny_rule, http_host_entries};
use crate::requests::{
    ApprovalTypes, Decision, DecisionInput, Raise, Raised, RequestError, RequestRow, RequestState,
    Scope, decide, get_request, list_for_task, raise_approval,
};
use crate::tasks::{NewTask, TaskRow, create_task, mark_task_done};

fn types() -> ApprovalTypes {
    ApprovalTypes::builtin()
}

fn human() -> Principal {
    Principal::human(UserId::new(), "Peter")
}

fn roles() -> Vec<String> {
    vec!["board-member".to_string()]
}

async fn project(pool: &PgPool, key: &str) -> ProjectId {
    let id = ProjectId::new();
    sqlx::query(
        "INSERT INTO projects (id, key, name, repo_url, image, base_branch)
         VALUES ($1, $2, $2, 'https://x.test/r.git', 'img', 'main')",
    )
    .bind(id.as_uuid())
    .bind(key)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn task(pool: &PgPool, project_id: ProjectId) -> TaskRow {
    let persona_id = PersonaId::new();
    crate::model_providers::tests::seed_provider(pool).await;
    sqlx::query(
        "INSERT INTO personas (id, display_name, handle, commit_email, system_prompt, harness, model, model_provider_id) VALUES ($1, $2, $2, $2 || '@example.org', 's', 'claude-code', 'test-model', (SELECT id FROM model_providers LIMIT 1))",
    )
    .bind(persona_id.as_uuid())
    .bind(persona_id.to_string())
    .execute(pool)
    .await
    .unwrap();
    create_task(
        pool,
        NewTask {
            project_id,
            persona_id,
            title: Some("T".into()),
            description: "d".into(),
            issue_number: None,
            created_by: df_core::Principal::system("test"),
            parent_id: None,
            depends_on: Vec::new(),
        },
    )
    .await
    .unwrap()
    .0
}

async fn try_request(pool: &PgPool, task: &TaskRow, payload: Value) -> Raised {
    let agent = Principal::agent(PersonaId::new(), "Linus", None, task.id);
    let from = Raise {
        task_id: task.id,
        run_id: None,
        actor: &agent,
        blocking: false,
    };
    raise_approval(pool, &types(), from, NETWORK_ACCESS, payload, "pip install")
        .await
        .unwrap()
}

async fn request(pool: &PgPool, task: &TaskRow, payload: Value) -> RequestRow {
    match try_request(pool, task, payload).await {
        Raised::Request { request, .. } => *request,
        Raised::AlreadyGranted => panic!("already granted"),
    }
}

async fn add_host_entry(pool: &PgPool, scope: HostScope, host: &str, port: u16) {
    let (principal, roles) = (human(), roles());
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let mut tx = pool.begin().await.unwrap();
    create_http_host_entry(&mut tx, scope, host, port, actor, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn reload(pool: &PgPool, request: &RequestRow) -> RequestRow {
    get_request(pool, request.id).await.unwrap().unwrap()
}

async fn decided_messages(pool: &PgPool, task: TaskId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM task_messages WHERE task_id = $1 AND author->>'reason' = 'request.decided'",
    )
    .bind(task.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn add_project_entry(pool: &PgPool, decider: &Principal, key: &str, host: &str, port: u16) {
    let roles = roles();
    let actor = Actor {
        principal: decider,
        roles: &roles,
    };
    let kind = EntryKind::HttpHost {
        host: host.into(),
        port,
    };
    add_entry(pool, actor, Some(key), &kind).await.unwrap();
}

#[test]
fn the_fingerprint_is_the_normalized_host_and_port() {
    assert_eq!(
        NetworkAccess.fingerprint(&json!({ "host": " PyPI.org. " })),
        "pypi.org:443"
    );
    assert_eq!(
        NetworkAccess.fingerprint(&json!({ "host": "index.crates.io", "port": 8443 })),
        "index.crates.io:8443"
    );
    assert_eq!(
        NetworkAccess.scopes(),
        [Scope::Task, Scope::Project, Scope::Instance]
    );
}

#[test]
fn the_builtin_types_include_network_access() {
    assert!(ApprovalTypes::builtin().get(NETWORK_ACCESS).is_some());
}

#[tokio::test]
async fn a_host_the_task_may_reach_already_is_not_stored() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let (df7, df8) = (task(&pool, df).await, task(&pool, df).await);
    let other = task(&pool, project(&pool, "OPS").await).await;
    add_host_entry(&pool, HostScope::Instance, "*.crates.io", 443).await;
    add_host_entry(&pool, HostScope::Project(df.as_uuid()), "pypi.org", 443).await;
    let pythonhosted = "files.pythonhosted.org";
    add_host_entry(&pool, HostScope::Task(df8.id.as_uuid()), pythonhosted, 443).await;

    for (task, payload) in [
        (&df7, json!({ "host": "static.crates.io" })),
        (&df7, json!({ "host": "PyPI.org", "port": 443 })),
        (&df8, json!({ "host": pythonhosted })),
    ] {
        let raised = try_request(&pool, task, payload.clone()).await;
        assert_eq!(raised, Raised::AlreadyGranted, "{payload}");
    }
    for (task, payload) in [
        (&df7, json!({ "host": pythonhosted })),
        (&df7, json!({ "host": "pypi.org", "port": 8443 })),
        (&df7, json!({ "host": "crates.io" })),
        (&other, json!({ "host": "pypi.org" })),
    ] {
        let raised = try_request(&pool, task, payload.clone()).await;
        assert!(
            matches!(raised, Raised::Request { new: true, .. }),
            "{payload}"
        );
    }
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, 4);
}

#[test]
fn targets_are_validated_like_http_host_entries() {
    assert_eq!(
        requested_target(&json!({ "host": "pypi.org", "port": 80 })).unwrap(),
        ("pypi.org".to_string(), 80)
    );
    for bad in [
        json!({ "host": "10.0.0.5" }),
        json!({ "host": "" }),
        json!({ "port": 443 }),
        json!({ "host": 7 }),
        json!({ "host": "pypi.org", "port": 0 }),
        json!({ "host": "pypi.org", "port": 65536 }),
        json!({ "host": "pypi.org", "port": "443" }),
        json!("pypi.org"),
    ] {
        assert!(
            matches!(requested_target(&bad), Err(RequestError::Invalid(_))),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn an_invalid_host_is_rejected_and_nothing_is_stored() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let task = task(&pool, project(&pool, "DF").await).await;
    let agent = Principal::agent(PersonaId::new(), "Linus", None, task.id);
    let from = Raise {
        task_id: task.id,
        run_id: None,
        actor: &agent,
        blocking: false,
    };

    let error = raise_approval(
        &pool,
        &types(),
        from,
        NETWORK_ACCESS,
        json!({ "host": "10.0.0.5", "port": 443 }),
        "",
    )
    .await
    .unwrap_err();

    assert!(matches!(error, RequestError::Invalid(_)), "{error}");
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn a_project_entry_added_by_hand_approves_the_requests_of_the_project() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let (df7, df8) = (task(&pool, df).await, task(&pool, df).await);
    let other = task(&pool, project(&pool, "OPS").await).await;
    let pypi = json!({ "host": "pypi.org", "port": 443 });
    let r7 = request(&pool, &df7, pypi.clone()).await;
    let r8 = request(&pool, &df8, json!({ "host": "PyPI.org" })).await;
    let ro = request(&pool, &other, pypi).await;
    let peter = human();

    add_project_entry(&pool, &peter, "DF", "pypi.org", 443).await;

    for (request, task) in [(&r7, &df7), (&r8, &df8)] {
        let decided = reload(&pool, request).await;
        assert_eq!(decided.state, RequestState::Approved);
        assert_eq!(decided.scope(), Some(Scope::Project));
        assert_eq!(decided.decided_by.as_ref(), Some(&peter));
        assert_eq!(decided_messages(&pool, task.id).await, 1);
    }
    assert_eq!(reload(&pool, &ro).await.state, RequestState::Pending);
    assert_eq!(decided_messages(&pool, other.id).await, 0);
    let approvals: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'request.approve'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(approvals, 2);
}

#[tokio::test]
async fn a_wildcard_entry_approves_covered_hosts_on_its_port_only() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let static_crates = request(&pool, &df7, json!({ "host": "static.crates.io" })).await;
    let index_crates = request(
        &pool,
        &df7,
        json!({ "host": "index.crates.io", "port": 8443 }),
    )
    .await;
    let apex = request(&pool, &df7, json!({ "host": "crates.io" })).await;

    add_project_entry(&pool, &human(), "DF", "*.crates.io", 443).await;

    assert_eq!(
        reload(&pool, &static_crates).await.state,
        RequestState::Approved
    );
    assert_eq!(
        reload(&pool, &index_crates).await.state,
        RequestState::Pending
    );
    assert_eq!(reload(&pool, &apex).await.state, RequestState::Pending);
}

#[tokio::test]
async fn a_request_decided_before_settling_reaches_it_is_skipped() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let pypi = request(&pool, &df7, json!({ "host": "pypi.org" })).await;
    let (peter, roles) = (human(), roles());
    decide(DecisionInput {
        pool: &pool,
        types: &types(),
        request_id: pypi.id,
        decider: &peter,
        roles: &roles,
        decision: Decision::Deny(None),
        addressee: None,
    })
    .await
    .unwrap();
    let actor = Actor {
        principal: &peter,
        roles: &roles,
    };

    let mut tx = pool.begin().await.unwrap();
    let settled = record_approval_in(&mut tx, &NetworkAccess, pypi.id, actor, Scope::Task)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(settled.is_none());
    assert_eq!(reload(&pool, &pypi).await.state, RequestState::Denied);
    assert_eq!(decided_messages(&pool, df7.id).await, 1);
}

#[tokio::test]
async fn approved_for_the_task_creates_a_task_entry_and_settles_only_that_task() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let (df7, df8) = (task(&pool, df).await, task(&pool, df).await);
    let r7 = request(&pool, &df7, json!({ "host": "pypi.org" })).await;
    let r8 = request(&pool, &df8, json!({ "host": "pypi.org" })).await;
    let peter = human();

    let decided = decide(DecisionInput {
        pool: &pool,
        types: &types(),
        request_id: r7.id,
        decider: &peter,
        roles: &roles(),
        decision: Decision::Approve(Scope::Task),
        addressee: None,
    })
    .await
    .unwrap();

    assert_eq!(decided.state, RequestState::Approved);
    assert_eq!(decided.scope(), Some(Scope::Task));
    let entries = http_host_entries(&pool).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].scope, HostScope::Task(df7.id.as_uuid()));
    assert_eq!(
        (entries[0].host.as_str(), entries[0].port),
        ("pypi.org", 443)
    );
    let creator: Value =
        sqlx::query_scalar("SELECT actor FROM audit_log WHERE action = 'egress_allowlist.create'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(creator, serde_json::to_value(&peter).unwrap());
    // The decided request gets exactly one decision message, the other task none.
    assert_eq!(decided_messages(&pool, df7.id).await, 1);
    assert_eq!(reload(&pool, &r8).await.state, RequestState::Pending);
}

#[tokio::test]
async fn approving_an_entry_that_exists_already_succeeds() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let first = request(&pool, &df7, json!({ "host": "pypi.org" })).await;
    decide(DecisionInput {
        pool: &pool,
        types: &types(),
        request_id: first.id,
        decider: &human(),
        roles: &roles(),
        decision: Decision::Approve(Scope::Task),
        addressee: None,
    })
    .await
    .unwrap();
    // Raising checks the allowlist; only a request that raced the entry is still pending.
    let second = RequestId::from_uuid(Uuid::now_v7());
    sqlx::query(
        "INSERT INTO agent_requests (id, task_id, kind, approval_type, payload, fingerprint)
         VALUES ($1, $2, 'approval', $3, '{\"host\": \"pypi.org\"}', 'pypi.org:443')",
    )
    .bind(second.as_uuid())
    .bind(df7.id.as_uuid())
    .bind(NETWORK_ACCESS)
    .execute(&pool)
    .await
    .unwrap();

    let decided = decide(DecisionInput {
        pool: &pool,
        types: &types(),
        request_id: second,
        decider: &human(),
        roles: &roles(),
        decision: Decision::Approve(Scope::Task),
        addressee: None,
    })
    .await
    .unwrap();

    assert_eq!(decided.state, RequestState::Approved);
    assert_eq!(http_host_entries(&pool).await.unwrap().len(), 1);
}

async fn run(pool: &PgPool, task: &TaskRow, state: &str) -> RunId {
    let id = RunId::new();
    sqlx::query("INSERT INTO runs (id, task_id, number, state) VALUES ($1, $2, 1, $3)")
        .bind(id.as_uuid())
        .bind(task.id.as_uuid())
        .bind(state)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn pending_for(pool: &PgPool, task: &TaskRow) -> Vec<RequestRow> {
    list_for_task(pool, task.id)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.state == RequestState::Pending)
        .collect()
}

#[tokio::test]
async fn denials_of_an_unknown_host_raise_one_request_from_the_control_plane() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;

    let first = raise_from_denial(&pool, run_id, "statsig.anthropic.com", 443)
        .await
        .unwrap();
    let again = raise_from_denial(&pool, run_id, "statsig.anthropic.com", 443)
        .await
        .unwrap();

    let DenialOutcome::Raised(Raised::Request { request, new: true }) = first else {
        panic!("{first:?}");
    };
    assert!(
        matches!(
            again,
            DenialOutcome::Raised(Raised::Request { new: false, .. })
        ),
        "{again:?}"
    );
    assert_eq!(request.approval_type.as_deref(), Some(NETWORK_ACCESS));
    assert_eq!(
        request.payload,
        json!({ "host": "statsig.anthropic.com", "port": 443 })
    );
    assert_eq!(
        request.reason,
        "The egress proxy denied statsig.anthropic.com:443"
    );
    assert!(!request.blocking);
    assert_eq!(request.run_id, None, "raised by the control plane");
    assert_eq!(pending_for(&pool, &df7).await.len(), 1);
}

#[tokio::test]
async fn a_denial_reported_after_the_host_was_allowed_raises_nothing() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;
    add_host_entry(&pool, HostScope::Task(df7.id.as_uuid()), "pypi.org", 443).await;

    let outcome = raise_from_denial(&pool, run_id, "pypi.org", 443)
        .await
        .unwrap();

    assert_eq!(outcome, DenialOutcome::Raised(Raised::AlreadyGranted));
    assert!(pending_for(&pool, &df7).await.is_empty());
}

#[tokio::test]
async fn a_denial_reported_after_the_run_ended_or_the_task_was_done_raises_nothing() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let project_id = project(&pool, "DF").await;
    let df7 = task(&pool, project_id).await;
    let cancelled = run(&pool, &df7, "cancelled").await;
    let df8 = task(&pool, project_id).await;
    let idle = run(&pool, &df8, "awaiting_input").await;
    sqlx::query("UPDATE tasks SET status = 'waiting' WHERE id = $1")
        .bind(df8.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    mark_task_done(&pool, df8.id, &HashMap::new(), true, human())
        .await
        .unwrap();

    let after_cancel = raise_from_denial(&pool, cancelled, "pypi.org", 443)
        .await
        .unwrap();
    let after_done = raise_from_denial(&pool, idle, "pypi.org", 443)
        .await
        .unwrap();

    assert_eq!(after_cancel, DenialOutcome::RunEnded);
    assert_eq!(after_done, DenialOutcome::TaskClosed);
    assert!(pending_for(&pool, &df7).await.is_empty());
    assert!(pending_for(&pool, &df8).await.is_empty());
}

#[tokio::test]
async fn a_denial_reported_after_cancellation_raises_nothing() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    // The cancelled task's run is still finalizing when the gateway reports.
    let run_id = run(&pool, &df7, "running").await;
    crate::cancel_task(&pool, df7.id, human()).await.unwrap();

    let outcome = raise_from_denial(&pool, run_id, "pypi.org", 443)
        .await
        .unwrap();

    assert_eq!(outcome, DenialOutcome::TaskClosed);
    assert!(pending_for(&pool, &df7).await.is_empty());
}

#[tokio::test]
async fn invalid_or_unknown_denials_raise_nothing() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;

    for (host, port) in [
        ("", 443),
        ("*.evil.com", 443),
        ("pypi.org", 0),
        ("pypi.org", 70_000),
    ] {
        let result = raise_from_denial(&pool, run_id, host, port).await;
        assert!(
            matches!(result, Err(RequestError::Invalid(_))),
            "{host}:{port}"
        );
    }
    let unknown = raise_from_denial(&pool, RunId::new(), "pypi.org", 443)
        .await
        .unwrap();
    assert_eq!(unknown, DenialOutcome::UnknownRun);
    assert!(pending_for(&pool, &df7).await.is_empty());
}

/// Waits until a session of `pool` waits for an advisory lock.
async fn advisory_lock_waiter(pool: &PgPool) {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_locks
                 WHERE locktype = 'advisory' AND NOT granted
                   AND database = (SELECT oid FROM pg_database WHERE datname = current_database())",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting > 0 {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the denial never waited for the allowlist lock");
}

#[tokio::test]
async fn a_denial_handled_while_an_entry_is_created_leaves_no_pending_request() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let project_id = project(&pool, "DF").await;
    let df7 = task(&pool, project_id).await;
    let run_id = run(&pool, &df7, "running").await;
    let (principal, roles) = (human(), roles());
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };

    // The entry's transaction holds the allowlist lock while the denial is handled.
    let mut entry = pool.begin().await.unwrap();
    create_http_host_entry(
        &mut entry,
        HostScope::Project(project_id.as_uuid()),
        "pypi.org",
        443,
        actor,
        None,
    )
    .await
    .unwrap();
    let denial = tokio::spawn({
        let pool = pool.clone();
        async move { raise_from_denial(&pool, run_id, "pypi.org", 443).await }
    });
    advisory_lock_waiter(&pool).await;
    entry.commit().await.unwrap();
    assert_eq!(
        denial.await.unwrap().unwrap(),
        DenialOutcome::Raised(Raised::AlreadyGranted)
    );

    // A denial handled before the entry is settled by it.
    let raised = raise_from_denial(&pool, run_id, "files.pythonhosted.org", 443)
        .await
        .unwrap();
    assert!(
        matches!(
            raised,
            DenialOutcome::Raised(Raised::Request { new: true, .. })
        ),
        "{raised:?}"
    );
    add_project_entry(&pool, &human(), "DF", "files.pythonhosted.org", 443).await;
    assert!(pending_for(&pool, &df7).await.is_empty());
}

async fn add_deny_rule(pool: &PgPool, host: &str) {
    let (principal, roles) = (human(), roles());
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let mut tx = pool.begin().await.unwrap();
    create_deny_rule(&mut tx, host, actor, None).await.unwrap();
    tx.commit().await.unwrap();
}

const DATADOG: &str = "http-intake.logs.us5.datadoghq.com";

#[tokio::test]
async fn a_denial_of_a_denied_host_raises_nothing() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;
    add_deny_rule(&pool, "*.datadoghq.com").await;

    let denied = raise_from_denial(&pool, run_id, DATADOG, 443)
        .await
        .unwrap();
    let other = raise_from_denial(&pool, run_id, "statsig.anthropic.com", 443)
        .await
        .unwrap();

    assert_eq!(denied, DenialOutcome::DenyRule);
    assert!(matches!(other, DenialOutcome::Raised(_)), "{other:?}");
    assert_eq!(pending_for(&pool, &df7).await.len(), 1);
}

#[tokio::test]
async fn an_agent_request_for_a_denied_host_is_refused_and_not_stored() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    add_deny_rule(&pool, "*.datadoghq.com").await;
    let agent = Principal::agent(PersonaId::new(), "Linus", None, df7.id);
    let from = Raise {
        task_id: df7.id,
        run_id: None,
        actor: &agent,
        blocking: false,
    };

    let error = raise_approval(
        &pool,
        &types(),
        from,
        NETWORK_ACCESS,
        json!({ "host": DATADOG }),
        "telemetry",
    )
    .await
    .unwrap_err();

    let RequestError::Refused(text) = error else {
        panic!("{error:?}");
    };
    assert_eq!(
        text,
        format!(
            "{DATADOG} is denied by instance policy (deny rule *.datadoghq.com); do not request it again"
        )
    );
    assert!(list_for_task(&pool, df7.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_new_deny_rule_denies_the_matching_pending_requests_of_every_task() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let ops3 = task(&pool, project(&pool, "OPS").await).await;
    let on_df = request(&pool, &df7, json!({ "host": DATADOG })).await;
    let on_ops = request(&pool, &ops3, json!({ "host": DATADOG, "port": 8443 })).await;
    let unrelated = request(&pool, &df7, json!({ "host": "pypi.org" })).await;

    add_deny_rule(&pool, "*.datadoghq.com").await;

    for denied in [&on_df, &on_ops] {
        let denied = reload(&pool, denied).await;
        assert_eq!(denied.state, RequestState::Denied);
        assert_eq!(
            denied.comment(),
            Some("Denied by deny rule *.datadoghq.com")
        );
    }
    assert_eq!(reload(&pool, &unrelated).await.state, RequestState::Pending);
    assert_eq!(decided_messages(&pool, df7.id).await, 1);
    assert_eq!(decided_messages(&pool, ops3.id).await, 1);
}

/// What the listener delivered before a marker that is published after the action under test:
/// notifications arrive in commit order, so a published deny rule would show up before it.
async fn notifications_before_marker(
    pool: &PgPool,
    notifications: &mut tokio::sync::broadcast::Receiver<Notification>,
) -> Vec<Notification> {
    let marker = Notification::TaskChanged {
        task_id: TaskId::new(),
    };
    publish(pool, &marker).await.unwrap();
    let mut before = Vec::new();
    loop {
        let received =
            tokio::time::timeout(std::time::Duration::from_secs(5), notifications.recv())
                .await
                .expect("the marker never arrived")
                .unwrap();
        if received == marker {
            return before;
        }
        before.push(received);
    }
}

#[tokio::test]
async fn deny_rules_are_audited_with_the_actor_and_published_to_the_gateways() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let notifier = crate::notify::Notifier::start(&pool).await.unwrap();
    let mut notifications = notifier.subscribe();
    let (principal, roles) = (human(), roles());
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let mut tx = pool.begin().await.unwrap();
    let rule = create_deny_rule(&mut tx, "*.datadoghq.com", actor, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    crate::egress::delete_entry(&pool, actor, rule.id)
        .await
        .unwrap();

    let audited: Vec<(String, serde_json::Value, serde_json::Value)> = sqlx::query_as(
        "SELECT action, actor, details FROM audit_log
         WHERE resource_type = 'egress_allowlist' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let actions: Vec<_> = audited.iter().map(|(action, ..)| action.as_str()).collect();
    assert_eq!(
        actions,
        ["egress_deny_rule.create", "egress_deny_rule.delete"]
    );
    for (_, logged_actor, details) in &audited {
        assert_eq!(logged_actor, &serde_json::to_value(&principal).unwrap());
        assert_eq!(details["host"], "*.datadoghq.com");
    }
    let published = notifications_before_marker(&pool, &mut notifications).await;
    assert!(
        published.contains(&Notification::EgressPolicy),
        "{published:?}"
    );
    // Deleted rules raise requests again.
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;
    let raised = raise_from_denial(&pool, run_id, DATADOG, 443)
        .await
        .unwrap();
    assert!(matches!(raised, DenialOutcome::Raised(_)), "{raised:?}");
}

#[tokio::test]
async fn a_denial_handled_while_a_deny_rule_is_created_leaves_no_pending_request() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;
    let (principal, roles) = (human(), roles());
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };

    // The rule's transaction holds the allowlist lock while the denial is handled.
    let mut rule = pool.begin().await.unwrap();
    create_deny_rule(&mut rule, "*.datadoghq.com", actor, None)
        .await
        .unwrap();
    let denial = tokio::spawn({
        let pool = pool.clone();
        async move { raise_from_denial(&pool, run_id, DATADOG, 443).await }
    });
    advisory_lock_waiter(&pool).await;
    rule.commit().await.unwrap();

    assert_eq!(denial.await.unwrap().unwrap(), DenialOutcome::DenyRule);
    assert!(pending_for(&pool, &df7).await.is_empty());
}

async fn edit(pool: &PgPool, id: Uuid, scope: HostScope, kind: &EntryKind) {
    let (principal, roles) = (human(), roles());
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    crate::egress::update_entry(pool, actor, id, scope, kind)
        .await
        .unwrap();
}

fn host_kind(host: &str) -> EntryKind {
    EntryKind::HttpHost {
        host: host.into(),
        port: 443,
    }
}

#[tokio::test]
async fn fixing_a_typo_in_a_project_entry_approves_the_pending_request_it_now_covers() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let df7 = task(&pool, df).await;
    let asked = request(&pool, &df7, json!({ "host": "pypi.org" })).await;
    add_host_entry(&pool, HostScope::Project(df.as_uuid()), "pypi.orgg", 443).await;
    let typo = crate::egress::list_entries(&pool).await.unwrap().remove(0);
    assert_eq!(reload(&pool, &asked).await.state, RequestState::Pending);

    edit(
        &pool,
        typo.id,
        HostScope::Project(df.as_uuid()),
        &host_kind("pypi.org"),
    )
    .await;

    let decided = reload(&pool, &asked).await;
    assert_eq!(decided.state, RequestState::Approved);
    assert_eq!(decided.scope(), Some(Scope::Project));
    assert_eq!(decided_messages(&pool, df7.id).await, 1);
}

#[tokio::test]
async fn widening_a_project_entry_to_instance_scope_approves_requests_of_other_projects() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let ops3 = task(&pool, project(&pool, "OPS").await).await;
    let asked = request(&pool, &ops3, json!({ "host": "github.com" })).await;
    add_host_entry(&pool, HostScope::Project(df.as_uuid()), "github.com", 443).await;
    let entry = crate::egress::list_entries(&pool).await.unwrap().remove(0);
    assert_eq!(reload(&pool, &asked).await.state, RequestState::Pending);

    edit(
        &pool,
        entry.id,
        HostScope::Instance,
        &host_kind("github.com"),
    )
    .await;

    let decided = reload(&pool, &asked).await;
    assert_eq!(decided.state, RequestState::Approved);
    assert_eq!(decided.scope(), Some(Scope::Instance));
}

#[tokio::test]
async fn editing_a_deny_rule_denies_the_pending_requests_it_now_matches() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let asked = request(&pool, &df7, json!({ "host": DATADOG })).await;
    add_deny_rule(&pool, "*.datadoghq.co").await;
    assert_eq!(reload(&pool, &asked).await.state, RequestState::Pending);
    let rule = crate::egress::list_entries(&pool).await.unwrap().remove(0);

    edit(
        &pool,
        rule.id,
        HostScope::Instance,
        &EntryKind::HttpDeny {
            host: "*.datadoghq.com".into(),
        },
    )
    .await;

    let denied = reload(&pool, &asked).await;
    assert_eq!(denied.state, RequestState::Denied);
    assert_eq!(
        denied.comment(),
        Some("Denied by deny rule *.datadoghq.com")
    );
}

#[tokio::test]
async fn a_denial_handled_while_an_entry_is_edited_leaves_no_pending_request() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df = project(&pool, "DF").await;
    let df7 = task(&pool, df).await;
    let run_id = run(&pool, &df7, "running").await;
    add_host_entry(&pool, HostScope::Project(df.as_uuid()), "pypi.orgg", 443).await;
    let typo = crate::egress::list_entries(&pool).await.unwrap().remove(0);

    // Whichever of the two takes the allowlist lock first, the request ends up settled.
    let editing = tokio::spawn({
        let pool = pool.clone();
        let (principal, roles) = (human(), roles());
        async move {
            let actor = Actor {
                principal: &principal,
                roles: &roles,
            };
            crate::egress::update_entry(
                &pool,
                actor,
                typo.id,
                HostScope::Project(df.as_uuid()),
                &host_kind("pypi.org"),
            )
            .await
        }
    });
    let denial = tokio::spawn({
        let pool = pool.clone();
        async move { raise_from_denial(&pool, run_id, "pypi.org", 443).await }
    });
    editing.await.unwrap().unwrap();
    let outcome = denial.await.unwrap().unwrap();

    assert!(
        matches!(
            outcome,
            DenialOutcome::Raised(Raised::AlreadyGranted | Raised::Request { .. })
        ),
        "{outcome:?}"
    );
    assert!(pending_for(&pool, &df7).await.is_empty());
}

#[tokio::test]
async fn deny_always_denies_the_request_and_creates_an_exact_host_rule() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let ops3 = task(&pool, project(&pool, "OPS").await).await;
    let asked = request(&pool, &df7, json!({ "host": DATADOG })).await;
    let same_host = request(&pool, &ops3, json!({ "host": DATADOG, "port": 80 })).await;
    let sibling = request(&pool, &ops3, json!({ "host": "other.datadoghq.com" })).await;
    let (principal, roles) = (human(), roles());

    let decided = deny_always(&pool, asked.id, &principal, &roles, Some(" no "))
        .await
        .unwrap();

    assert_eq!(decided.state, RequestState::Denied);
    assert_eq!(decided.comment(), Some("no"));
    assert_eq!(decided.decided_by.as_ref(), Some(&principal));
    let rules = crate::egress::deny_patterns(&pool).await.unwrap();
    assert_eq!(rules, [DATADOG]);
    assert_eq!(reload(&pool, &same_host).await.state, RequestState::Denied);
    assert_eq!(reload(&pool, &sibling).await.state, RequestState::Pending);
    assert_eq!(decided_messages(&pool, df7.id).await, 1);
}

#[tokio::test]
async fn deny_always_on_a_decided_request_fails_and_creates_no_second_rule() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let asked = request(&pool, &df7, json!({ "host": DATADOG })).await;
    let (principal, roles) = (human(), roles());
    // A deny rule denies the request already.
    let mut tx = pool.begin().await.unwrap();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    create_deny_rule(&mut tx, DATADOG, actor, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let asked = reload(&pool, &asked).await;
    assert_eq!(asked.state, RequestState::Denied);

    let decided = deny_always(&pool, asked.id, &principal, &roles, None).await;

    assert!(matches!(decided, Err(RequestError::AlreadyDecided)));
    assert_eq!(crate::egress::deny_patterns(&pool).await.unwrap().len(), 1);
}

async fn deny(pool: &PgPool, request: &RequestRow) {
    decide(DecisionInput {
        pool,
        types: &types(),
        request_id: request.id,
        decider: &human(),
        roles: &roles(),
        decision: Decision::Deny(None),
        addressee: None,
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn denying_a_network_access_request_publishes_the_egress_policy() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let notifier = crate::notify::Notifier::start(&pool).await.unwrap();
    let mut notifications = notifier.subscribe();
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let network = request(&pool, &df7, json!({ "host": "example.com" })).await;
    let other = request(&pool, &df7, json!({ "host": "pypi.org" })).await;
    let published = notifications_before_marker(&pool, &mut notifications).await;
    assert!(
        !published.contains(&Notification::EgressPolicy),
        "raising publishes no policy: {published:?}"
    );

    deny(&pool, &network).await;
    let published = notifications_before_marker(&pool, &mut notifications).await;
    assert!(
        published.contains(&Notification::EgressPolicy),
        "{published:?}"
    );

    assert_eq!(reload(&pool, &other).await.state, RequestState::Pending);
}

#[tokio::test]
async fn a_denial_of_a_pair_denied_for_the_task_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let project_id = project(&pool, "DF").await;
    let df7 = task(&pool, project_id).await;
    let df8 = task(&pool, project_id).await;
    let (run7, run8) = (
        run(&pool, &df7, "running").await,
        run(&pool, &df8, "running").await,
    );
    let denied = request(&pool, &df7, json!({ "host": "example.com" })).await;
    deny(&pool, &denied).await;

    let again = raise_from_denial(&pool, run7, "Example.com", 443)
        .await
        .unwrap();
    let other_port = raise_from_denial(&pool, run7, "example.com", 8443)
        .await
        .unwrap();
    let other_task = raise_from_denial(&pool, run8, "example.com", 443)
        .await
        .unwrap();

    assert_eq!(again, DenialOutcome::Refused);
    assert!(
        matches!(
            other_port,
            DenialOutcome::Raised(Raised::Request { new: true, .. })
        ),
        "{other_port:?}"
    );
    assert!(
        matches!(
            other_task,
            DenialOutcome::Raised(Raised::Request { new: true, .. })
        ),
        "{other_task:?}"
    );
    assert!(
        pending_for(&pool, &df7)
            .await
            .iter()
            .all(|r| r.payload["port"] != 443)
    );
}

#[tokio::test]
async fn an_entry_added_after_a_deny_allows_the_pair_again() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run7 = run(&pool, &df7, "running").await;
    let denied = request(&pool, &df7, json!({ "host": "example.com" })).await;
    deny(&pool, &denied).await;
    add_host_entry(&pool, HostScope::Task(df7.id.as_uuid()), "example.com", 443).await;

    let outcome = raise_from_denial(&pool, run7, "example.com", 443)
        .await
        .unwrap();

    assert_eq!(outcome, DenialOutcome::Raised(Raised::AlreadyGranted));
}

#[tokio::test]
async fn the_refused_targets_are_the_denied_pairs_of_the_given_tasks() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let project_id = project(&pool, "DF").await;
    let (df7, df8, df9) = (
        task(&pool, project_id).await,
        task(&pool, project_id).await,
        task(&pool, project_id).await,
    );
    for (task, payload) in [
        (&df7, json!({ "host": "example.com" })),
        (
            &df7,
            json!({ "host": "Telemetry.example.org", "port": 8443 }),
        ),
        (&df8, json!({ "host": "example.com" })),
        (&df9, json!({ "host": "example.com" })),
    ] {
        let raised = request(&pool, task, payload).await;
        deny(&pool, &raised).await;
    }
    // Pending and approved requests refuse nothing.
    request(&pool, &df7, json!({ "host": "pending.example.com" })).await;
    let approved = request(&pool, &df7, json!({ "host": "approved.example.com" })).await;
    decide(DecisionInput {
        pool: &pool,
        types: &types(),
        request_id: approved.id,
        decider: &human(),
        roles: &roles(),
        decision: Decision::Approve(Scope::Task),
        addressee: None,
    })
    .await
    .unwrap();

    let refused = refused_targets(&pool, &[df7.id.as_uuid(), df8.id.as_uuid()])
        .await
        .unwrap();

    let mut pairs = refused.get(&df7.id.as_uuid()).cloned().unwrap();
    pairs.sort();
    assert_eq!(
        pairs,
        [
            ("example.com".to_string(), 443),
            ("telemetry.example.org".to_string(), 8443)
        ]
    );
    assert_eq!(
        refused.get(&df8.id.as_uuid()),
        Some(&vec![("example.com".to_string(), 443)])
    );
    assert!(!refused.contains_key(&df9.id.as_uuid()));
}

fn at(seconds: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + seconds).unwrap()
}

async fn held(pool: &PgPool, run_id: RunId, until: Timestamp) -> RequestRow {
    match raise_from_hold(pool, run_id, "pypi.org", 443, Some(until))
        .await
        .unwrap()
    {
        DenialOutcome::Raised(Raised::Request { request, .. }) => *request,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_hold_report_stores_its_deadline_on_the_raised_request() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;

    let request = held(&pool, run_id, at(60)).await;

    assert_eq!(request.held_until, Some(at(60)));
    assert_eq!(reload(&pool, &request).await.held_until, Some(at(60)));
    let listed = list_for_task(&pool, df7.id).await.unwrap();
    assert_eq!(listed[0].held_until, Some(at(60)));
}

#[tokio::test]
async fn a_report_without_a_hold_leaves_the_request_without_a_deadline() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;

    let outcome = raise_from_denial(&pool, run_id, "pypi.org", 443)
        .await
        .unwrap();

    let DenialOutcome::Raised(Raised::Request { request, .. }) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(request.held_until, None);
}

#[tokio::test]
async fn the_request_keeps_the_later_deadline_and_a_retry_after_a_timed_out_hold_extends_it() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;
    held(&pool, run_id, at(60)).await;

    // An older report of another gateway pod, arriving late.
    let late = held(&pool, run_id, at(30)).await;
    assert_eq!(late.held_until, Some(at(60)));

    // The hold timed out at 60; the retry at 65 is held until 125 and reported again.
    let retry = held(&pool, run_id, at(125)).await;
    assert_eq!(retry.held_until, Some(at(125)));
    assert_eq!(reload(&pool, &retry).await.held_until, Some(at(125)));
    assert_eq!(pending_for(&pool, &df7).await.len(), 1, "one request");

    // A denial without a hold keeps the deadline.
    raise_from_denial(&pool, run_id, "pypi.org", 443)
        .await
        .unwrap();
    assert_eq!(reload(&pool, &retry).await.held_until, Some(at(125)));
}

#[tokio::test]
async fn a_new_deadline_on_a_pending_request_publishes_the_request_change() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let notifier = crate::notify::Notifier::start(&pool).await.unwrap();
    let mut notifications = notifier.subscribe();
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;
    let request = held(&pool, run_id, at(60)).await;
    notifications_before_marker(&pool, &mut notifications).await;

    held(&pool, run_id, at(125)).await;

    let published = notifications_before_marker(&pool, &mut notifications).await;
    let changed = Notification::RequestChanged {
        task_id: df7.id,
        request_id: request.id,
    };
    assert!(published.contains(&changed), "{published:?}");
}

#[tokio::test]
async fn the_end_of_the_holding_run_clears_the_deadline_and_keeps_the_request_pending() {
    use df_core::RunOutcome;
    use df_core::run_transition::{RunEnd, RunEvent};

    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let notifier = crate::notify::Notifier::start(&pool).await.unwrap();
    let mut notifications = notifier.subscribe();
    let df7 = task(&pool, project(&pool, "DF").await).await;
    let run_id = run(&pool, &df7, "running").await;
    let request = held(
        &pool,
        run_id,
        Timestamp::now() + jiff::SignedDuration::from_mins(1),
    )
    .await;
    notifications_before_marker(&pool, &mut notifications).await;

    let mut tx = pool.begin().await.unwrap();
    let end = RunEvent::Ended(RunEnd::failure(run_id, RunOutcome::Failed, "crashed"));
    crate::run_events::apply_run_event(&mut tx, run_id, end, &crate::run_events::RunEnv::none())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let reloaded = reload(&pool, &request).await;
    assert_eq!(reloaded.held_until, None);
    assert_eq!(reloaded.state, RequestState::Pending);
    let published = notifications_before_marker(&pool, &mut notifications).await;
    let changed = Notification::RequestChanged {
        task_id: df7.id,
        request_id: request.id,
    };
    assert!(published.contains(&changed), "{published:?}");
}

// Spec "No new content for deleted tasks": a task-scoped egress rule for a deleted task is
// refused (`task-retention` D9) — a rule added after the delete would survive until the purge.
#[tokio::test]
async fn a_task_scoped_rule_for_a_deleted_task_is_refused() {
    let pool = df_test_postgres::migrated_pool(&crate::MIGRATOR).await;
    let df7 = task(&pool, project(&pool, "DF").await).await;
    // A deletable task: completed, no runs.
    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(df7.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    crate::task_retention::delete_task(
        &mut tx,
        &df7.key,
        &human(),
        crate::task_retention::DeletePolicy::Manual,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let (principal, roles) = (human(), roles());
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    let mut tx = pool.begin().await.unwrap();
    let error = create_http_host_entry(
        &mut tx,
        HostScope::Task(df7.id.as_uuid()),
        "pypi.org",
        443,
        actor,
        None,
    )
    .await
    .unwrap_err();

    assert!(
        matches!(&error, DbError::TaskDeleted(key) if *key == df7.key),
        "{error}"
    );
    let rules: i64 = sqlx::query_scalar("SELECT count(*) FROM egress_allowlist WHERE task_id = $1")
        .bind(df7.id.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rules, 0, "no rule is stored");
}
