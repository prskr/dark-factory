use super::*;

fn spec(name: &str) -> SidecarSpec {
    SidecarSpec::new(name, "example.org/img@sha256:0")
}

fn with_ports(name: &str, ports: &[u16]) -> SidecarSpec {
    SidecarSpec {
        ports: ports.to_vec(),
        ..spec(name)
    }
}

fn file(path: &str, mount: &str) -> SidecarFileEntry {
    SidecarFileEntry {
        path: path.into(),
        mount: mount.into(),
        executable: false,
    }
}

fn resources(requests: &[(&str, &str)], limits: &[(&str, &str)]) -> SandboxResources {
    let map = |entries: &[(&str, &str)]| {
        entries
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    };
    SandboxResources {
        requests: map(requests),
        limits: map(limits),
    }
}

fn errors(spec: &SidecarSpec) -> Vec<(SidecarField, String)> {
    spec.validate()
        .into_iter()
        .map(|e| (e.field, e.message))
        .collect()
}

fn only(spec: &SidecarSpec, field: SidecarField, message: &str) {
    assert_eq!(errors(spec), [(field, message.to_string())]);
}

#[test]
fn a_full_playwright_sidecar_is_valid() {
    let playwright = SidecarSpec {
        args: vec!["--headless".into()],
        resources: resources(
            &[("cpu", "500m"), ("memory", "1Gi")],
            &[("cpu", "2"), ("memory", "2Gi")],
        ),
        mcp: Some(SidecarMcpEndpoint {
            port: 8931,
            path: "/mcp".into(),
        }),
        shared_dir: true,
        ..with_ports("playwright", &[8931])
    };
    assert_eq!(errors(&playwright), []);
    assert_eq!(validate_project(&[playwright]), []);
}

#[test]
fn a_sixth_sidecar_is_refused() {
    let six: Vec<_> = (0..6).map(|i| spec(&format!("s{i}"))).collect();
    assert_eq!(validate_project(&six[..5]), []);
    let errors = validate_project(&six);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].field, SidecarField::Sidecars);
    assert_eq!(errors[0].message, "A project can have at most 5 sidecars.");
}

#[test]
fn reserved_names_are_refused() {
    for name in ["agent", "factory", "ext"] {
        only(
            &spec(name),
            SidecarField::Name,
            &format!(
                "{name} is reserved. Choose another name; agent, factory and ext name parts of \
                 every run."
            ),
        );
    }
}

#[test]
fn the_name_of_the_new_sidecar_page_is_refused() {
    only(
        &spec("new"),
        SidecarField::Name,
        "new is the address of the page for a new sidecar. Choose another name.",
    );
}

#[test]
fn a_name_is_a_dns_label_of_at_most_40_characters() {
    assert_eq!(errors(&spec(&"a".repeat(40))), []);
    for name in ["", "Db", "-db", "db-", "d_b", "d.b", &"a".repeat(41)] {
        only(
            &spec(name),
            SidecarField::Name,
            "Use lowercase letters, digits and hyphens, up to 40 characters.",
        );
    }
}

#[test]
fn names_are_unique_in_the_project() {
    let errors = validate_project(&[spec("db"), spec("db")]);
    assert_eq!(errors[0].field, SidecarField::Name);
    assert_eq!(errors[0].message, "A sidecar named db exists already.");
}

#[test]
fn a_port_used_by_another_sidecar_is_refused() {
    let errors = validate_project(&[with_ports("postgres", &[5432]), with_ports("pg2", &[5432])]);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].field, SidecarField::Ports);
    assert_eq!(errors[0].message, "Port 5432 is used by sidecar postgres.");
}

#[test]
fn ports_are_at_most_eight_distinct_ports_above_zero() {
    only(
        &with_ports("s", &[0]),
        SidecarField::Ports,
        "Use ports from 1 to 65535.",
    );
    only(
        &with_ports("s", &[1, 1]),
        SidecarField::Ports,
        "Port 1 is listed twice.",
    );
    only(
        &with_ports("s", &[1, 2, 3, 4, 5, 6, 7, 8, 9]),
        SidecarField::Ports,
        "A sidecar has at most 8 ports.",
    );
}

#[test]
fn an_mcp_port_outside_the_ports_is_refused() {
    let mcp = |port, path: &str| SidecarSpec {
        mcp: Some(SidecarMcpEndpoint {
            port,
            path: path.into(),
        }),
        ..with_ports("s", &[8931])
    };
    only(
        &mcp(9000, "/mcp"),
        SidecarField::McpPort,
        "Use one of the sidecar's ports: 8931.",
    );
    only(
        &mcp(8931, "mcp"),
        SidecarField::McpPath,
        "Use a path that starts with /.",
    );
}

#[test]
fn a_request_above_its_limit_is_refused() {
    let sidecar = SidecarSpec {
        resources: resources(&[("memory", "4Gi")], &[("memory", "2Gi")]),
        ..spec("s")
    };
    only(
        &sidecar,
        SidecarField::Request("memory".into()),
        "The request is above the limit of 2Gi.",
    );
    // The same value in two spellings is not above the limit.
    let equal = SidecarSpec {
        resources: resources(&[("cpu", "1000m")], &[("cpu", "1")]),
        ..spec("s")
    };
    assert_eq!(errors(&equal), []);
}

#[test]
fn resources_are_cpu_memory_and_ephemeral_storage_quantities() {
    let sidecar = |requests| SidecarSpec {
        resources: resources(requests, &[]),
        ..spec("s")
    };
    assert_eq!(errors(&sidecar(&[("ephemeral-storage", "1Gi")])), []);
    only(
        &sidecar(&[("memory", "lots")]),
        SidecarField::Request("memory".into()),
        "Use a Kubernetes quantity such as 500m or 1Gi.",
    );
    only(
        &sidecar(&[("example.com/gpu", "1")]),
        SidecarField::Request("example.com/gpu".into()),
        "Only cpu, memory and ephemeral-storage can be set.",
    );
}

#[test]
fn an_ephemeral_storage_limit_is_refused() {
    let sidecar = SidecarSpec {
        resources: resources(&[], &[("ephemeral-storage", "2Gi")]),
        ..spec("s")
    };
    only(
        &sidecar,
        SidecarField::Limit("ephemeral-storage".into()),
        "Only cpu and memory can be limited.",
    );
}

#[test]
fn a_scratch_size_limit_without_a_scratch_path_is_refused() {
    let sidecar = SidecarSpec {
        scratch_size_limit: Some("512Mi".into()),
        ..spec("s")
    };
    only(
        &sidecar,
        SidecarField::ScratchSizeLimit,
        "Set a scratch path, or leave this empty.",
    );
}

#[test]
fn an_invalid_scratch_size_limit_is_refused() {
    for limit in ["0", "lots"] {
        let sidecar = SidecarSpec {
            scratch_path: Some("/data".into()),
            scratch_size_limit: Some(limit.into()),
            ..spec("s")
        };
        only(
            &sidecar,
            SidecarField::ScratchSizeLimit,
            "Use a Kubernetes quantity above zero such as 1Gi.",
        );
    }
    let valid = SidecarSpec {
        scratch_path: Some("/data".into()),
        scratch_size_limit: Some("2Gi".into()),
        ..spec("s")
    };
    assert_eq!(errors(&valid), []);
}

#[test]
fn an_ephemeral_storage_request_above_the_scratch_size_limit_is_valid() {
    // The request also covers the writable layer and the logs, so it may exceed the limit.
    let sidecar = SidecarSpec {
        resources: resources(&[("ephemeral-storage", "3Gi")], &[]),
        scratch_path: Some("/data".into()),
        scratch_size_limit: Some("2Gi".into()),
        ..spec("s")
    };
    assert_eq!(errors(&sidecar), []);
}

#[test]
fn a_proxy_variable_in_env_is_refused() {
    for name in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
    ] {
        let sidecar = SidecarSpec {
            env: vec![SidecarEnvVar {
                name: name.into(),
                value: String::new(),
            }],
            ..spec("s")
        };
        only(
            &sidecar,
            SidecarField::Env(0),
            &format!(
                "{name} is set by Dark Factory: every sidecar gets the agent's proxy settings."
            ),
        );
    }
}

#[test]
fn env_names_are_c_identifiers() {
    let sidecar = |name: &str| SidecarSpec {
        env: vec![SidecarEnvVar {
            name: name.into(),
            value: "v".into(),
        }],
        ..spec("s")
    };
    assert_eq!(errors(&sidecar("_A1")), []);
    for name in ["", "1A", "A-B", "A B"] {
        only(
            &sidecar(name),
            SidecarField::Env(0),
            "Use letters, digits and underscores; the first character is not a digit.",
        );
    }
}

#[test]
fn a_start_timeout_outside_10_to_300_seconds_is_refused() {
    let sidecar = |start_timeout_seconds| SidecarSpec {
        start_timeout_seconds,
        ..spec("s")
    };
    assert_eq!(errors(&sidecar(10)), []);
    assert_eq!(errors(&sidecar(300)), []);
    for seconds in [9, 301, 400] {
        only(
            &sidecar(seconds),
            SidecarField::StartTimeout,
            "Use 10 to 300 seconds.",
        );
    }
}

#[test]
fn the_purpose_has_at_most_500_characters() {
    let sidecar = |length| SidecarSpec {
        purpose: "ü".repeat(length),
        ..spec("s")
    };
    assert_eq!(errors(&sidecar(500)), []);
    only(
        &sidecar(501),
        SidecarField::Purpose,
        "Use at most 500 characters.",
    );
}

#[test]
fn a_dex_configuration_file_entry_is_valid() {
    let dex = SidecarSpec {
        files: vec![file("dev/dex.yaml", "/etc/dex/config.yaml")],
        ..spec("dex")
    };
    assert_eq!(errors(&dex), []);
}

#[test]
fn a_path_leaving_the_repository_is_refused() {
    for path in ["../secrets.env", "/etc/passwd", "a//b", "a/./b", "a/", ""] {
        let sidecar = SidecarSpec {
            files: vec![file(path, "/etc/a")],
            ..spec("s")
        };
        only(
            &sidecar,
            SidecarField::FilePath(0),
            "Use a path inside the repository, without ., .. or empty parts.",
        );
    }
}

#[test]
fn a_mount_path_is_absolute_and_clean() {
    for mount in ["etc/a", "/", "/etc/../a", "/etc/a/", "/etc/a:ro"] {
        let sidecar = SidecarSpec {
            files: vec![file("a", mount)],
            scratch_path: None,
            ..spec("s")
        };
        only(
            &sidecar,
            SidecarField::FileMount(0),
            "Use an absolute path without ., .., : or empty parts.",
        );
    }
    let scratch = SidecarSpec {
        scratch_path: Some("data".into()),
        ..spec("s")
    };
    only(
        &scratch,
        SidecarField::ScratchPath,
        "Use an absolute path without ., .., : or empty parts.",
    );
}

#[test]
fn a_mount_below_the_shared_directory_is_refused() {
    for mount in [
        "/var/factory/shared/config.yaml",
        "/var/factory/shared",
        "/var/factory",
    ] {
        let sidecar = SidecarSpec {
            shared_dir: true,
            files: vec![file("a", mount)],
            ..spec("s")
        };
        only(
            &sidecar,
            SidecarField::FileMount(0),
            "The shared directory is mounted at /var/factory/shared. Choose a mount path \
             outside it.",
        );
    }
}

#[test]
fn a_scratch_path_on_the_shared_directory_is_refused() {
    let sidecar = |shared_dir| SidecarSpec {
        shared_dir,
        scratch_path: Some("/var/factory/shared".into()),
        ..spec("s")
    };
    only(
        &sidecar(true),
        SidecarField::ScratchPath,
        "The shared directory is mounted there. Choose another path.",
    );
    assert_eq!(errors(&sidecar(false)), []);
}

#[test]
fn nested_file_mounts_are_refused() {
    let nested = SidecarSpec {
        files: vec![
            file("dev/dex", "/etc/dex"),
            file("dev/dex.yaml", "/etc/dex/config.yaml"),
        ],
        ..spec("dex")
    };
    only(
        &nested,
        SidecarField::FileMount(1),
        "/etc/dex/config.yaml lies below /etc/dex. Mounts of a sidecar must not overlap.",
    );
    let twice = SidecarSpec {
        files: vec![file("a", "/etc/a"), file("b", "/etc/a")],
        ..spec("s")
    };
    only(
        &twice,
        SidecarField::FileMount(1),
        "/etc/a is mounted twice. Mounts of a sidecar must not overlap.",
    );
    // A sibling with a common name prefix is not below.
    let siblings = SidecarSpec {
        files: vec![file("a", "/etc/a"), file("b", "/etc/ab")],
        ..spec("s")
    };
    assert_eq!(errors(&siblings), []);
}

#[test]
fn a_file_mount_and_the_scratch_path_do_not_overlap() {
    let sidecar = SidecarSpec {
        scratch_path: Some("/data".into()),
        files: vec![file("a", "/data/a")],
        ..spec("s")
    };
    only(
        &sidecar,
        SidecarField::FileMount(0),
        "/data/a lies below /data. Mounts of a sidecar must not overlap.",
    );
}

#[test]
fn a_sidecar_has_at_most_ten_file_entries() {
    let sidecar = SidecarSpec {
        files: (0..11).map(|i| file("a", &format!("/etc/{i}"))).collect(),
        ..spec("s")
    };
    only(
        &sidecar,
        SidecarField::Files,
        "A sidecar has at most 10 file entries.",
    );
}

#[test]
fn an_empty_image_is_refused() {
    let sidecar = SidecarSpec {
        image: " ".into(),
        ..spec("s")
    };
    only(&sidecar, SidecarField::Image, "Enter an image.");
}

#[test]
fn optional_fields_of_a_stored_definition_take_their_defaults() {
    let read: SidecarSpec = serde_json::from_str(
        r#"{"name": "db", "image": "i", "mcp": {"port": 1}, "start_probe": {"type": "none"}}"#,
    )
    .unwrap();
    assert_eq!(read.start_timeout_seconds, 120);
    assert_eq!(read.mcp.as_ref().unwrap().path, "/mcp");
    assert_eq!(read.start_probe, Some(StartProbe::None));
    assert!(!read.shared_dir && read.files.is_empty() && read.ports.is_empty());
}
