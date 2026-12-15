//! What the state of a build pod and the events about it say about the build (design D2, D3).

use df_core::{BuildContainer, BuildPodOutcome, ImageBuildId};
use k8s_openapi::api::core::v1::{ContainerStatus, Event, Pod};

use crate::build_pod::build_id_of;

/// The builds of the build pods in `pods` that are not being deleted: a pod that is going away
/// serves no log any more, a follower started for it would replace the stored log with nothing.
pub fn live_build_ids(pods: &[Pod]) -> Vec<ImageBuildId> {
    pods.iter()
        .filter(|pod| pod.metadata.deletion_timestamp.is_none())
        .filter_map(|pod| build_id_of(&pod.metadata))
        .collect()
}

/// Waiting reasons that do not end by themselves.
const STUCK_WAITING: [&str; 3] = [
    "ErrImagePull",
    "ImagePullBackOff",
    "CreateContainerConfigError",
];

fn status_of(pod: &Pod, container: BuildContainer) -> Option<&ContainerStatus> {
    let status = pod.status.as_ref()?;
    let (statuses, name) = match container {
        BuildContainer::Builder => (status.init_container_statuses.as_deref(), "builder"),
        BuildContainer::Pusher => (status.container_statuses.as_deref(), "pusher"),
    };
    statuses?.iter().find(|s| s.name == name)
}

/// `(exit code, termination message, reason)` of a terminated container.
fn terminated(status: Option<&ContainerStatus>) -> Option<(i32, &str, &str)> {
    let state = status?.state.as_ref()?.terminated.as_ref()?;
    Some((
        state.exit_code,
        state.message.as_deref().unwrap_or_default(),
        state.reason.as_deref().unwrap_or_default(),
    ))
}

/// The digest `sha256:<hex>` in the pusher's termination message (`<ref>@sha256:<hex>`, one
/// reference per line).
pub fn digest_of(message: &str) -> Option<String> {
    let line = message.lines().rev().find(|line| !line.trim().is_empty())?;
    let digest = line.trim().rsplit_once('@')?.1;
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| digest.to_owned())
}

fn failed_container(container: BuildContainer, code: i32, reason: &str) -> String {
    let who = container.as_str();
    if reason.is_empty() || reason == "Error" {
        format!("The {who} failed with exit code {code}.")
    } else {
        format!("The {who} failed with exit code {code} ({reason}).")
    }
}

/// How the pod ended, or `None` while it runs. Success needs the pusher's exit code 0 and a
/// digest in its termination message.
pub fn pod_outcome(pod: &Pod) -> Option<BuildPodOutcome> {
    let failed = |reason: String| Some(BuildPodOutcome::Failed { reason });
    if let Some((code, _, reason)) = terminated(status_of(pod, BuildContainer::Builder))
        && code != 0
    {
        return failed(failed_container(BuildContainer::Builder, code, reason));
    }
    if let Some((code, message, reason)) = terminated(status_of(pod, BuildContainer::Pusher)) {
        if code != 0 {
            return failed(failed_container(BuildContainer::Pusher, code, reason));
        }
        return match digest_of(message) {
            Some(digest) => Some(BuildPodOutcome::Succeeded { digest }),
            None => failed("The pusher reported no valid digest.".to_owned()),
        };
    }
    let status = pod.status.as_ref()?;
    if status.reason.as_deref() == Some("DeadlineExceeded") {
        return failed("deadline exceeded".to_owned());
    }
    if pod.metadata.deletion_timestamp.is_some() {
        return failed("The build pod was deleted.".to_owned());
    }
    // A container that cannot start, for example a missing image.
    let waiting = status
        .init_container_statuses
        .iter()
        .chain(&status.container_statuses)
        .flatten()
        .filter_map(|s| s.state.as_ref()?.waiting.as_ref())
        .find(|w| {
            w.reason
                .as_deref()
                .is_some_and(|r| STUCK_WAITING.contains(&r))
        });
    if let Some(waiting) = waiting {
        let reason = waiting.reason.as_deref().unwrap_or_default();
        return failed(match waiting.message.as_deref().filter(|m| !m.is_empty()) {
            Some(message) => format!("{reason}: {message}"),
            None => reason.to_owned(),
        });
    }
    None
}

/// The reason of a `FailedMount` event about the push Secret volume of `pod`: without the Secret
/// the kubelet starts no container, so the build would only fail at its deadline.
pub fn failed_mount_reason(event: &Event, push_secret: &str) -> Option<String> {
    if event.reason.as_deref() != Some("FailedMount") {
        return None;
    }
    let message = event.message.as_deref()?;
    let about_secret = message.contains(&format!("secret \"{push_secret}\""))
        || message.contains("volume \"push-secret\"");
    about_secret.then(|| format!("The push Secret {push_secret} cannot be mounted: {message}"))
}

#[cfg(test)]
mod tests;
