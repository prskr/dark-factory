//! Network-access decisions in the snapshot (task entries, deny rules, refused host and port
//! pairs) and how they reach a gateway.

use anyhow::Result;
use df_core::{Principal, RunId, UserId};
use df_db::catalog::Actor;
use df_db::network_access::{DenialOutcome, raise_from_denial};
use df_db::requests::{ApprovalTypes, Decision, DecisionInput, Raised, decide};
use df_proto::gateway::v1::PolicyUpdate;

use super::*;

fn refused(update: &PolicyUpdate, task_key: &str) -> Vec<(String, u32)> {
    sandboxes(update)
        .iter()
        .filter(|sandbox| sandbox.task_key == task_key)
        .flat_map(|sandbox| &sandbox.refused)
        .map(|pair| (pair.host.clone(), pair.port))
        .collect()
}

fn board_member() -> (Principal, Vec<String>) {
    (
        Principal::human(UserId::new(), "Peter"),
        vec!["board-member".to_string()],
    )
}

#[tokio::test]
async fn the_snapshot_lists_deny_rules_and_the_denied_pairs_of_each_task() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    let other = insert_task(&pool, seed.project, seed.persona, 2).await?;
    let df7 = insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    insert_run(&pool, other, 1, "running", Some("10.1.0.8")).await?;
    let (principal, roles) = board_member();
    let actor = Actor {
        principal: &principal,
        roles: &roles,
    };
    df_db::egress::add_deny_rule(&pool, "*.datadoghq.com", actor).await?;
    let raised = raise_from_denial(&pool, RunId::from_uuid(df7), "example.com", 443).await?;
    let DenialOutcome::Raised(Raised::Request { request, .. }) = raised else {
        anyhow::bail!("no request raised: {raised:?}");
    };
    // Pending: refuses nothing yet.
    let update = build_snapshot(&pool, Arc::new(TestSecrets::new("t")), &git_settings()).await?;
    assert!(refused(&update, "DF-1").is_empty());

    decide(DecisionInput {
        pool: &pool,
        types: &ApprovalTypes::builtin(),
        request_id: request.id,
        decider: &principal,
        roles: &roles,
        decision: Decision::Deny(None),
        addressee: None,
    })
    .await?;

    let update = build_snapshot(&pool, Arc::new(TestSecrets::new("t")), &git_settings()).await?;
    let snapshot = update.snapshot.as_ref().unwrap();
    assert_eq!(snapshot.deny_rules, ["*.datadoghq.com"]);
    assert_eq!(refused(&update, "DF-1"), [("example.com".to_string(), 443)]);
    assert!(
        refused(&update, "DF-2").is_empty(),
        "other tasks are unaffected"
    );
    Ok(())
}

#[tokio::test]
async fn denying_a_request_reaches_the_gateway_within_a_second() -> Result<()> {
    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    let run = insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let raised = raise_from_denial(&pool, RunId::from_uuid(run), "example.com", 443).await?;
    let DenialOutcome::Raised(Raised::Request { request, .. }) = raised else {
        anyhow::bail!("no request raised: {raised:?}");
    };
    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let replica = Replica::start(&pool, &pki).await?;
    let (files, _dir) = gateway_credentials(&pki)?;
    let channel = gateway_connector(files)
        .connect(&replica.addr.to_string())
        .await?;
    let mut updates = watch(channel).await?;
    let first = next(&mut updates).await?;
    assert!(refused(&first, "DF-1").is_empty());

    let (principal, roles) = board_member();
    decide(DecisionInput {
        pool: &pool,
        types: &ApprovalTypes::builtin(),
        request_id: request.id,
        decider: &principal,
        roles: &roles,
        decision: Decision::Deny(None),
        addressee: None,
    })
    .await?;

    let update = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let update = next(&mut updates).await?;
            if !refused(&update, "DF-1").is_empty() {
                return anyhow::Ok(update);
            }
        }
    })
    .await??;
    assert_eq!(refused(&update, "DF-1"), [("example.com".to_string(), 443)]);
    replica.stop().await;
    Ok(())
}

#[tokio::test]
async fn a_report_of_a_hold_stores_its_deadline_and_a_report_of_a_refused_pair_raises_nothing()
-> Result<()> {
    use df_proto::gateway::v1::Denial;
    use df_proto::gateway::v1::gateway_events_client::GatewayEventsClient;
    use df_proto::pbjson_types::Timestamp;

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    let run = insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let pki = TestPki::new().map_err(anyhow::Error::from_boxed)?;
    let replica = Replica::start(&pool, &pki).await?;
    let (files, _dir) = gateway_credentials(&pki)?;
    let channel = gateway_connector(files)
        .connect(&replica.addr.to_string())
        .await?;
    let mut client = GatewayEventsClient::new(channel);
    let mut report = async |host: &str, hold_until: Option<i64>| {
        let denial = Denial {
            run_id: run.to_string(),
            host: host.into(),
            port: 443,
            at: None,
            hold_until: hold_until.map(|seconds| Timestamp { seconds, nanos: 0 }),
        };
        tokio::time::timeout(Duration::from_secs(5), client.report_denial(denial)).await??;
        anyhow::Ok(())
    };

    report("pypi.org", Some(1_800_000_060)).await?;
    report("pypi.org", Some(1_800_000_030)).await?;
    let held: Vec<(String, Option<i64>)> = sqlx::query_as(
        "SELECT fingerprint, extract(epoch FROM held_until)::bigint FROM agent_requests
         WHERE task_id = $1 AND state = 'pending'",
    )
    .bind(seed.task)
    .fetch_all(&pool)
    .await?;
    assert_eq!(held, [("pypi.org:443".to_owned(), Some(1_800_000_060))]);

    let raised = raise_from_denial(&pool, RunId::from_uuid(run), "example.com", 443).await?;
    let DenialOutcome::Raised(Raised::Request { request, .. }) = raised else {
        anyhow::bail!("no request raised: {raised:?}");
    };
    let (principal, roles) = board_member();
    decide(DecisionInput {
        pool: &pool,
        types: &ApprovalTypes::builtin(),
        request_id: request.id,
        decider: &principal,
        roles: &roles,
        decision: Decision::Deny(None),
        addressee: None,
    })
    .await?;
    report("example.com", Some(1_800_000_060)).await?;
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_requests WHERE task_id = $1 AND state = 'pending'",
    )
    .bind(seed.task)
    .fetch_one(&pool)
    .await?;
    assert_eq!(pending, 1, "the refused pair raised no request");
    replica.stop().await;
    Ok(())
}

#[tokio::test]
async fn approving_a_network_access_request_for_the_task_reaches_the_run_snapshot() -> Result<()> {
    use df_db::requests::Scope;

    let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
    let seed = seed(&pool).await?;
    let run = insert_run(&pool, seed.task, 1, "running", Some("10.1.0.7")).await?;
    let raised = raise_from_denial(&pool, RunId::from_uuid(run), "pypi.org", 443).await?;
    let DenialOutcome::Raised(Raised::Request { request, new: true }) = raised else {
        anyhow::bail!("no request raised: {raised:?}");
    };
    let notifier = Notifier::start(&pool).await?;
    let mut notifications = notifier.subscribe();
    let (principal, roles) = board_member();

    decide(DecisionInput {
        pool: &pool,
        types: &ApprovalTypes::builtin(),
        request_id: request.id,
        decider: &principal,
        roles: &roles,
        decision: Decision::Approve(Scope::Task),
        addressee: None,
    })
    .await?;

    tokio::time::timeout(Duration::from_secs(5), async {
        while notifications.recv().await? != Notification::EgressPolicy {}
        anyhow::Ok(())
    })
    .await??;
    let update = build_snapshot(&pool, Arc::new(TestSecrets::new("t")), &git_settings()).await?;
    let sandboxes = sandboxes(&update);
    let [sandbox] = sandboxes else {
        anyhow::bail!("expected one sandbox: {update:?}");
    };
    let hosts: Vec<_> = sandbox
        .hosts
        .iter()
        .map(|h| (h.pattern.as_str(), h.port, h.scope.as_str()))
        .collect();
    assert_eq!(hosts, [("pypi.org", 443, "task")]);
    Ok(())
}
