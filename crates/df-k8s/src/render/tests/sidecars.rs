//! The sidecars of a run in its pod, one test per spec scenario.

use df_core::config::SandboxResources;
use df_core::sidecar::{SidecarEnvVar, SidecarMcpEndpoint, SidecarSpec, StartProbe};
use serde_json::{Value, json};

use super::*;

fn sidecar(name: &str) -> SidecarSpec {
    SidecarSpec::new(name, format!("registry.example.org/{name}:1"))
}

fn resources(requests: &[(&str, &str)], limits: &[(&str, &str)]) -> SandboxResources {
    let map = |entries: &[(&str, &str)]| {
        entries
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect()
    };
    SandboxResources {
        requests: map(requests),
        limits: map(limits),
    }
}

fn config_with_defaults() -> ProvisioningConfig {
    let mut config = test_config();
    config.sandbox.shared_dir_size_limit = "1Gi".to_string();
    config.sandbox.sidecar_default_resources = Some(resources(
        &[("cpu", "100m"), ("memory", "128Mi")],
        &[("cpu", "1"), ("memory", "1Gi")],
    ));
    config
}

/// The pod spec as JSON, for run `DF-7` with the given sidecars.
fn pod_with(sidecars: Vec<SidecarSpec>, config: &ProvisioningConfig) -> Value {
    let mut spec = test_spec();
    spec.task_key = "DF-7".parse().unwrap();
    spec.sidecars = sidecars;
    let pod = render_pod(&spec, &[], config).unwrap();
    assert_eq!(pod.metadata.name.as_deref(), Some("run-df-7-1"));
    serde_json::to_value(pod.spec.unwrap()).unwrap()
}

fn container<'a>(pod: &'a Value, list: &str, name: &str) -> &'a Value {
    pod[list]
        .as_array()
        .into_iter()
        .flatten()
        .find(|container| container["name"] == name)
        .unwrap_or_else(|| panic!("no container {name}"))
}

fn init<'a>(pod: &'a Value, name: &str) -> &'a Value {
    container(pod, "initContainers", name)
}

fn agent(pod: &Value) -> &Value {
    container(pod, "containers", "agent")
}

fn env<'a>(container: &'a Value, name: &str) -> Option<&'a str> {
    container["env"]
        .as_array()?
        .iter()
        .find(|var| var["name"] == name)?["value"]
        .as_str()
}

/// The volume mounted at `path`, if the container has one there.
fn volume_at<'a>(pod: &'a Value, container: &Value, path: &str) -> Option<&'a Value> {
    let mount = container["volumeMounts"]
        .as_array()?
        .iter()
        .find(|mount| mount["mountPath"] == path)?;
    pod["volumes"]
        .as_array()?
        .iter()
        .find(|volume| volume["name"] == mount["name"])
}

#[test]
fn a_sidecar_is_a_restartable_init_container_with_a_start_probe() {
    let playwright = SidecarSpec {
        ports: vec![8931],
        start_timeout_seconds: 60,
        ..sidecar("playwright")
    };
    let pod = pod_with(vec![playwright], &test_config());
    let container = init(&pod, "playwright");
    assert_eq!(container["restartPolicy"], "Always");
    assert_eq!(
        container["startupProbe"],
        json!({"tcpSocket": {"port": 8931}, "periodSeconds": 2, "failureThreshold": 30})
    );
    assert_eq!(container["readinessProbe"], Value::Null);
    assert_eq!(container["livenessProbe"], Value::Null);
    assert_eq!(pod["shareProcessNamespace"], Value::Null);
    assert_eq!(pod["restartPolicy"], "Never");
}

#[test]
fn the_start_probe_is_the_chosen_one_or_tcp_on_the_mcp_port() {
    let mcp = SidecarSpec {
        ports: vec![1, 2],
        mcp: Some(SidecarMcpEndpoint {
            port: 2,
            path: "/mcp".to_string(),
        }),
        ..sidecar("mcp")
    };
    let http = SidecarSpec {
        start_probe: Some(StartProbe::Http {
            port: 80,
            path: "/ready".to_string(),
        }),
        start_timeout_seconds: 5,
        ..sidecar("http")
    };
    let off = SidecarSpec {
        ports: vec![5],
        start_probe: Some(StartProbe::None),
        ..sidecar("off")
    };
    let pod = pod_with(vec![mcp, http, off, sidecar("bare")], &test_config());
    assert_eq!(init(&pod, "mcp")["startupProbe"]["tcpSocket"]["port"], 2);
    assert_eq!(
        init(&pod, "http")["startupProbe"],
        json!({"httpGet": {"port": 80, "path": "/ready"}, "periodSeconds": 2, "failureThreshold": 3})
    );
    assert_eq!(init(&pod, "off")["startupProbe"], Value::Null);
    assert_eq!(init(&pod, "bare")["startupProbe"], Value::Null);
}

#[test]
fn a_pod_without_sidecars_has_no_init_containers() {
    let pod = pod_with(Vec::new(), &config_with_defaults());
    assert_eq!(pod["initContainers"], Value::Null);
}

#[test]
fn sidecar_resources_reach_the_pod() {
    let playwright = SidecarSpec {
        resources: resources(
            &[("cpu", "500m"), ("memory", "1Gi")],
            &[("cpu", "2"), ("memory", "2Gi")],
        ),
        ..sidecar("playwright")
    };
    let mut config = config_with_defaults();
    config.sandbox.resources = resources(&[("cpu", "3")], &[("memory", "4Gi")]);
    let pod = pod_with(vec![playwright], &config);
    assert_eq!(
        init(&pod, "playwright")["resources"],
        json!({"requests": {"cpu": "500m", "memory": "1Gi"}, "limits": {"cpu": "2", "memory": "2Gi"}})
    );
    assert_eq!(
        agent(&pod)["resources"],
        json!({"requests": {"cpu": "3"}, "limits": {"memory": "4Gi"}})
    );
}

#[test]
fn default_resources_fill_the_gaps() {
    let postgres = SidecarSpec {
        resources: resources(&[("memory", "512Mi")], &[]),
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![postgres], &config_with_defaults());
    assert_eq!(
        init(&pod, "postgres")["resources"],
        json!({"requests": {"cpu": "100m", "memory": "512Mi"}, "limits": {"cpu": "1", "memory": "1Gi"}})
    );
}

#[test]
fn a_sidecar_without_resources_gets_the_defaults() {
    let pod = pod_with(vec![sidecar("postgres")], &config_with_defaults());
    assert_eq!(
        init(&pod, "postgres")["resources"],
        json!({"requests": {"cpu": "100m", "memory": "128Mi"}, "limits": {"cpu": "1", "memory": "1Gi"}})
    );
    let bare = pod_with(vec![sidecar("postgres")], &test_config());
    assert_eq!(init(&bare, "postgres")["resources"], Value::Null);
}

#[test]
fn an_own_memory_limit_keeps_the_other_defaults() {
    let playwright = SidecarSpec {
        resources: resources(&[], &[("memory", "2Gi")]),
        ..sidecar("playwright")
    };
    let pod = pod_with(vec![playwright], &config_with_defaults());
    assert_eq!(
        init(&pod, "playwright")["resources"],
        json!({"requests": {"cpu": "100m", "memory": "128Mi"}, "limits": {"cpu": "1", "memory": "2Gi"}})
    );
}

#[test]
fn an_own_limit_below_the_default_request_lowers_the_request() {
    let redis = SidecarSpec {
        resources: resources(&[], &[("memory", "64Mi")]),
        ..sidecar("redis")
    };
    let pod = pod_with(vec![redis], &config_with_defaults());
    assert_eq!(
        init(&pod, "redis")["resources"],
        json!({"requests": {"cpu": "100m", "memory": "64Mi"}, "limits": {"cpu": "1", "memory": "64Mi"}})
    );
}

#[test]
fn an_own_request_above_the_default_limit_raises_the_limit() {
    let postgres = SidecarSpec {
        resources: resources(&[("memory", "4Gi")], &[]),
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![postgres], &config_with_defaults());
    assert_eq!(
        init(&pod, "postgres")["resources"],
        json!({"requests": {"cpu": "100m", "memory": "4Gi"}, "limits": {"cpu": "1", "memory": "4Gi"}})
    );
}

#[test]
fn every_sidecar_gets_the_proxy_variables_of_the_agent() {
    let postgres = SidecarSpec {
        env: vec![SidecarEnvVar {
            name: "POSTGRES_DB".to_string(),
            value: "app".to_string(),
        }],
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![sidecar("playwright"), postgres], &test_config());
    for name in ["playwright", "postgres"] {
        for var in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "no_proxy",
        ] {
            let expected = env(agent(&pod), var);
            assert!(expected.is_some(), "{var}");
            assert_eq!(env(init(&pod, name), var), expected, "{name} {var}");
        }
        assert_eq!(env(init(&pod, name), "DF_CONTROL_PLANE_ADDR"), None);
    }
    assert_eq!(env(init(&pod, "postgres"), "POSTGRES_DB"), Some("app"));
}

#[test]
fn no_proxy_contains_loopback() {
    let pod = pod_with(Vec::new(), &test_config());
    for var in ["NO_PROXY", "no_proxy"] {
        let entries: Vec<&str> = env(agent(&pod), var).unwrap().split(',').collect();
        for host in ["localhost", "127.0.0.1", "::1"] {
            assert!(entries.contains(&host), "{var}: {entries:?}");
        }
    }
}

#[test]
fn the_command_args_and_ports_are_passed_on_in_snapshot_order() {
    let tool = SidecarSpec {
        command: vec!["serve".to_string()],
        args: vec!["--all".to_string()],
        ports: vec![8931, 9000],
        ..sidecar("tool")
    };
    let pod = pod_with(vec![tool, sidecar("b")], &test_config());
    assert_eq!(pod["initContainers"][0]["name"], "tool");
    assert_eq!(pod["initContainers"][1]["name"], "b");
    let container = init(&pod, "tool");
    assert_eq!(container["image"], "registry.example.org/tool:1");
    assert_eq!(container["command"], json!(["serve"]));
    assert_eq!(container["args"], json!(["--all"]));
    assert_eq!(
        container["ports"],
        json!([{"containerPort": 8931, "protocol": "TCP"}, {"containerPort": 9000, "protocol": "TCP"}])
    );
    assert_eq!(init(&pod, "b")["command"], Value::Null);
}

#[test]
fn data_directory_with_a_size_limit() {
    let postgres = SidecarSpec {
        scratch_path: Some("/var/lib/postgresql/data".to_string()),
        scratch_size_limit: Some("2Gi".to_string()),
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![postgres], &test_config());
    let volume = volume_at(&pod, init(&pod, "postgres"), "/var/lib/postgresql/data").unwrap();
    assert_eq!(volume["emptyDir"], json!({"sizeLimit": "2Gi"}));
}

#[test]
fn data_directory_without_a_size_limit() {
    let postgres = SidecarSpec {
        scratch_path: Some("/var/lib/postgresql/data".to_string()),
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![postgres], &test_config());
    let volume = volume_at(&pod, init(&pod, "postgres"), "/var/lib/postgresql/data").unwrap();
    assert_eq!(volume["emptyDir"], json!({}));
}

#[test]
fn scratch_size_limit_stays_off_the_container() {
    let postgres = SidecarSpec {
        scratch_path: Some("/var/lib/postgresql/data".to_string()),
        scratch_size_limit: Some("2Gi".to_string()),
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![postgres], &test_config());
    for container in [agent(&pod), init(&pod, "postgres")] {
        assert_eq!(
            container["resources"]["limits"]["ephemeral-storage"],
            Value::Null
        );
    }
}

#[test]
fn request_without_a_limit() {
    let mut config = test_config();
    config.sandbox.sidecar_default_resources =
        Some(resources(&[("ephemeral-storage", "256Mi")], &[]));
    let postgres = SidecarSpec {
        resources: resources(&[("ephemeral-storage", "1Gi")], &[]),
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![postgres, sidecar("redis")], &config);
    for (name, request) in [("postgres", "1Gi"), ("redis", "256Mi")] {
        let container = init(&pod, name);
        assert_eq!(
            container["resources"]["requests"]["ephemeral-storage"], request,
            "{name}"
        );
        assert_eq!(
            container["resources"]["limits"]["ephemeral-storage"],
            Value::Null,
            "{name}"
        );
    }
}

#[test]
fn limit_of_the_operator_on_the_agent_container() {
    let mut config = test_config();
    config.sandbox.resources = resources(&[], &[("ephemeral-storage", "20Gi")]);
    let pod = pod_with(vec![sidecar("postgres")], &config);
    assert_eq!(
        agent(&pod)["resources"]["limits"]["ephemeral-storage"],
        "20Gi"
    );
    assert_eq!(
        init(&pod, "postgres")["resources"]["limits"]["ephemeral-storage"],
        Value::Null
    );
}

#[test]
fn the_shared_directory_is_mounted_in_the_agent_and_the_sidecar() {
    let playwright = SidecarSpec {
        shared_dir: true,
        ..sidecar("playwright")
    };
    let pod = pod_with(
        vec![playwright, sidecar("postgres")],
        &config_with_defaults(),
    );
    for container in [agent(&pod), init(&pod, "playwright")] {
        let volume = volume_at(&pod, container, "/var/factory/shared").unwrap();
        assert_eq!(volume["emptyDir"], json!({"sizeLimit": "1Gi"}));
    }
    assert!(volume_at(&pod, init(&pod, "postgres"), "/var/factory/shared").is_none());
}

#[test]
fn without_a_sidecar_that_shares_nothing_mounts_the_shared_directory() {
    let pod = pod_with(vec![sidecar("postgres")], &config_with_defaults());
    for container in [agent(&pod), init(&pod, "postgres")] {
        assert!(volume_at(&pod, container, "/var/factory/shared").is_none());
    }
}

#[test]
fn sidecars_are_restricted_and_mount_no_factory_volume() {
    let postgres = SidecarSpec {
        scratch_path: Some("/data/db".to_string()),
        shared_dir: true,
        ..sidecar("postgres")
    };
    let pod = pod_with(vec![postgres], &config_with_defaults());
    let container = init(&pod, "postgres");
    assert_eq!(
        container["securityContext"],
        json!({"allowPrivilegeEscalation": false, "capabilities": {"drop": ["ALL"]}})
    );
    for mount in container["volumeMounts"].as_array().unwrap() {
        let name = mount["name"].as_str().unwrap();
        assert!(
            !["factory-runtime", "tls", "tmpfs", "task-data"].contains(&name),
            "{name}"
        );
    }
    assert_eq!(pod["securityContext"]["runAsUser"], 1000);
    assert_eq!(pod["securityContext"]["runAsNonRoot"], true);
}
