//! The definition of a sidecar and its validation (`specs/sidecar-services`, design D1).

use std::collections::{BTreeMap, BTreeSet};

use df_sandbox_contract::paths::SANDBOX_SHARED_DIR;
use serde::{Deserialize, Serialize};

use crate::config::SandboxResources;
use crate::config::quantity::quantity_nanos;
use crate::host::is_dns_label;

/// Most sidecars a project has.
pub const MAX_SIDECARS: usize = 5;
const MAX_NAME_CHARS: usize = 40;
const MAX_PORTS: usize = 8;
const MAX_FILE_ENTRIES: usize = 10;
/// Longest purpose of a sidecar, in characters.
pub const PURPOSE_MAX_CHARS: usize = 500;
const DEFAULT_START_TIMEOUT_SECONDS: u32 = 120;

/// A sidecar of a project, as stored and as a run keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarSpec {
    pub name: String,
    pub image: String,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub ports: Vec<u16>,
    #[serde(default)]
    pub env: Vec<SidecarEnvVar>,
    /// The sidecar's own CPU and memory and its ephemeral storage request; missing values come
    /// from `sandbox.sidecarDefaultResources`. No ephemeral storage limit: it would limit the
    /// whole pod.
    #[serde(default)]
    pub resources: SandboxResources,
    /// `None`: the default probe (TCP on the MCP port, else on the first port, else none).
    #[serde(default)]
    pub start_probe: Option<StartProbe>,
    #[serde(default = "default_start_timeout")]
    pub start_timeout_seconds: u32,
    #[serde(default)]
    pub scratch_path: Option<String>,
    /// Size limit of the scratch directory's `emptyDir`, a Kubernetes quantity above zero.
    /// Needs a scratch path; limits the scratch directory and nothing else.
    #[serde(default)]
    pub scratch_size_limit: Option<String>,
    /// Shown to the agent in the run instructions.
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub mcp: Option<SidecarMcpEndpoint>,
    /// Whether the sidecar mounts the shared directory.
    #[serde(default)]
    pub shared_dir: bool,
    #[serde(default)]
    pub files: Vec<SidecarFileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarEnvVar {
    pub name: String,
    pub value: String,
}

/// The start probe of a sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum StartProbe {
    Tcp { port: u16 },
    Http { port: u16, path: String },
    None,
}

/// The MCP endpoint of a sidecar (Streamable HTTP).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarMcpEndpoint {
    pub port: u16,
    #[serde(default = "default_mcp_path")]
    pub path: String,
}

/// A repository file or directory mounted read-only into a sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarFileEntry {
    /// Relative to the repository root.
    pub path: String,
    /// Absolute path in the sidecar.
    pub mount: String,
    /// Mounts the entry's files with mode `0555` instead of `0444`.
    #[serde(default)]
    pub executable: bool,
}

/// A repository file read for a file entry of a run's sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarFile {
    /// Name of the sidecar.
    pub sidecar: String,
    /// Index of the file entry in [`SidecarSpec::files`].
    pub entry: usize,
    /// Path below the entry's repository path, `/`-separated; empty when the entry names a file.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The field of the sidecar form an error belongs to. The number is the row of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidecarField {
    /// The project's list of sidecars as a whole.
    Sidecars,
    Name,
    Image,
    Ports,
    Env(usize),
    Request(String),
    Limit(String),
    StartProbe,
    StartTimeout,
    ScratchPath,
    ScratchSizeLimit,
    Purpose,
    McpPort,
    McpPath,
    Files,
    FilePath(usize),
    FileMount(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarError {
    pub field: SidecarField,
    pub message: String,
}

fn default_start_timeout() -> u32 {
    DEFAULT_START_TIMEOUT_SECONDS
}

fn default_mcp_path() -> String {
    "/mcp".to_string()
}

impl SidecarSpec {
    /// A sidecar with every optional field at its default.
    pub fn new(name: impl Into<String>, image: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            image: image.into(),
            command: Vec::new(),
            args: Vec::new(),
            ports: Vec::new(),
            env: Vec::new(),
            resources: SandboxResources::default(),
            start_probe: None,
            start_timeout_seconds: DEFAULT_START_TIMEOUT_SECONDS,
            scratch_path: None,
            scratch_size_limit: None,
            purpose: String::new(),
            mcp: None,
            shared_dir: false,
            files: Vec::new(),
        }
    }

    /// Every problem of this definition on its own; [`validate_project`] checks what sidecars
    /// of one project must not share.
    pub fn validate(&self) -> Vec<SidecarError> {
        let mut errors = Vec::new();
        self.check_name_and_image(&mut errors);
        self.check_ports(&mut errors);
        self.check_env(&mut errors);
        self.check_resources(&mut errors);
        self.check_start(&mut errors);
        self.check_mounts(&mut errors);
        errors
    }

    fn check_name_and_image(&self, errors: &mut Vec<SidecarError>) {
        let name = &self.name;
        if ["agent", "factory", "ext"].contains(&name.as_str()) {
            let message = format!(
                "{name} is reserved. Choose another name; agent, factory and ext name parts of \
                 every run."
            );
            errors.push(error(SidecarField::Name, message));
        } else if name == "new" {
            let message = "new is the address of the page for a new sidecar. Choose another name.";
            errors.push(error(SidecarField::Name, message));
        } else if !is_dns_label(name) || name.len() > MAX_NAME_CHARS {
            let message = "Use lowercase letters, digits and hyphens, up to 40 characters.";
            errors.push(error(SidecarField::Name, message));
        }
        if self.image.trim().is_empty() {
            errors.push(error(SidecarField::Image, "Enter an image."));
        }
    }

    fn check_ports(&self, errors: &mut Vec<SidecarError>) {
        if self.ports.len() > MAX_PORTS {
            errors.push(error(SidecarField::Ports, "A sidecar has at most 8 ports."));
        }
        if self.ports.contains(&0) {
            errors.push(error(SidecarField::Ports, "Use ports from 1 to 65535."));
        }
        let mut seen = BTreeSet::new();
        if let Some(port) = self.ports.iter().find(|port| !seen.insert(**port)) {
            let message = format!("Port {port} is listed twice.");
            errors.push(error(SidecarField::Ports, message));
        }
        let Some(mcp) = &self.mcp else { return };
        if !self.ports.contains(&mcp.port) {
            let ports: Vec<_> = self.ports.iter().map(ToString::to_string).collect();
            let message = format!("Use one of the sidecar's ports: {}.", ports.join(", "));
            errors.push(error(SidecarField::McpPort, message));
        }
        if !mcp.path.starts_with('/') {
            let message = "Use a path that starts with /.";
            errors.push(error(SidecarField::McpPath, message));
        }
    }

    fn check_env(&self, errors: &mut Vec<SidecarError>) {
        for (row, variable) in self.env.iter().enumerate() {
            let name = &variable.name;
            let proxy = ["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY"];
            if proxy.iter().any(|p| name == p || *name == p.to_lowercase()) {
                let message = format!(
                    "{name} is set by Dark Factory: every sidecar gets the agent's proxy settings."
                );
                errors.push(error(SidecarField::Env(row), message));
            } else if !is_c_identifier(name) {
                let message = "Use letters, digits and underscores; the first character is not \
                               a digit.";
                errors.push(error(SidecarField::Env(row), message));
            }
        }
    }

    fn check_resources(&self, errors: &mut Vec<SidecarError>) {
        let SandboxResources { requests, limits } = &self.resources;
        for (entries, field, allowed, message) in [
            (
                requests,
                SidecarField::Request as fn(String) -> _,
                &["cpu", "memory", "ephemeral-storage"][..],
                "Only cpu, memory and ephemeral-storage can be set.",
            ),
            (
                limits,
                SidecarField::Limit,
                &["cpu", "memory"][..],
                "Only cpu and memory can be limited.",
            ),
        ] {
            for (name, quantity) in entries {
                if !allowed.contains(&name.as_str()) {
                    errors.push(error(field(name.clone()), message));
                } else if quantity_nanos(quantity).is_none() {
                    let message = "Use a Kubernetes quantity such as 500m or 1Gi.";
                    errors.push(error(field(name.clone()), message));
                }
            }
        }
        for (name, request) in requests {
            let Some(limit) = limits.get(name) else {
                continue;
            };
            let above = quantity_nanos(request)
                .zip(quantity_nanos(limit))
                .is_some_and(|(request, limit)| request > limit);
            if above {
                let message = format!("The request is above the limit of {limit}.");
                errors.push(error(SidecarField::Request(name.clone()), message));
            }
        }
    }

    fn check_start(&self, errors: &mut Vec<SidecarError>) {
        match &self.start_probe {
            Some(StartProbe::Tcp { port: 0 } | StartProbe::Http { port: 0, .. }) => {
                let message = "Use a probe port from 1 to 65535.";
                errors.push(error(SidecarField::StartProbe, message));
            }
            Some(StartProbe::Http { path, .. }) if !path.starts_with('/') => {
                let message = "Use a path that starts with /.";
                errors.push(error(SidecarField::StartProbe, message));
            }
            _ => {}
        }
        if !(10..=300).contains(&self.start_timeout_seconds) {
            let message = "Use 10 to 300 seconds.";
            errors.push(error(SidecarField::StartTimeout, message));
        }
        if self.purpose.chars().count() > PURPOSE_MAX_CHARS {
            let message = "Use at most 500 characters.";
            errors.push(error(SidecarField::Purpose, message));
        }
    }

    /// The file entries, and that no two mounts of the sidecar overlap: the kubelet would fail
    /// the container.
    fn check_mounts(&self, errors: &mut Vec<SidecarError>) {
        const BAD_MOUNT: &str = "Use an absolute path without ., .., : or empty parts.";
        if let Some(limit) = &self.scratch_size_limit {
            if self.scratch_path.is_none() {
                let message = "Set a scratch path, or leave this empty.";
                errors.push(error(SidecarField::ScratchSizeLimit, message));
            } else if quantity_nanos(limit).is_none_or(|nanos| nanos <= 0) {
                let message = "Use a Kubernetes quantity above zero such as 1Gi.";
                errors.push(error(SidecarField::ScratchSizeLimit, message));
            }
        }
        let shared = self.shared_dir.then_some(SANDBOX_SHARED_DIR);
        let mut mounted: Vec<&str> = Vec::new();
        if let Some(path) = &self.scratch_path {
            if !is_mount_path(path) {
                errors.push(error(SidecarField::ScratchPath, BAD_MOUNT));
            } else if shared.is_some_and(|shared| overlap(path, shared).is_some()) {
                let message = "The shared directory is mounted there. Choose another path.";
                errors.push(error(SidecarField::ScratchPath, message));
            } else {
                mounted.push(path);
            }
        }
        if self.files.len() > MAX_FILE_ENTRIES {
            let message = "A sidecar has at most 10 file entries.";
            errors.push(error(SidecarField::Files, message));
        }
        for (row, entry) in self.files.iter().enumerate() {
            if !is_clean_path(&entry.path) {
                let message = "Use a path inside the repository, without ., .. or empty parts.";
                errors.push(error(SidecarField::FilePath(row), message));
            }
            let mount = entry.mount.as_str();
            if !is_mount_path(mount) {
                errors.push(error(SidecarField::FileMount(row), BAD_MOUNT));
            } else if shared.is_some_and(|shared| overlap(mount, shared).is_some()) {
                let message = "The shared directory is mounted at /var/factory/shared. Choose a \
                               mount path outside it.";
                errors.push(error(SidecarField::FileMount(row), message));
            } else if let Some(problem) = mounted.iter().find_map(|other| overlap(mount, other)) {
                let message = format!("{problem}. Mounts of a sidecar must not overlap.");
                errors.push(error(SidecarField::FileMount(row), message));
            } else {
                mounted.push(mount);
            }
        }
    }
}

/// Checks what the sidecars of a project share: their number, names and ports. A clash is
/// reported for the later sidecar, so pass the one being saved last.
pub fn validate_project(sidecars: &[SidecarSpec]) -> Vec<SidecarError> {
    let mut errors = Vec::new();
    if sidecars.len() > MAX_SIDECARS {
        let message = "A project can have at most 5 sidecars.";
        errors.push(error(SidecarField::Sidecars, message));
    }
    let mut names = BTreeSet::new();
    let mut ports: BTreeMap<u16, &str> = BTreeMap::new();
    for sidecar in sidecars {
        let name = sidecar.name.as_str();
        if !names.insert(name) {
            let message = format!("A sidecar named {name} exists already.");
            errors.push(error(SidecarField::Name, message));
        }
        for port in &sidecar.ports {
            let owner = *ports.entry(*port).or_insert(name);
            if owner != name {
                let message = format!("Port {port} is used by sidecar {owner}.");
                errors.push(error(SidecarField::Ports, message));
            }
        }
    }
    errors
}

/// Every problem of `spec`, on its own and next to the `others` of its project.
pub fn validate_in_project(spec: &SidecarSpec, mut others: Vec<SidecarSpec>) -> Vec<SidecarError> {
    let mut errors = spec.validate();
    others.push(spec.clone());
    errors.extend(validate_project(&others));
    errors
}

fn error(field: SidecarField, message: impl Into<String>) -> SidecarError {
    SidecarError {
        field,
        message: message.into(),
    }
}

fn is_c_identifier(name: &str) -> bool {
    !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A relative path without `.`, `..` or empty parts.
fn is_clean_path(path: &str) -> bool {
    path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// An absolute path Kubernetes accepts as a mount path, below the root.
fn is_mount_path(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(is_clean_path) && !path.contains(':')
}

/// The time the runtime of a run with `sidecars` has to connect beyond
/// `runs.connectTimeoutSeconds` (design D4): they start one after another, and 30 s cover the
/// delivery of a failed probe's event. Zero without sidecars.
pub fn connect_allowance_seconds(sidecars: &[SidecarSpec]) -> u64 {
    if sidecars.is_empty() {
        return 0;
    }
    let start_timeouts: u64 = sidecars
        .iter()
        .map(|sidecar| u64::from(sidecar.start_timeout_seconds))
        .sum();
    start_timeouts + 30
}

/// The resources a sidecar's container gets: its own values over the instance defaults, per
/// resource, requests and limits apart (spec `sandbox-provisioning`, "Sidecar default
/// resources").
pub fn effective_resources(
    own: &SandboxResources,
    defaults: Option<&SandboxResources>,
) -> SandboxResources {
    let mut merged = defaults.cloned().unwrap_or_default();
    merged.requests.extend(own.requests.clone());
    merged.limits.extend(own.limits.clone());
    // A default never contradicts an own value: Kubernetes refuses a request above its limit.
    let above = |a: &str, b: &str| quantity_nanos(a) > quantity_nanos(b);
    for (name, limit) in &own.limits {
        if let Some(request) = merged.requests.get_mut(name)
            && !own.requests.contains_key(name)
            && above(request, limit)
        {
            request.clone_from(limit);
        }
    }
    for (name, request) in &own.requests {
        if let Some(limit) = merged.limits.get_mut(name)
            && !own.limits.contains_key(name)
            && above(request, limit)
        {
            limit.clone_from(request);
        }
    }
    merged
}

/// How two mount paths overlap, if they do.
fn overlap(mount: &str, other: &str) -> Option<String> {
    let below = |inner: &str, outer: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    if mount == other {
        Some(format!("{mount} is mounted twice"))
    } else if below(mount, other) {
        Some(format!("{mount} lies below {other}"))
    } else if below(other, mount) {
        Some(format!("{other} lies below {mount}"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
