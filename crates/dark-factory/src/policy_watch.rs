//! The `PolicyWatch` server on the internal port: what its snapshots are built from and how it is
//! served until the replica stops.

use std::sync::Arc;

use df_core::InstanceConfig;
use df_core::stop::stop_requested;
use df_db::PgPool;
use df_gateway_control::PolicySources;
use tokio::sync::watch;
use tracing::error;

/// What the `PolicyWatch` server is built from.
pub(crate) struct PolicyWatchContext {
    pool: PgPool,
    notifier: Arc<df_db::Notifier>,
    sources: PolicySources,
    git: df_gateway_control::snapshot::GitSettings,
    metrics: Arc<df_agent_channel::Metrics>,
}

/// Records the tokens of stored gateway usage records as `df.agent.tokens` (runs) and
/// `df.minion.tokens` (the factory minion).
struct UsageTokens {
    agent: Arc<df_agent_channel::Metrics>,
    minion: df_minion::Metrics,
}

impl df_gateway_control::TokenCounter for UsageTokens {
    fn record_tokens(
        &self,
        project: &str,
        persona: &str,
        model: &str,
        counts: [(&'static str, u64); 4],
    ) {
        self.agent.record_tokens(project, persona, model, counts);
    }

    fn record_minion_tokens(&self, job: &str, model: &str, counts: [(&'static str, u64); 4]) {
        self.minion.record_tokens(job, model, counts);
    }
}

impl PolicyWatchContext {
    pub(crate) fn new(
        cfg: &InstanceConfig,
        pool: &PgPool,
        notifier: &Arc<df_db::Notifier>,
        sources: PolicySources,
        metrics: &Arc<df_agent_channel::Metrics>,
    ) -> Self {
        Self {
            pool: pool.clone(),
            notifier: notifier.clone(),
            sources,
            git: df_gateway_control::snapshot::GitSettings::from_config(&cfg.agent, &cfg.network),
            metrics: metrics.clone(),
        }
    }
}

/// Serves `PolicyWatch` to the gateway pods on the internal port until `stop` is set.
pub(crate) async fn serve_policy_watch(
    gateway: String,
    ctx: PolicyWatchContext,
    incoming: df_tls::MtlsIncoming,
    mut stop: watch::Receiver<bool>,
) {
    let token = tokio_util::sync::CancellationToken::new();
    let service = df_gateway_control::PolicyService::new(
        ctx.pool,
        ctx.notifier,
        ctx.sources,
        ctx.git,
        token.clone(),
    );
    let cancel = token.clone();
    let canceller = async move {
        stop_requested(&mut stop).await;
        cancel.cancel();
    };
    let (served, ()) = tokio::join!(
        df_gateway_control::serve_internal(
            service,
            Arc::new(UsageTokens {
                agent: ctx.metrics,
                minion: df_minion::Metrics::default(),
            }),
            incoming,
            Some(gateway),
            token
        ),
        canceller
    );
    if let Err(err) = served {
        error!(error = %err, "policy watch server failed");
    }
}
