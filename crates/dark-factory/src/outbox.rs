//! The outbox dispatcher and its handlers: the pull request forge actions (`pr.mark_draft`,
//! `pr.sync`), the creation of approved issues (`issue.create`) and, with a signing key, the delivery of lifecycle events.

use std::sync::Arc;

use df_core::ForgeClient;
use df_core::config::SchedulingConfig;
use df_db::outbox::{Dispatcher, OutboxHandler};
use df_db::{Notifier, PgPool};
use df_orchestrator::issues::IssueCreateHandler;
use df_orchestrator::pr::mark_draft::MarkDraftHandler;
use df_orchestrator::pr::sync::PrSyncHandler;
use opentelemetry::metrics::Meter;

use crate::lifecycle_events::Delivery;
use crate::lifecycle_events::client::Clients;
use crate::lifecycle_events::handler::DeliverHandler;

/// The outbox dispatcher with the [`handlers`], a second one with the minion's handlers and a
/// third one with the `summary` handler only. A model call takes up to 90 s and a batch waits for
/// its slowest job, so the minion's jobs run apart from the pull request actions and the
/// lifecycle events (factory-minion design D8); a summary call takes up to 300 s and would make
/// the titles wait, so it has a dispatcher of its own (better-continuation-summary design D6).
/// Each dispatcher knows the kinds of the others, so that `cleanup` does not warn about them.
#[expect(
    clippy::too_many_arguments,
    reason = "the composition root hands each dispatcher its inputs"
)]
pub(crate) fn dispatchers(
    pool: &PgPool,
    notifier: &Arc<Notifier>,
    delivery: Delivery,
    forge: Arc<dyn ForgeClient>,
    minion: Vec<Arc<dyn OutboxHandler>>,
    summary: Arc<dyn OutboxHandler>,
    scheduling: &SchedulingConfig,
    meter: &Meter,
) -> Result<[Dispatcher; 3], reqwest::Error> {
    let handlers = handlers(pool, delivery, forge, scheduling, meter)?;
    let summary = vec![summary];
    let kinds = |handlers: &[Arc<dyn OutboxHandler>]| -> Vec<&'static str> {
        handlers.iter().map(|handler| handler.kind()).collect()
    };
    let known: Vec<&'static str> = [kinds(&handlers), kinds(&minion), kinds(&summary)].concat();
    let dispatcher = |handlers| {
        Dispatcher::new(pool.clone(), notifier.clone(), handlers, meter)
            .with_poll_interval(scheduling.tick())
            .with_known_kinds(known.clone())
    };
    Ok([
        dispatcher(handlers),
        dispatcher(minion),
        dispatcher(summary),
    ])
}

/// The pull request handlers always, the lifecycle event delivery handler only with a signing
/// key (feature on).
fn handlers(
    pool: &PgPool,
    delivery: Delivery,
    forge: Arc<dyn ForgeClient>,
    scheduling: &SchedulingConfig,
    meter: &Meter,
) -> Result<Vec<Arc<dyn OutboxHandler>>, reqwest::Error> {
    let retry_base = scheduling.forge_retry_base();
    let mut handlers: Vec<Arc<dyn OutboxHandler>> = vec![
        Arc::new(MarkDraftHandler::new(
            pool.clone(),
            forge.clone(),
            retry_base,
        )),
        Arc::new(PrSyncHandler::new(pool.clone(), forge.clone(), retry_base)),
        Arc::new(IssueCreateHandler::new(pool.clone(), forge, retry_base)),
    ];
    if let Some(key) = delivery.signing_key {
        let clients = Clients::new(delivery.project_targets)?;
        let deliver = DeliverHandler::new(pool.clone(), key, Arc::new(clients), meter);
        handlers.push(Arc::new(deliver));
    }
    Ok(handlers)
}

#[cfg(test)]
mod tests {
    use df_core::public_address::ProjectTargets;
    use df_core::testing::FakeForgeClient;
    use df_db::create_issue::ISSUE_CREATE_KIND;
    use df_db::lifecycle_events::DELIVER_KIND;
    use df_db::tasks::{MARK_DRAFT_KIND, PR_SYNC_KIND};

    use super::*;
    use crate::lifecycle_events::signing;

    #[tokio::test]
    async fn the_dispatcher_always_registers_the_pr_handlers_and_delivery_only_with_a_key() {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let meter = opentelemetry::global::meter("test");
        let forge = || -> Arc<dyn ForgeClient> { Arc::new(FakeForgeClient::new()) };
        let kinds = |handlers: Vec<Arc<dyn OutboxHandler>>| -> Vec<&str> {
            handlers.iter().map(|h| h.kind()).collect()
        };

        let scheduling = SchedulingConfig::default();
        let off = handlers(&pool, Delivery::default(), forge(), &scheduling, &meter).unwrap();
        let on = handlers(
            &pool,
            Delivery {
                signing_key: Some(Arc::new(signing::testing::generate())),
                project_targets: ProjectTargets::PublicHttps,
            },
            forge(),
            &scheduling,
            &meter,
        )
        .unwrap();

        assert_eq!(
            kinds(off),
            [MARK_DRAFT_KIND, PR_SYNC_KIND, ISSUE_CREATE_KIND]
        );
        assert_eq!(
            kinds(on),
            [
                MARK_DRAFT_KIND,
                PR_SYNC_KIND,
                ISSUE_CREATE_KIND,
                DELIVER_KIND
            ]
        );
    }

    /// A minion handler of `kind` that does not return until it is let go.
    struct Blocked(&'static str, Arc<tokio::sync::Notify>);

    #[async_trait::async_trait]
    impl OutboxHandler for Blocked {
        fn kind(&self) -> &'static str {
            self.0
        }

        fn retry_policy(&self) -> df_db::outbox::RetryPolicy {
            df_db::outbox::RetryPolicy {
                base: std::time::Duration::from_secs(30),
                cap: std::time::Duration::from_secs(600),
                give_up_after: std::time::Duration::from_hours(1),
                lease: std::time::Duration::from_secs(120),
            }
        }

        async fn handle(
            &self,
            _payload: &serde_json::Value,
        ) -> Result<(), df_db::outbox::JobError> {
            self.1.notified().await;
            Ok(())
        }
    }

    /// A handler of `kind` that finishes at once.
    struct Immediate(&'static str);

    #[async_trait::async_trait]
    impl OutboxHandler for Immediate {
        fn kind(&self) -> &'static str {
            self.0
        }

        fn retry_policy(&self) -> df_db::outbox::RetryPolicy {
            Blocked(self.0, Arc::default()).retry_policy()
        }

        async fn handle(
            &self,
            _payload: &serde_json::Value,
        ) -> Result<(), df_db::outbox::JobError> {
            Ok(())
        }
    }

    /// The three dispatchers with the given minion and summary handlers.
    async fn build_dispatchers(
        pool: &PgPool,
        minion: Vec<Arc<dyn OutboxHandler>>,
        summary: Arc<dyn OutboxHandler>,
    ) -> [Dispatcher; 3] {
        let notifier = Arc::new(Notifier::start(pool).await.unwrap());
        dispatchers(
            pool,
            &notifier,
            Delivery::default(),
            Arc::new(FakeForgeClient::new()),
            minion,
            summary,
            &SchedulingConfig::default(),
            &opentelemetry::global::meter("test"),
        )
        .unwrap()
    }

    async fn enqueue(pool: &PgPool, kind: &str, payload: serde_json::Value) {
        let mut tx = pool.begin().await.unwrap();
        df_db::outbox::enqueue(&mut tx, kind, &payload)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    // Scenario "Summary jobs do not delay titles".
    #[tokio::test]
    async fn a_title_job_runs_while_the_summary_dispatcher_waits_on_blocked_summary_jobs() {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let gate = Arc::new(tokio::sync::Notify::new());
        let [_main, minion, summary] = build_dispatchers(
            &pool,
            vec![Arc::new(Immediate(df_db::minion::TASK_TITLE_KIND))],
            Arc::new(Blocked(
                df_db::minion::CONTINUATION_SUMMARY_KIND,
                gate.clone(),
            )),
        )
        .await;
        for _ in 0..2 {
            enqueue(
                &pool,
                df_db::minion::CONTINUATION_SUMMARY_KIND,
                serde_json::json!({ "task_id": uuid::Uuid::now_v7() }),
            )
            .await;
        }
        enqueue(&pool, df_db::minion::TASK_TITLE_KIND, serde_json::json!({})).await;
        let summary = Arc::new(summary);
        let blocked = tokio::spawn({
            let summary = summary.clone();
            async move { summary.run_due().await }
        });
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM outbox WHERE kind = $1 AND attempts > 0",
            )
            .bind(df_db::minion::CONTINUATION_SUMMARY_KIND)
            .fetch_one(&pool)
            .await
            .unwrap()
                < 2
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the summary dispatcher claims both jobs within 10 seconds");

        let claimed = tokio::time::timeout(std::time::Duration::from_secs(10), minion.run_due())
            .await
            .expect("the minion dispatcher is not held up by summary jobs")
            .unwrap();

        assert_eq!(claimed, 1, "only the title job is the minion dispatcher's");
        assert!(job_is_done(&pool, df_db::minion::TASK_TITLE_KIND).await);
        assert!(!job_is_done(&pool, df_db::minion::CONTINUATION_SUMMARY_KIND).await);
        blocked.abort();
    }

    // Scenario "Restart during a summary job": the job waits in the outbox, a dispatcher that is
    // built after the restart claims and finishes it.
    #[tokio::test]
    async fn a_pending_summary_job_runs_on_the_summary_dispatcher_after_a_restart_and_stores_the_summary()
     {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let env = df_agent_channel::testing::Env::new(pool.clone()).await;
        sqlx::query("UPDATE projects SET continuation_summary = 'minion'")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE minion_settings SET provider_id = (SELECT id FROM model_providers LIMIT 1), \
             model_id = 'claude-sonnet-5-5'",
        )
        .execute(&pool)
        .await
        .unwrap();
        let run = env.insert_run(env.task.id, 1, "running").await;
        let said = df_proto::transcript::v1::Event {
            schema_version: 1,
            turn_id: "t1".into(),
            kind: Some(df_proto::transcript::v1::event::Kind::AgentMessageChunk(
                df_proto::transcript::v1::AgentMessageChunk {
                    message_id: "m1".into(),
                    content: Some(df_proto::transcript::v1::ContentBlock::text("fixed it")),
                },
            )),
            ..Default::default()
        };
        let item = df_db::transcript::testing::store_event(&pool, env.task.id, run, 1, said)
            .await
            .unwrap()
            .expect("a new item");
        sqlx::query("UPDATE runs SET state = 'succeeded' WHERE id = $1")
            .bind(run.as_uuid())
            .execute(&pool)
            .await
            .unwrap();
        enqueue(
            &pool,
            df_db::minion::CONTINUATION_SUMMARY_KIND,
            serde_json::json!({ "task_id": env.task.id }),
        )
        .await;

        // The dispatchers and the handler are built from scratch, as after a restart.
        let answer = "## Requests and intent\nfix\n\n## User messages\nnone\n\n## Next step\ndone";
        let minion = Arc::new(df_minion::Minion::new(
            Arc::new(df_minion::FakeModelCall::text(answer)),
            pool.clone(),
            df_minion::Metrics::new(&opentelemetry::global::meter("test")),
        ));
        let [main, minion_dispatcher, summary] = build_dispatchers(
            &pool,
            vec![Arc::new(Immediate(df_db::minion::TASK_TITLE_KIND))],
            df_agent_channel::summary::handler(minion, pool.clone()),
        )
        .await;

        assert_eq!(main.run_due().await.unwrap(), 0, "not the PR dispatcher's");
        assert_eq!(
            minion_dispatcher.run_due().await.unwrap(),
            0,
            "not the minion's"
        );
        assert_eq!(summary.run_due().await.unwrap(), 1);
        assert!(job_is_done(&pool, df_db::minion::CONTINUATION_SUMMARY_KIND).await);
        let stored = df_db::task_summaries::get(&pool, env.task.id)
            .await
            .unwrap()
            .expect("a stored summary");
        assert_eq!(
            (stored.covers_through, stored.text.as_str()),
            (item, answer)
        );
    }

    async fn job_is_done(pool: &PgPool, kind: &str) -> bool {
        sqlx::query_scalar("SELECT bool_and(done_at IS NOT NULL) FROM outbox WHERE kind = $1")
            .bind(kind)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_pr_job_runs_while_the_minion_dispatcher_waits_on_blocked_handlers() {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let notifier = Arc::new(Notifier::start(&pool).await.unwrap());
        let meter = opentelemetry::global::meter("test");
        let gate = Arc::new(tokio::sync::Notify::new());
        let [main, minion, _summary] = dispatchers(
            &pool,
            &notifier,
            Delivery::default(),
            Arc::new(FakeForgeClient::new()),
            vec![Arc::new(Blocked(
                df_db::minion::TASK_TITLE_KIND,
                gate.clone(),
            ))],
            Arc::new(Immediate(df_db::minion::CONTINUATION_SUMMARY_KIND)),
            &SchedulingConfig::default(),
            &meter,
        )
        .unwrap();
        let mut tx = pool.begin().await.unwrap();
        df_db::outbox::enqueue(
            &mut tx,
            df_db::minion::TASK_TITLE_KIND,
            &serde_json::json!({}),
        )
        .await
        .unwrap();
        df_db::outbox::enqueue(
            &mut tx,
            PR_SYNC_KIND,
            &serde_json::json!({ "task_id": uuid::Uuid::now_v7(), "open": false }),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let minion = Arc::new(minion);
        let blocked = tokio::spawn({
            let minion = minion.clone();
            async move { minion.run_due().await }
        });
        // The blocked handler runs once the minion dispatcher claimed its job.
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !sqlx::query_scalar::<_, bool>(
                "SELECT bool_or(attempts > 0) FROM outbox WHERE kind = $1",
            )
            .bind(df_db::minion::TASK_TITLE_KIND)
            .fetch_one(&pool)
            .await
            .unwrap()
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the minion dispatcher claims its job within 10 seconds");

        let claimed = tokio::time::timeout(std::time::Duration::from_secs(10), main.run_due())
            .await
            .expect("the PR dispatcher is not held up by the minion's jobs")
            .unwrap();

        assert_eq!(claimed, 1, "only the PR job is the dispatcher's");
        assert!(job_is_done(&pool, PR_SYNC_KIND).await);
        assert!(!job_is_done(&pool, df_db::minion::TASK_TITLE_KIND).await);
        gate.notify_one();
        blocked.await.unwrap().unwrap();
        assert!(job_is_done(&pool, df_db::minion::TASK_TITLE_KIND).await);
    }

    #[tokio::test]
    async fn the_pr_handlers_retry_after_the_configured_base() {
        let pool = df_test_postgres::migrated_pool(&df_db::MIGRATOR).await;
        let meter = opentelemetry::global::meter("test");
        let forge: Arc<dyn ForgeClient> = Arc::new(FakeForgeClient::new());
        let base = |scheduling: &SchedulingConfig| -> Vec<std::time::Duration> {
            handlers(
                &pool,
                Delivery::default(),
                forge.clone(),
                scheduling,
                &meter,
            )
            .unwrap()
            .iter()
            .map(|h| h.retry_policy().base)
            .collect()
        };

        assert_eq!(
            base(&SchedulingConfig::default()),
            [std::time::Duration::from_secs(30); 3]
        );
        let fast = SchedulingConfig {
            forge_retry_base_seconds: 2,
            ..SchedulingConfig::default()
        };
        assert_eq!(base(&fast), [std::time::Duration::from_secs(2); 3]);
    }
}
