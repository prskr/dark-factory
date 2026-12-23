//! Whether the sandbox namespace's quotas can ever admit a run's pod (design D8).
//!
//! A quota rejection counts as `capacity` and is retried without limit, so a pod no quota can
//! admit has to be refused before it is created. What other pods use of a quota is not checked.

use std::collections::BTreeMap;

use df_core::config::quantity_nanos;
use k8s_openapi::api::core::v1::{
    Container, LimitRange, LimitRangeItem, PodSpec, ResourceQuota,
    ScopedResourceSelectorRequirement,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;

type Resources = BTreeMap<String, Quantity>;

/// A container of the pod with the resources admission would give it.
struct Admitted {
    /// As it is named in an error: "sidecar `postgres`".
    label: String,
    requests: Resources,
    limits: Resources,
}

/// The `hard` names that are checked, the list they total and the resource. `cpu` and `memory`
/// are Kubernetes' short names for the requests.
const CHECKED: [(&str, bool, &str); 6] = [
    ("requests.cpu", false, "cpu"),
    ("requests.memory", false, "memory"),
    ("cpu", false, "cpu"),
    ("memory", false, "memory"),
    ("limits.cpu", true, "cpu"),
    ("limits.memory", true, "memory"),
];

/// The reason the pod can never be admitted, if there is one.
///
/// shortcut: the `overhead` of a `RuntimeClass` is not counted; add it if a pod that only just
/// fits is ever retried as `capacity`.
pub(crate) fn check_quota(
    pod: &PodSpec,
    quotas: &[ResourceQuota],
    limit_ranges: &[LimitRange],
) -> Result<(), String> {
    let containers = admitted(pod, limit_ranges);
    for quota in quotas {
        let Some(spec) = &quota.spec else { continue };
        if !applies(quota, pod, &containers) {
            continue;
        }
        let name = quota.metadata.name.as_deref().unwrap_or_default();
        for (hard_name, of_limits, resource) in CHECKED {
            if let Some(hard) = spec.hard.as_ref().and_then(|hard| hard.get(hard_name)) {
                check_value(&containers, name, hard_name, of_limits, resource, &hard.0)?;
            }
        }
    }
    Ok(())
}

fn check_value(
    containers: &[Admitted],
    quota: &str,
    hard_name: &str,
    of_limits: bool,
    resource: &str,
    hard: &str,
) -> Result<(), String> {
    let shown = match hard_name {
        "cpu" => "requests.cpu",
        "memory" => "requests.memory",
        other => other,
    };
    let mut total = 0_i128;
    for container in containers {
        let values = if of_limits {
            &container.limits
        } else {
            &container.requests
        };
        let Some(value) = values.get(resource).and_then(|v| quantity_nanos(&v.0)) else {
            return Err(format!(
                "{} sets no {shown}, which ResourceQuota `{quota}` requires",
                container.label
            ));
        };
        total = total.saturating_add(value);
    }
    match quantity_nanos(hard) {
        Some(allowed) if total > allowed => Err(format!(
            "the pod needs {shown} {}, ResourceQuota `{quota}` allows {hard}",
            format_quantity(total, resource)
        )),
        _ => Ok(()),
    }
}

/// `nanos` (billionths of a core or a byte) as a short Kubernetes quantity.
fn format_quantity(nanos: i128, resource: &str) -> String {
    const ONE: i128 = 1_000_000_000;
    if resource == "cpu" {
        return if nanos % ONE == 0 {
            (nanos / ONE).to_string()
        } else {
            format!("{}m", nanos / (ONE / 1000))
        };
    }
    let bytes = nanos / ONE;
    for (suffix, factor) in [("Gi", 1 << 30), ("Mi", 1 << 20), ("Ki", 1 << 10)] {
        if bytes % factor == 0 {
            return format!("{}{suffix}", bytes / factor);
        }
    }
    bytes.to_string()
}

/// The containers of the pod after the defaults of the API server (a missing request is the
/// limit) and then of the namespace's `LimitRange`s. All init containers of a run are sidecars,
/// so all containers run at once and their values add up.
fn admitted(pod: &PodSpec, limit_ranges: &[LimitRange]) -> Vec<Admitted> {
    let defaults: Vec<&LimitRangeItem> = limit_ranges
        .iter()
        .filter_map(|range| range.spec.as_ref())
        .flat_map(|spec| &spec.limits)
        .filter(|item| item.type_ == "Container")
        .collect();
    let admit = |kind: &str, container: &Container| {
        let resources = container.resources.clone().unwrap_or_default();
        let limits = resources.limits.unwrap_or_default();
        let mut requests = resources.requests.unwrap_or_default();
        fill(&mut requests, Some(&limits));
        let mut limits = limits;
        for item in &defaults {
            fill(&mut limits, item.default.as_ref());
            fill(&mut requests, item.default_request.as_ref());
        }
        // A `LimitRange` without `defaultRequest` defaults the request to its `default`.
        fill(&mut requests, Some(&limits));
        Admitted {
            label: format!("{kind} `{}`", container.name),
            requests,
            limits,
        }
    };
    let sidecars = pod.init_containers.iter().flatten();
    pod.containers
        .iter()
        .map(|container| admit("container", container))
        .chain(sidecars.map(|container| admit("sidecar", container)))
        .collect()
}

/// Adds the entries of `from` that `into` lacks.
fn fill(into: &mut Resources, from: Option<&Resources>) {
    for (name, value) in from.into_iter().flatten() {
        into.entry(name.clone()).or_insert_with(|| value.clone());
    }
}

/// Whether the quota's scopes select the pod. A quota with a scope that can't be decided from
/// the pod spec is left to admission.
fn applies(quota: &ResourceQuota, pod: &PodSpec, containers: &[Admitted]) -> bool {
    let Some(spec) = &quota.spec else {
        return false;
    };
    let exists = |scope: &String| ScopedResourceSelectorRequirement {
        scope_name: scope.clone(),
        operator: "Exists".to_string(),
        values: None,
    };
    let selected = spec
        .scope_selector
        .iter()
        .flat_map(|selector| selector.match_expressions.iter().flatten());
    spec.scopes
        .iter()
        .flatten()
        .map(exists)
        .chain(selected.cloned())
        .all(|requirement| matches_scope(&requirement, pod, containers))
}

fn matches_scope(
    requirement: &ScopedResourceSelectorRequirement,
    pod: &PodSpec,
    containers: &[Admitted],
) -> bool {
    let terminating = pod.active_deadline_seconds.is_some();
    let best_effort = containers.iter().all(|container| {
        ["cpu", "memory"].iter().all(|resource| {
            !container.requests.contains_key(*resource) && !container.limits.contains_key(*resource)
        })
    });
    match requirement.scope_name.as_str() {
        "Terminating" => terminating,
        "NotTerminating" => !terminating,
        "BestEffort" => best_effort,
        "NotBestEffort" => !best_effort,
        "PriorityClass" => {
            let class = pod.priority_class_name.as_ref();
            let listed = class.is_some_and(|class| {
                requirement
                    .values
                    .iter()
                    .flatten()
                    .any(|value| value == class)
            });
            match requirement.operator.as_str() {
                "In" => listed,
                "NotIn" => !listed,
                "Exists" => class.is_some(),
                "DoesNotExist" => class.is_none(),
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
