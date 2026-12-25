//! The scopes of commit subjects (`docs/commits.md`, spec `commit-messages`).
//!
//! Scopes name components a non-developer recognizes, not crates. Every directory under `crates/`
//! and `plugins/` belongs to exactly one scope; areas without a crate list the paths they cover
//! (informational, they are not checked).

pub(crate) struct Scope {
    pub(crate) name: &'static str,
    /// Directories (`crates/<name>`, `plugins/<name>`, `deploy/e2e`) or free-text areas.
    pub(crate) covers: &'static [&'static str],
}

pub(crate) const SCOPES: &[Scope] = &[
    Scope {
        name: "web",
        covers: &["crates/df-web"],
    },
    Scope {
        name: "control-plane",
        covers: &[
            "crates/dark-factory",
            "crates/df-core",
            "crates/df-db",
            "crates/df-orchestrator",
            "crates/df-proto",
            "crates/df-telemetry",
            "crates/df-tls",
            "crates/df-artifact-types",
        ],
    },
    Scope {
        name: "runtime",
        covers: &[
            "crates/factory-agent",
            "crates/df-harness",
            "crates/df-agent-channel",
            "crates/df-sandbox-contract",
        ],
    },
    Scope {
        name: "gateway",
        covers: &["crates/df-gateway", "crates/df-gateway-control"],
    },
    Scope {
        name: "webhook-receiver",
        covers: &[
            "crates/df-webhook-receiver",
            "deploy/helm/webhook-receiver",
            "deploy/compose/webhook-receiver",
        ],
    },
    Scope {
        name: "minion",
        covers: &["crates/df-minion"],
    },
    Scope {
        name: "kubernetes",
        covers: &["crates/df-k8s"],
    },
    Scope {
        name: "plugins",
        covers: &[
            "crates/df-plugins",
            "plugins/forge-common",
            "plugins/test-probe",
            "plugins/test-secret-store",
        ],
    },
    Scope {
        name: "forgejo",
        covers: &["plugins/forgejo"],
    },
    Scope {
        name: "github",
        covers: &["plugins/github"],
    },
    Scope {
        name: "openbao",
        covers: &["plugins/openbao"],
    },
    Scope {
        name: "testing",
        covers: &["crates/df-test-postgres", "crates/fake-acp-agent"],
    },
    Scope {
        name: "e2e",
        covers: &["crates/df-e2e", "deploy/e2e"],
    },
    Scope {
        name: "helm",
        covers: &["deploy/helm"],
    },
    Scope {
        name: "images",
        covers: &["deploy/images"],
    },
    Scope {
        name: "contract",
        covers: &["contract"],
    },
    Scope {
        name: "openspec",
        covers: &["openspec"],
    },
    Scope {
        name: "adr",
        covers: &["docs/adr"],
    },
    Scope {
        name: "docs",
        covers: &["docs", "design", "product"],
    },
    Scope {
        name: "agents",
        covers: &[".claude", ".agents", "AGENTS.md"],
    },
    Scope {
        name: "ci",
        covers: &[".github"],
    },
    Scope {
        name: "build",
        covers: &["Bazel files", "Cargo manifests", "Justfile", "lefthook.yml"],
    },
    Scope {
        name: "tools",
        covers: &["pinned tools (multitool.lock.json)"],
    },
    Scope {
        name: "deps",
        covers: &["dependency updates"],
    },
    Scope {
        name: "xtask",
        covers: &["tools/xtask"],
    },
    Scope {
        name: "release",
        covers: &["release workflow and release notes"],
    },
];

pub(crate) fn is_scope(name: &str) -> bool {
    SCOPES.iter().any(|s| s.name == name)
}

/// The scope that covers `crates/<dir>` or `plugins/<dir>`, for the hint on a crate name used as
/// scope.
pub(crate) fn scope_of_directory(dir: &str) -> Option<&'static str> {
    SCOPES
        .iter()
        .find(|s| {
            s.covers
                .iter()
                .any(|c| c.rsplit_once('/').is_some_and(|(_, d)| d == dir) && is_member_path(c))
        })
        .map(|s| s.name)
}

fn is_member_path(path: &str) -> bool {
    path.starts_with("crates/") || path.starts_with("plugins/")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use super::*;

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn member_dirs(root: &Path) -> Vec<String> {
        let mut dirs = Vec::new();
        for parent in ["crates", "plugins"] {
            for entry in std::fs::read_dir(root.join(parent)).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    dirs.push(format!("{parent}/{}", entry.file_name().to_string_lossy()));
                }
            }
        }
        dirs.sort();
        dirs
    }

    #[test]
    fn every_crate_and_plugin_directory_belongs_to_exactly_one_scope() {
        let mut owners: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for scope in SCOPES {
            for path in scope.covers.iter().filter(|p| is_member_path(p)) {
                owners.entry(path).or_default().push(scope.name);
            }
        }
        let problems: Vec<String> = member_dirs(&repo_root())
            .iter()
            .filter_map(|dir| match owners.get(dir.as_str()).map(Vec::len) {
                Some(1) => None,
                n => Some(format!("{dir}: {} scopes", n.unwrap_or(0))),
            })
            .collect();
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn scope_table_names_no_missing_directory() {
        let root = repo_root();
        let missing: Vec<_> = SCOPES
            .iter()
            .flat_map(|s| s.covers.iter())
            .filter(|p| is_member_path(p) && !root.join(p).is_dir())
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn commits_doc_lists_every_scope() {
        let doc = std::fs::read_to_string(repo_root().join("docs/commits.md")).unwrap();
        let missing: Vec<_> = SCOPES
            .iter()
            .filter(|s| !doc.contains(&format!("`{}`", s.name)))
            .map(|s| s.name)
            .collect();
        assert!(missing.is_empty(), "docs/commits.md lacks {missing:?}");
    }

    #[test]
    fn crate_directory_maps_to_its_scope() {
        assert_eq!(scope_of_directory("df-web"), Some("web"));
        assert_eq!(scope_of_directory("test-probe"), Some("plugins"));
        assert_eq!(scope_of_directory("frontend"), None);
    }
}
