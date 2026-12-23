//! The `imageBuild` configuration section: where and how project image builds run.
//!
//! The feature is on only while [`ImageBuildConfig::enabled`] holds; the chart pins the default
//! builder and pusher images, the binary only carries their default arguments.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{ConfigError, SandboxResources, SandboxToleration, sandbox_pod};

const DEFAULT_DEADLINE_SECONDS: u64 = 1800;

/// Default build retention: seven days.
const DEFAULT_RETENTION_SECONDS: u64 = 604_800;

/// Shortest build retention: one scan interval.
const MIN_RETENTION_SECONDS: u64 = 3600;

const DEFAULT_BUILDER_ARGS: &[&str] = &[
    "--context=dir://$(DF_CONTEXT_DIR)",
    "--dockerfile=$(DF_CONTAINERFILE)",
    "--no-push",
    "--tar-path=$(DF_OUTPUT)",
    "--destination=$(DF_IMAGE_REF)",
];

const DEFAULT_PUSHER_ARGS: &[&str] = &[
    "push",
    "$(DF_OUTPUT)",
    "$(DF_IMAGE_REF)",
    "--image-refs",
    "/dev/termination-log",
];

/// One container of a build pod: its image and arguments (Kubernetes `$(VAR)` expansion of the
/// `DF_*` environment applies to them). Empty `args` select the default of the container.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct BuildContainerConfig {
    pub image: String,
    pub args: Vec<String>,
}

fn args_or_default(args: &[String], default: &[&str]) -> Vec<String> {
    if args.is_empty() {
        default.iter().map(|a| (*a).to_string()).collect()
    } else {
        args.to_vec()
    }
}

/// Instance configuration of image builds (`imageBuild`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ImageBuildConfig {
    /// Namespace of the build pods; the control plane never creates it.
    pub namespace: String,
    /// Registry path images are pushed under: `<registryPrefix>/<project key>:<tag>`.
    pub registry_prefix: String,
    /// `kubernetes.io/dockerconfigjson` Secret in the build namespace, mounted into the pusher.
    pub push_secret: String,
    /// Writes the image tarball; receives no credentials.
    pub builder: BuildContainerConfig,
    /// Pushes the tarball and reports the digest in its termination message.
    pub pusher: BuildContainerConfig,
    /// Longest run of a build pod.
    pub deadline_seconds: u64,
    /// Seconds a finished build keeps its log and image before build retention deletes them.
    pub retention_seconds: u64,
    /// Builds that run at the same time across projects; unset means no limit.
    pub max_concurrent: Option<u32>,
    /// Requests and limits of both build containers.
    pub resources: SandboxResources,
    /// Node labels a build pod must match; the image gets the architecture of its node.
    pub node_selector: BTreeMap<String, String>,
    /// Taints a build pod tolerates.
    pub tolerations: Vec<SandboxToleration>,
}

impl Default for ImageBuildConfig {
    fn default() -> Self {
        Self {
            namespace: String::new(),
            registry_prefix: String::new(),
            push_secret: String::new(),
            builder: BuildContainerConfig::default(),
            pusher: BuildContainerConfig::default(),
            deadline_seconds: DEFAULT_DEADLINE_SECONDS,
            retention_seconds: DEFAULT_RETENTION_SECONDS,
            max_concurrent: None,
            resources: SandboxResources::default(),
            node_selector: BTreeMap::new(),
            tolerations: Vec::new(),
        }
    }
}

impl ImageBuildConfig {
    /// Arguments of the builder container: configured, or Kaniko's.
    pub fn builder_args(&self) -> Vec<String> {
        args_or_default(&self.builder.args, DEFAULT_BUILDER_ARGS)
    }

    /// Arguments of the pusher container: configured, or `crane push`.
    pub fn pusher_args(&self) -> Vec<String> {
        args_or_default(&self.pusher.args, DEFAULT_PUSHER_ARGS)
    }
    /// Keys (as written in the YAML) that block the feature because they are unset or blank.
    pub fn missing_keys(&self) -> Vec<&'static str> {
        [
            ("imageBuild.namespace", &self.namespace),
            ("imageBuild.registryPrefix", &self.registry_prefix),
            ("imageBuild.pushSecret", &self.push_secret),
            ("imageBuild.builder.image", &self.builder.image),
            ("imageBuild.pusher.image", &self.pusher.image),
        ]
        .into_iter()
        .filter(|(_, value)| value.trim().is_empty())
        .map(|(key, _)| key)
        .collect()
    }

    /// Whether image builds are offered: every required key is set. The push Secret's existence
    /// is not checked.
    pub fn enabled(&self) -> bool {
        self.missing_keys().is_empty()
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        let invalid =
            |key: &str, why: &str| Err(ConfigError::Invalid(format!("`imageBuild.{key}` {why}")));
        if self.deadline_seconds == 0 {
            return invalid("deadlineSeconds", "must be at least 1");
        }
        if self.retention_seconds < MIN_RETENTION_SECONDS {
            return invalid(
                "retentionSeconds",
                &format!("must be at least {MIN_RETENTION_SECONDS}"),
            );
        }
        if self.max_concurrent == Some(0) {
            return invalid(
                "maxConcurrent",
                "must be at least 1: with 0 no build ever starts",
            );
        }
        for (key, name) in [
            ("namespace", &self.namespace),
            ("pushSecret", &self.push_secret),
        ] {
            if !name.trim().is_empty() && !crate::host::is_dns_subdomain(name) {
                return invalid(key, &format!("{name:?} is not a valid Kubernetes name"));
            }
        }
        let prefix = &self.registry_prefix;
        if prefix.ends_with('/')
            || prefix
                .chars()
                .any(|c| c.is_ascii_uppercase() || c.is_whitespace())
        {
            return invalid(
                "registryPrefix",
                "must be a lower-case registry path without a trailing `/`",
            );
        }
        sandbox_pod::validate_node_selector("imageBuild.nodeSelector", &self.node_selector)?;
        sandbox_pod::validate_tolerations("imageBuild.tolerations", &self.tolerations)?;
        sandbox_pod::validate_resources("imageBuild.resources", &self.resources)
    }
}

#[cfg(test)]
mod tests;
