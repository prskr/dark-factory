//! The repository files of a run's sidecars: their `ConfigMap` and mounts (design D17).

use df_core::sidecar::{SidecarFile, SidecarFileEntry, SidecarSpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference;
use serde_json::{Value, json};

use super::*;

fn entry(path: &str, mount: &str, executable: bool) -> SidecarFileEntry {
    SidecarFileEntry {
        path: path.to_string(),
        mount: mount.to_string(),
        executable,
    }
}

fn file(sidecar: &str, entry: usize, path: &str, bytes: &str) -> SidecarFile {
    SidecarFile {
        sidecar: sidecar.to_string(),
        entry,
        path: path.to_string(),
        bytes: bytes.as_bytes().to_vec(),
    }
}

/// Run `DF-7` with `dex` (one file) and `postgres` (an executable directory).
fn spec_with_files() -> RunSandboxSpec {
    let mut spec = test_spec();
    spec.task_key = "DF-7".parse().unwrap();
    spec.sidecars = vec![
        SidecarSpec {
            files: vec![entry("dev/dex.yaml", "/etc/dex/config.yaml", false)],
            ..SidecarSpec::new("dex", "img/dex")
        },
        SidecarSpec {
            files: vec![entry("dev/init", "/docker-entrypoint-initdb.d", true)],
            ..SidecarSpec::new("postgres", "img/postgres")
        },
    ];
    spec.sidecar_files = vec![
        file("dex", 0, "", "issuer: x"),
        file("postgres", 0, "01.sql", "one"),
        file("postgres", 0, "more/02.sh", "two"),
    ];
    spec
}

/// The init container `name`, its only mount and the volume of the mount.
fn mounted(spec: &RunSandboxSpec, name: &str) -> (Value, Value) {
    let pod = render_pod(spec, &[], &test_config()).unwrap();
    let pod = serde_json::to_value(pod.spec.unwrap()).unwrap();
    let find = |list: &Value, name: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name)
            .unwrap()
            .clone()
    };
    let mount = find(&pod["initContainers"], name)["volumeMounts"][0].clone();
    let volume = find(&pod["volumes"], mount["name"].as_str().unwrap());
    (mount, volume)
}

#[test]
fn the_config_map_holds_the_files_and_is_owned_by_the_pod() {
    let owner = OwnerReference {
        name: "run-df-7-1".to_string(),
        uid: "u".to_string(),
        ..Default::default()
    };
    let map = render_files_config_map(&spec_with_files(), &test_config(), owner)
        .unwrap()
        .unwrap();

    assert_eq!(map.metadata.name.as_deref(), Some("run-df-7-1-files"));
    assert_eq!(map.metadata.owner_references.unwrap()[0].name, "run-df-7-1");
    assert!(
        map.metadata
            .labels
            .unwrap()
            .contains_key("dark-factory.io/run-id")
    );
    let data: Vec<(String, Vec<u8>)> = map
        .binary_data
        .unwrap()
        .into_iter()
        .map(|(key, bytes)| (key, bytes.0))
        .collect();
    assert_eq!(
        data,
        [
            ("f0".to_string(), b"issuer: x".to_vec()),
            ("f1".to_string(), b"one".to_vec()),
            ("f2".to_string(), b"two".to_vec()),
        ]
    );
}

#[test]
fn a_file_entry_is_mounted_read_only_at_its_mount_path() {
    let (mount, volume) = mounted(&spec_with_files(), "dex");
    assert_eq!(mount["mountPath"], "/etc/dex/config.yaml");
    assert_eq!(mount["subPath"], "file");
    assert_eq!(mount["readOnly"], true);
    assert_eq!(
        volume["configMap"],
        json!({
            "name": "run-df-7-1-files",
            "defaultMode": 0o444,
            "items": [{"key": "f0", "path": "file"}],
        })
    );
}

#[test]
fn a_directory_entry_keeps_its_layout_and_executable_files_get_the_mode() {
    let (mount, volume) = mounted(&spec_with_files(), "postgres");
    assert_eq!(mount["mountPath"], "/docker-entrypoint-initdb.d");
    assert_eq!(mount["subPath"], Value::Null);
    assert_eq!(mount["readOnly"], true);
    assert_eq!(volume["configMap"]["defaultMode"], 0o555);
    assert_eq!(
        volume["configMap"]["items"],
        json!([{"key": "f1", "path": "01.sql"}, {"key": "f2", "path": "more/02.sh"}])
    );
}

#[test]
fn a_run_without_files_has_no_config_map() {
    let map = render_files_config_map(&test_spec(), &test_config(), OwnerReference::default());
    assert_eq!(map.unwrap(), None);
}

#[test]
fn a_file_path_that_leaves_the_mount_is_refused() {
    let mut spec = spec_with_files();
    spec.sidecar_files[1].path = "../x".to_string();
    let map = render_files_config_map(&spec, &test_config(), OwnerReference::default());
    assert_eq!(map, Err(RenderError::InvalidFilePath("../x".to_string())));
}
