//! Sidecars that fail before the agent container started (design D4). All init containers of a
//! run's pod are its sidecars. After the agent started the kubelet restarts them and the run
//! goes on.

use df_core::seams::SandboxEvent;
use k8s_openapi::api::core::v1::{ContainerStateTerminated, ContainerStatus, Event, Pod};

use super::run_id_from_metadata;

/// What the kubelet writes into the message of its `Killing` event for a failed startup probe.
const PROBE_KILL: &str = "failed startup probe";

/// The first sidecar of a pod that did not start.
pub(super) enum SidecarFailure {
    Now(String),
    /// Killed by a signal, which the startup probe does too: the kubelet's event that says so
    /// may still arrive. The reason holds if none does.
    AwaitProbeEvent(String),
}

/// The waiting reasons of a container whose image can't be pulled.
fn is_pull_failure(reason: &str) -> bool {
    matches!(
        reason,
        "ErrImagePull" | "ImagePullBackOff" | "InvalidImageName"
    )
}

fn agent_started(pod: &Pod) -> bool {
    pod.status
        .iter()
        .flat_map(|status| status.container_statuses.iter().flatten())
        .filter(|status| status.name == "agent")
        .any(|status| {
            let states = [&status.state, &status.last_state];
            states
                .into_iter()
                .flatten()
                .any(|state| state.running.is_some() || state.terminated.is_some())
        })
}

/// The name and image of the sidecar a kubelet event is about, from its
/// `involvedObject.fieldPath` `spec.initContainers{<name>}`.
pub(super) fn sidecar_of_event<'a>(event: &Event, pod: &'a Pod) -> Option<(&'a str, &'a str)> {
    let path = event.involved_object.field_path.as_deref()?;
    let name = path
        .strip_prefix("spec.initContainers{")?
        .strip_suffix('}')?;
    let sidecar = pod
        .spec
        .as_ref()?
        .init_containers
        .iter()
        .flatten()
        .find(|container| container.name == name)?;
    Some((&sidecar.name, sidecar.image.as_deref().unwrap_or_default()))
}

pub(super) fn pull_failed_reason(name: &str, image: &str) -> String {
    format!("sidecar {name}: image pull failed: {image}")
}

/// The failure of the first sidecar that did not start, while the agent container has not
/// started.
pub(super) fn sidecar_failure(pod: &Pod) -> Option<SidecarFailure> {
    if agent_started(pod) {
        return None;
    }
    let statuses = pod.status.as_ref()?.init_container_statuses.as_ref()?;
    statuses.iter().find_map(|status| failure_of(pod, status))
}

fn failure_of(pod: &Pod, status: &ContainerStatus) -> Option<SidecarFailure> {
    let name = &status.name;
    let waiting = status.state.as_ref().and_then(|s| s.waiting.as_ref());
    if let Some(waiting) = waiting {
        let reason = waiting.reason.as_deref().unwrap_or_default();
        if is_pull_failure(reason) {
            // The image as configured: the status may name it in its normalized form.
            let containers = pod
                .spec
                .iter()
                .flat_map(|s| s.init_containers.iter().flatten());
            let image = containers
                .filter(|container| container.name == *name)
                .find_map(|container| container.image.as_deref())
                .unwrap_or(&status.image);
            return Some(SidecarFailure::Now(pull_failed_reason(name, image)));
        }
        if matches!(
            reason,
            "CreateContainerConfigError" | "CreateContainerError"
        ) {
            let message = waiting.message.as_deref().filter(|m| !m.is_empty());
            let detail = message.map_or_default(|m| format!(": {m}"));
            return Some(SidecarFailure::Now(format!(
                "sidecar {name} failed to start: {reason}{detail}"
            )));
        }
    }
    if status.restart_count == 0 {
        return None;
    }
    let ContainerStateTerminated {
        reason, exit_code, ..
    } = [&status.last_state, &status.state]
        .into_iter()
        .flatten()
        .find_map(|state| state.terminated.as_ref())?;
    let reason = format!(
        "sidecar {name} failed to start: {} (exit code {exit_code})",
        reason.as_deref().unwrap_or("Terminated")
    );
    Some(if matches!(exit_code, 137 | 143) {
        SidecarFailure::AwaitProbeEvent(reason)
    } else {
        SidecarFailure::Now(reason)
    })
}

/// Maps the kubelet's `Killing` event for a failed startup probe of a sidecar to
/// [`SandboxEvent::Gone`], while the agent container of `pod` has not started. The kubelet sends
/// it before the termination grace period, so it is not waited for.
pub(super) fn map_probe_event(event: &Event, pod: Option<&Pod>) -> Option<SandboxEvent> {
    if event.reason.as_deref() != Some("Killing") || !event.message.as_deref()?.contains(PROBE_KILL)
    {
        return None;
    }
    let pod = pod?;
    if event.involved_object.uid != pod.metadata.uid || agent_started(pod) {
        return None;
    }
    let (name, _) = sidecar_of_event(event, pod)?;
    Some(SandboxEvent::Gone {
        run_id: run_id_from_metadata(&pod.metadata)?,
        reason: format!("sidecar {name} failed to start: start probe failed"),
    })
}
