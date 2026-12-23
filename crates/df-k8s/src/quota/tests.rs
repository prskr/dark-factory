//! The check of a run's pod against the sandbox namespace's quotas, one test per spec scenario.

use serde_json::{Value, json};

use super::*;

fn container(name: &str, requests: &Value, limits: &Value) -> Value {
    json!({"name": name, "resources": {"requests": requests, "limits": limits}})
}

fn pod(agent: Value, sidecars: Vec<Value>) -> PodSpec {
    serde_json::from_value(json!({"containers": [agent], "initContainers": sidecars})).unwrap()
}

fn agent(memory: &str) -> Value {
    container(
        "agent",
        &json!({"memory": memory}),
        &json!({"memory": memory}),
    )
}

fn quota(spec: &Value) -> ResourceQuota {
    serde_json::from_value(json!({"metadata": {"name": "sandboxes"}, "spec": spec})).unwrap()
}

fn hard(hard: &Value) -> ResourceQuota {
    quota(&json!({"hard": hard}))
}

fn limit_range(default_request: &Value, default: &Value) -> LimitRange {
    serde_json::from_value(json!({
        "metadata": {"name": "defaults"},
        "spec": {"limits": [
            {"type": "Container", "defaultRequest": default_request, "default": default},
        ]},
    }))
    .unwrap()
}

#[test]
fn a_missing_value_under_a_quota_names_the_sidecar_the_resource_and_the_quota() {
    let postgres = container("postgres", &json!({"memory": "1Gi"}), &json!({}));
    let error = check_quota(
        &pod(agent("4Gi"), vec![postgres]),
        &[hard(&json!({"limits.memory": "64Gi"}))],
        &[],
    )
    .unwrap_err();
    assert_eq!(
        error,
        "sidecar `postgres` sets no limits.memory, which ResourceQuota `sandboxes` requires"
    );
}

#[test]
fn a_limit_without_a_request_counts_as_the_request() {
    let agent = container("agent", &json!({"cpu": "1"}), &json!({}));
    let postgres = container("postgres", &json!({}), &json!({"cpu": "1"}));
    let spec = pod(agent, vec![postgres]);
    let fits = [hard(&json!({"requests.cpu": "2"}))];
    assert_eq!(check_quota(&spec, &fits, &[]), Ok(()));
    let short = [hard(&json!({"requests.cpu": "1500m"}))];
    assert_eq!(
        check_quota(&spec, &short, &[]).unwrap_err(),
        "the pod needs requests.cpu 2, ResourceQuota `sandboxes` allows 1500m"
    );
}

#[test]
fn the_limit_range_of_the_operator_fills_the_values_the_quota_requires() {
    let quotas = [hard(&json!({"limits.memory": "8Gi"}))];
    let ranges = [limit_range(
        &json!({"cpu": "1", "memory": "1Gi"}),
        &json!({"cpu": "2", "memory": "4Gi"}),
    )];
    let bare = || container("agent", &json!({}), &json!({}));
    assert_eq!(check_quota(&pod(bare(), vec![]), &quotas, &ranges), Ok(()));
    let two = vec![container("postgres", &json!({}), &json!({}))];
    assert_eq!(check_quota(&pod(bare(), two), &quotas, &ranges), Ok(()));
    assert!(check_quota(&pod(bare(), vec![]), &quotas, &[]).is_err());
}

#[test]
fn a_limit_without_a_request_does_not_take_the_default_request() {
    // Kubernetes copies the limit into the request before any LimitRange applies.
    let agent = container("agent", &json!({}), &json!({"memory": "4Gi"}));
    let quotas = [hard(&json!({"requests.memory": "2Gi"}))];
    let ranges = [limit_range(&json!({"memory": "1Gi"}), &json!({}))];
    assert!(check_quota(&pod(agent, vec![]), &quotas, &ranges).is_err());
}

#[test]
fn a_quota_for_a_priority_class_the_pod_does_not_use_is_ignored() {
    let quotas = [quota(&json!({
        "hard": {"limits.memory": "1Gi"},
        "scopeSelector": {"matchExpressions": [
            {"scopeName": "PriorityClass", "operator": "In", "values": ["high"]},
        ]},
    }))];
    assert_eq!(
        check_quota(&pod(agent("4Gi"), vec![]), &quotas, &[]),
        Ok(())
    );
}

#[test]
fn scopes_decide_whether_a_quota_applies() {
    let scoped = |scopes: Value, expressions: Value| {
        let quota = quota(&json!({
            "hard": {"limits.memory": "1Gi"},
            "scopes": scopes,
            "scopeSelector": {"matchExpressions": expressions},
        }));
        check_quota(&pod(agent("4Gi"), vec![]), &[quota], &[]).is_err()
    };
    let class = |operator: &str| json!([{"scopeName": "PriorityClass", "operator": operator, "values": ["high"]}]);
    assert!(scoped(json!(["NotTerminating"]), json!([])));
    assert!(scoped(json!(["NotBestEffort"]), json!([])));
    assert!(!scoped(json!(["Terminating"]), json!([])));
    assert!(!scoped(json!(["BestEffort"]), json!([])));
    assert!(!scoped(json!(["CrossNamespacePodAffinity"]), json!([])));
    assert!(scoped(json!([]), class("NotIn")));
    assert!(scoped(json!([]), class("DoesNotExist")));
    assert!(!scoped(json!([]), class("Exists")));
    assert!(!scoped(json!(["NotTerminating"]), class("In")));
}

#[test]
fn a_scoped_quota_that_applies_refuses_a_pod_above_it() {
    let quotas = [quota(&json!({
        "hard": {"limits.memory": "4Gi"},
        "scopes": ["NotTerminating"],
    }))];
    let sidecar = container("postgres", &json!({}), &json!({"memory": "2Gi"}));
    assert_eq!(
        check_quota(&pod(agent("4Gi"), vec![sidecar]), &quotas, &[]).unwrap_err(),
        "the pod needs limits.memory 6Gi, ResourceQuota `sandboxes` allows 4Gi"
    );
}

#[test]
fn sidecars_too_large_for_the_quota_name_the_sum_and_the_quota_value() {
    let sidecar = |name: &str| container(name, &json!({}), &json!({"memory": "32Gi"}));
    assert_eq!(
        check_quota(
            &pod(agent("4Gi"), vec![sidecar("a"), sidecar("b")]),
            &[hard(&json!({"limits.memory": "64Gi", "pods": "20"}))],
            &[],
        )
        .unwrap_err(),
        "the pod needs limits.memory 68Gi, ResourceQuota `sandboxes` allows 64Gi"
    );
}

#[test]
fn without_a_quota_a_pod_without_resources_passes() {
    let bare = container("postgres", &json!({}), &json!({}));
    assert_eq!(
        check_quota(&pod(agent("4Gi"), vec![bare]), &[], &[]),
        Ok(())
    );
}

#[test]
fn cpu_and_memory_are_quota_names_for_the_requests() {
    let bare = container("agent", &json!({}), &json!({}));
    let error = check_quota(&pod(bare, vec![]), &[hard(&json!({"memory": "1Gi"}))], &[]);
    assert_eq!(
        error.unwrap_err(),
        "container `agent` sets no requests.memory, which ResourceQuota `sandboxes` requires"
    );
}
