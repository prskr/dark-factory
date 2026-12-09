//! Wires the factory minion: its model calls go to the gateway pods, which are found through the
//! headless Service of the gateway (`gateway.headlessService`), like the egress log relay.

use std::sync::Arc;

use async_trait::async_trait;
use df_core::InstanceConfig;
use df_core::config::AgentTlsConfig;
use df_db::PgPool;
use df_minion::{CompleteCall, CompleteReply, Minion, ModelCall, ModelCallError};

/// The minion of this replica.
pub(crate) fn service(cfg: &InstanceConfig, tls: &AgentTlsConfig, pool: &PgPool) -> Arc<Minion> {
    let call: Arc<dyn ModelCall> = match cfg.gateway.headless_service.as_deref() {
        Some(service) => {
            let connector = df_gateway::link::MtlsConnector::new(
                crate::tls_paths(tls),
                cfg.gateway.identity_name(&cfg.instance_name),
            );
            let directory = df_gateway_control::DnsDirectory::new(
                service,
                cfg.gateway.internal_grpc_port,
                Arc::new(connector),
            );
            Arc::new(df_gateway_control::GatewayModelCall::new(Arc::new(
                directory,
            )))
        }
        None => Arc::new(NoGatewayService),
    };
    Arc::new(Minion::new(
        call,
        pool.clone(),
        df_minion::Metrics::default(),
    ))
}

/// The model call of a control plane that cannot find the gateway pods.
pub(crate) struct NoGatewayService;

#[async_trait]
impl ModelCall for NoGatewayService {
    async fn complete(&self, _call: CompleteCall) -> Result<CompleteReply, ModelCallError> {
        Err(ModelCallError::Permanent(
            "the control plane does not know the gateway pods (gateway.headlessService is not set)"
                .into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_control_plane_without_a_gateway_service_fails_every_call_for_good() {
        let call = CompleteCall {
            instructions: String::new(),
            input: String::new(),
            max_output_tokens: 1,
            deadline: std::time::Duration::from_secs(1),
            caller: df_minion::Caller {
                job: df_minion::JobKind::TaskTitle,
                about: df_minion::About::default(),
            },
        };

        let error = NoGatewayService.complete(call).await.unwrap_err();

        assert!(matches!(error, ModelCallError::Permanent(_)));
        assert!(error.to_string().contains("gateway.headlessService"));
    }
}
