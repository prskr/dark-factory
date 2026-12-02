//! The `PolicyWatch` server on the internal port: what its snapshots are built from and how it is
//! served until the replica stops.

use std::sync::Arc;

use df_core::InstanceConfig;
use df_db::PgPool;
use tokio::sync::watch;
use tracing::error;

use crate::stopped;

/// What `PolicyWatch` builds its snapshots from.
pub(crate) struct PolicySources {
    pool: PgPool,
    notifier: Arc<df_db::Notifier>,
    secrets: Arc<dyn df_core::SecretStore>,
    git: df_gateway_control::snapshot::GitSettings,
    metrics: Arc<df_agent_channel::Metrics>,
}

/// Records the tokens of stored gateway usage records as `df.agent.tokens`.
struct AgentTokens(Arc<df_agent_channel::Metrics>);

impl df_gateway_control::TokenCounter for AgentTokens {
    fn record_tokens(&self, model: &str, counts: [(&'static str, u64); 4]) {
        self.0.record_tokens(model, counts);
    }
}

impl PolicySources {
    pub(crate) fn new(
        cfg: &InstanceConfig,
        pool: &PgPool,
        notifier: &Arc<df_db::Notifier>,
        secrets: &Arc<dyn df_core::SecretStore>,
        metrics: &Arc<df_agent_channel::Metrics>,
    ) -> Self {
        Self {
            pool: pool.clone(),
            notifier: notifier.clone(),
            secrets: secrets.clone(),
            git: df_gateway_control::snapshot::GitSettings::from_config(&cfg.agent, &cfg.network),
            metrics: metrics.clone(),
        }
    }
}

/// Serves `PolicyWatch` to the gateway pods on the internal port until `stop` is set.
pub(crate) async fn serve_policy_watch(
    gateway: String,
    sources: PolicySources,
    incoming: df_tls::MtlsIncoming,
    stop: watch::Receiver<bool>,
) {
    let token = tokio_util::sync::CancellationToken::new();
    let service = df_gateway_control::PolicyService::new(
        sources.pool,
        sources.notifier,
        sources.secrets,
        sources.git,
        token.clone(),
    );
    let cancel = token.clone();
    let canceller = async move {
        stopped(stop).await;
        cancel.cancel();
    };
    let (served, ()) = tokio::join!(
        df_gateway_control::serve_internal(
            service,
            Arc::new(AgentTokens(sources.metrics)),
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
