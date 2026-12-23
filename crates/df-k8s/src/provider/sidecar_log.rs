//! The log of a sidecar of a run's pod (design D13).

use df_core::seams::{ProviderError, SidecarLog, SidecarState};
use futures::StreamExt as _;
use k8s_openapi::api::core::v1::{ContainerState, Pod};
use kube::api::{Api, LogParams};

use super::api_call;

const TAIL_LINES: i64 = 500;
const LIMIT_BYTES: i64 = 256 * 1024;

/// The last lines of sidecar `name` of `pod`, not followed, with its state and restart count.
pub(super) async fn read(
    pods: &Api<Pod>,
    pod: &Pod,
    name: &str,
) -> Result<SidecarLog, ProviderError> {
    let pod_name = pod.metadata.name.as_deref().unwrap_or_default();
    let not_found = || ProviderError::NotFound(format!("sidecar {name} of pod `{pod_name}`"));
    // All init containers of a run's pod are its sidecars.
    let is_sidecar = pod
        .spec
        .iter()
        .flat_map(|spec| spec.init_containers.iter().flatten())
        .any(|container| container.name == name);
    if !is_sidecar {
        return Err(not_found());
    }
    let status = pod
        .status
        .iter()
        .flat_map(|status| status.init_container_statuses.iter().flatten())
        .find(|status| status.name == name);
    let params = LogParams {
        container: Some(name.to_string()),
        tail_lines: Some(TAIL_LINES),
        limit_bytes: Some(LIMIT_BYTES),
        ..LogParams::default()
    };
    let text = api_call("read the sidecar log", async {
        match pods.logs(pod_name, &params).await {
            // A container that has not run yet has no log to read.
            Err(kube::Error::Api(status)) if status.code == 400 => Ok(String::new()),
            other => other,
        }
    })
    .await?;
    let lines: Vec<_> = text
        .split_inclusive('\n')
        .map(|line| Ok(line.to_string()))
        .collect();
    Ok(SidecarLog {
        state: state_of(status.and_then(|status| status.state.as_ref())),
        restart_count: status.map_or(0, |status| status.restart_count.cast_unsigned()),
        lines: futures::stream::iter(lines).boxed(),
    })
}

fn state_of(state: Option<&ContainerState>) -> SidecarState {
    let reason = |reason: &Option<String>| reason.clone().unwrap_or_default();
    match state {
        Some(ContainerState {
            running: Some(_), ..
        }) => SidecarState::Running,
        Some(ContainerState {
            terminated: Some(terminated),
            ..
        }) => SidecarState::Terminated(reason(&terminated.reason)),
        Some(ContainerState {
            waiting: Some(waiting),
            ..
        }) => SidecarState::Waiting(reason(&waiting.reason)),
        _ => SidecarState::Waiting(String::new()),
    }
}
