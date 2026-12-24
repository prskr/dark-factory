//! Instance configuration (`InstanceConfig`) loaded from YAML (`--config`).
//!
//! Secrets are always referenced via file paths (`*_file`), never inline values.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use df_sandbox_contract::LandlockMode;
use jiff::SignedDuration;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::secret_ref::SecretRef;

mod data_key;
mod image_build;
pub(crate) mod quantity;
mod sandbox_pod;
mod secret_store;
mod webhook_receiver;
pub use webhook_receiver::{ReceiverTls, SigningKeyReference, WebhookReceiverConfig};

pub use data_key::DataKeyConfig;
pub use image_build::{BuildContainerConfig, ImageBuildConfig};
pub use quantity::quantity_nanos;

pub use secret_store::{
    BASE_URL_SETTING, MAX_CACHE_TTL_SECONDS, SecretStoreConfig, SecretStorePluginConfig,
};

pub use sandbox_pod::{SandboxResources, SandboxToleration, TaintEffect, TolerationOperator};

/// Default path to the instance configuration YAML file.
pub const DEFAULT_CONFIG_PATH: &str = "/etc/dark-factory/config.yaml";

/// Longest `plugins.<name>.callTimeoutSeconds`. The feedback tool's cursor overlap (5 minutes)
/// assumes a plugin call is shorter than that.
pub const MAX_PLUGIN_CALL_TIMEOUT_SECONDS: u64 = 300;

/// Errors returned when loading or validating [`InstanceConfig`].
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid YAML configuration: {0}")]
    Yaml(#[from] serde_saphyr::Error),
    #[error("invalid configuration: {0}")]
    Invalid(String),
    #[error("failed to read secret file `{path}`: {source}")]
    SecretFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Top-level instance configuration deserialized from `/etc/dark-factory/config.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceConfig {
    #[serde(default = "default_instance_name")]
    pub instance_name: String,
    pub database: DatabaseConfig,
    /// Externally visible base URL of the control plane, e.g. `https://factory.example.org`.
    /// The OIDC redirect URI is `<publicUrl>/auth/callback`; the web UI shows absolute URLs
    /// (such as the webhook URL) below it. Required with `auth`.
    #[serde(
        default,
        deserialize_with = "deserialize_public_url",
        serialize_with = "serialize_public_url"
    )]
    pub public_url: Option<url::Url>,
    #[serde(default)]
    pub server: ServerConfig,
    /// OIDC login of the web UI. Without it `serve` mounts only the assets, the public key of the lifecycle events and the webhooks.
    #[serde(default)]
    pub auth: Option<AuthConfig>,
    #[serde(default)]
    pub gateway: GatewayConfig,
    #[serde(default)]
    pub sandbox: SandboxSectionConfig,
    #[serde(default)]
    pub cluster_targets: ClusterTargetsConfig,
    #[serde(default)]
    pub agent: AgentConfig,
    #[serde(default)]
    pub harness: HarnessConfig,
    /// Required: `runs.chatKeepAliveSeconds` has no crate default.
    pub runs: RunsConfig,
    #[serde(default)]
    pub volumes: VolumesConfig,
    #[serde(default)]
    pub web: WebConfig,
    #[serde(default)]
    pub network: NetworkConfig,
    /// Integration plugins by name (`forgejo`, ...).
    #[serde(default)]
    pub plugins: BTreeMap<String, PluginConfig>,
    /// The link to the webhook receiver; absent: none.
    pub webhook_receiver: Option<WebhookReceiverConfig>,
    /// Secret store plugins, the read cache and the default secret store.
    #[serde(default)]
    pub secret_store: SecretStoreConfig,
    /// The data key that seals OAuth grants in the database.
    #[serde(default)]
    pub data_key: DataKeyConfig,
    #[serde(default)]
    pub lifecycle_events: crate::lifecycle::LifecycleEventsConfig,
    #[serde(default)]
    pub artifacts: ArtifactsConfig,
    #[serde(default)]
    pub scheduling: SchedulingConfig,
    #[serde(default)]
    pub tasks: TasksConfig,
    #[serde(default)]
    pub task_retention: TaskRetentionConfig,
    /// Builds of project images from `.dark-factory/`; offered once the section is complete.
    #[serde(default)]
    pub image_build: ImageBuildConfig,
}

impl InstanceConfig {
    /// The project image sources this instance offers.
    pub fn image_sources(&self) -> crate::ImageSources {
        crate::ImageSources {
            default_image: self.sandbox.provisioning.default_image.clone(),
            build: self.image_build.clone(),
        }
    }

    /// Parses an [`InstanceConfig`] from a YAML string.
    pub fn from_yaml_str(yaml: &str) -> Result<Self, ConfigError> {
        let cfg: Self = serde_saphyr::from_str(yaml)?;
        if cfg.runs.max_concurrent == 0 {
            return Err(ConfigError::Invalid(
                "`runs.maxConcurrent` must be at least 1: with 0 no run ever starts".into(),
            ));
        }
        if cfg.runs.max_concurrent_chats == 0 {
            return Err(ConfigError::Invalid(
                "`runs.maxConcurrentChats` must be at least 1: with 0 no chat run ever starts"
                    .into(),
            ));
        }
        cfg.lifecycle_events.validate()?;
        cfg.artifacts.validate()?;
        cfg.scheduling.validate()?;
        cfg.tasks.validate()?;
        cfg.gateway.validate()?;
        cfg.sandbox.provisioning.validate()?;
        cfg.image_build.validate()?;
        cfg.secret_store.validate(cfg.network.allow_plain_http)?;
        if cfg.auth.is_some() && cfg.public_url.is_none() {
            return Err(ConfigError::Invalid(
                "`publicUrl` is required when `auth` is set: the OIDC redirect URI is `<publicUrl>/auth/callback`"
                    .into(),
            ));
        }
        for (name, plugin) in &cfg.plugins {
            if plugin.call_timeout_seconds == 0 {
                return Err(ConfigError::Invalid(format!(
                    "`plugins.{name}.callTimeoutSeconds` must be at least 1: with 0 every call times out"
                )));
            }
            if plugin.call_timeout_seconds > MAX_PLUGIN_CALL_TIMEOUT_SECONDS {
                return Err(ConfigError::Invalid(format!(
                    "`plugins.{name}.callTimeoutSeconds` is {}, at most {MAX_PLUGIN_CALL_TIMEOUT_SECONDS} is allowed: \
                     `read_pull_request_feedback` relies on it for its `next_since` overlap",
                    plugin.call_timeout_seconds
                )));
            }
        }
        webhook_receiver::validate(&cfg)?;
        Ok(cfg)
    }

    /// Whether `publicUrl` is plain `http://` on a host other than this machine: logins and
    /// session cookies then travel unencrypted, and startup warns about it.
    pub fn public_url_is_plain_http_remote(&self) -> bool {
        let Some(url) = &self.public_url else {
            return false;
        };
        let local = match url.host() {
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        url.scheme() == "http" && !local
    }

    /// Reads and parses an [`InstanceConfig`] from a file path.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let contents = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_yaml_str(&contents)
    }
}

/// Parses `publicUrl` once, at load; the error names the setting.
fn deserialize_public_url<'de, D>(deserializer: D) -> Result<Option<url::Url>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    raw.map(|raw| {
        url::Url::parse(&raw)
            .map_err(|e| serde::de::Error::custom(format!("`publicUrl` is not a URL: {e}")))
    })
    .transpose()
}

#[expect(
    clippy::ref_option,
    reason = "the signature serde's `serialize_with` calls"
)]
fn serialize_public_url<S>(url: &Option<url::Url>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match url {
        Some(url) => serializer.serialize_str(url.as_str()),
        None => serializer.serialize_none(),
    }
}

/// Database connection and migration role configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseConfig {
    pub host: String,
    #[serde(default = "default_db_port")]
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password_file: PathBuf,
    #[serde(default = "default_db_schema")]
    pub schema: String,
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
    #[serde(default)]
    pub migrate: MigrateRoleConfig,
}

impl DatabaseConfig {
    /// Reads the database password from `password_file` (trimming trailing newlines).
    pub fn read_password(&self) -> Result<SecretString, ConfigError> {
        read_secret_file(&self.password_file)
    }
}

/// Optional application-role management settings used by `dark-factory migrate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MigrateRoleConfig {
    #[serde(default = "default_app_role")]
    pub app_role: String,
    #[serde(default)]
    pub manage_app_role: bool,
    #[serde(default)]
    pub app_password_file: Option<PathBuf>,
}

impl Default for MigrateRoleConfig {
    fn default() -> Self {
        Self {
            app_role: default_app_role(),
            manage_app_role: false,
            app_password_file: None,
        }
    }
}

impl MigrateRoleConfig {
    /// Reads the application role password from `app_password_file` if configured.
    pub fn read_app_password(&self) -> Result<Option<SecretString>, ConfigError> {
        self.app_password_file
            .as_deref()
            .map(read_secret_file)
            .transpose()
    }
}

/// Control-plane server listener ports (design D7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    #[serde(default = "default_http_port")]
    pub http_port: u16,
    /// Plain HTTP port with `/healthz` and `/readyz` for the kubelet; no Service, no `NetworkPolicy` rule.
    #[serde(default = "default_health_port")]
    pub health_port: u16,
    #[serde(default = "default_agent_port")]
    pub agent_port: u16,
    #[serde(default = "default_internal_grpc_port")]
    pub internal_grpc_port: u16,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            http_port: default_http_port(),
            health_port: default_health_port(),
            agent_port: default_agent_port(),
            internal_grpc_port: default_internal_grpc_port(),
        }
    }
}

/// OIDC client settings of the web UI (`docs/content/authentication/_index.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuthConfig {
    /// Issuer URL; `/.well-known/openid-configuration` is discovered below it.
    pub issuer_url: String,
    pub client_id: String,
    /// File holding the client secret (confidential client).
    pub client_secret_file: PathBuf,
    /// Name of the top-level token claim holding a flat list of roles.
    #[serde(default = "default_roles_claim")]
    pub roles_claim: String,
    /// Scopes requested in addition to `openid` and `profile`, e.g. `groups` for Dex.
    #[serde(default)]
    pub extra_scopes: Vec<String>,
}

impl AuthConfig {
    /// Reads the client secret from `client_secret_file`.
    pub fn read_client_secret(&self) -> Result<SecretString, ConfigError> {
        read_secret_file(&self.client_secret_file)
    }
}

/// Egress gateway listener ports (design D7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConfig {
    #[serde(default = "default_proxy_port")]
    pub proxy_port: u16,
    /// Port of the Git proxy (HTTPS) for sandboxes.
    #[serde(default = "default_git_port")]
    pub git_port: u16,
    /// Host name of the Git proxy URL in sandboxes, mapped to the gateway `ClusterIP` through
    /// their `/etc/hosts`. The gateway certificate must carry it. Default `<instanceName>-gateway`.
    #[serde(default)]
    pub git_host: Option<String>,
    /// Directory of the bare mirror repositories of the Git proxy.
    #[serde(default = "default_mirror_dir")]
    pub mirror_dir: PathBuf,
    /// Largest push body the Git proxy accepts, in bytes.
    #[serde(default = "default_max_push_size_bytes")]
    pub max_push_size_bytes: u64,
    #[serde(default = "default_internal_grpc_port")]
    pub internal_grpc_port: u16,
    #[serde(default = "default_health_port")]
    pub health_port: u16,
    /// DNS name of the control plane's Service, reached on `server.internalGrpcPort` for
    /// `PolicyWatch`. Its certificate must carry the name. Default `<instanceName>-control-plane`.
    #[serde(default)]
    pub control_plane_host: Option<String>,
    /// DNS name in the certificate of every gateway pod. The control plane only accepts
    /// `PolicyWatch` from, and only connects `Tail` to, peers with this name. Default
    /// `<instanceName>-gateway`.
    #[serde(default)]
    pub identity: Option<String>,
    /// DNS name of the headless Service of the gateway pods (`<name>.<namespace>.svc`); the
    /// control plane resolves it to find them. Without it the live egress log is unavailable.
    #[serde(default)]
    pub headless_service: Option<String>,
    /// Flow events kept in memory per gateway pod.
    #[serde(default = "default_flow_buffer_size")]
    pub buffer_size: usize,
    /// Flow events older than this many seconds are dropped from the buffers of the gateway
    /// pods and of the control plane (an `opened` event of an open connection is kept).
    #[serde(default = "default_flow_buffer_max_age_seconds")]
    pub buffer_max_age_seconds: u64,
    /// Pod and Service CIDRs of the cluster, refused as proxy destinations on top of the
    /// built-in private, loopback, link-local, CGNAT and unique-local ranges. The control plane
    /// applies them too to its OAuth requests for MCP servers (unless the credential allows a
    /// private network); an invalid CIDR fails its start-up.
    #[serde(default)]
    pub blocked_cidrs: Vec<String>,
    /// Seconds the gateway holds a `not-allowlisted` request while a board member can still
    /// approve it, before it answers 403. 0 holds nothing; at most [`MAX_HOLD_SECONDS`].
    #[serde(default = "default_hold_seconds")]
    pub hold_seconds: u64,
}

/// Upper limit of `gateway.holdSeconds`: clients rarely wait longer, and every hold occupies a
/// connection of the gateway.
const MAX_HOLD_SECONDS: u64 = 300;

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            proxy_port: default_proxy_port(),
            git_port: default_git_port(),
            git_host: None,
            mirror_dir: default_mirror_dir(),
            max_push_size_bytes: default_max_push_size_bytes(),
            internal_grpc_port: default_internal_grpc_port(),
            health_port: default_health_port(),
            control_plane_host: None,
            identity: None,
            headless_service: None,
            buffer_size: default_flow_buffer_size(),
            buffer_max_age_seconds: default_flow_buffer_max_age_seconds(),
            blocked_cidrs: Vec::new(),
            hold_seconds: default_hold_seconds(),
        }
    }
}

impl GatewayConfig {
    /// `hold_seconds` as a duration.
    pub fn hold(&self) -> Duration {
        Duration::from_secs(self.hold_seconds)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.hold_seconds > MAX_HOLD_SECONDS {
            return Err(ConfigError::Invalid(format!(
                "`gateway.holdSeconds` is {} but must be at most {MAX_HOLD_SECONDS}",
                self.hold_seconds
            )));
        }
        Ok(())
    }

    /// `buffer_max_age_seconds` as a duration.
    pub fn buffer_max_age(&self) -> Duration {
        Duration::from_secs(self.buffer_max_age_seconds)
    }

    /// The certificate name of the control plane.
    pub fn control_plane_name(&self, instance_name: &str) -> String {
        self.control_plane_host
            .clone()
            .unwrap_or_else(|| format!("{instance_name}-control-plane"))
    }

    /// The certificate name of the gateway pods.
    pub fn identity_name(&self, instance_name: &str) -> String {
        self.identity
            .clone()
            .unwrap_or_else(|| format!("{instance_name}-gateway"))
    }

    /// The host name of the Git proxy URL; defaults to [`Self::identity_name`].
    pub fn git_host_name(&self, instance_name: &str) -> String {
        self.git_host
            .clone()
            .unwrap_or_else(|| self.identity_name(instance_name))
    }
}

/// Namespaces in which sandboxes may be granted egress to cluster Services. Mirrors the chart's
/// `clusterTargets` value and therefore the RBAC the control plane has: it watches Services and
/// `EndpointSlices` exactly there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClusterTargetsConfig {
    /// The control plane may read Services in every namespace (`ClusterRole`).
    pub any_namespace: bool,
    /// Namespaces it may read when `any_namespace` is `false`.
    pub namespaces: Vec<String>,
}

/// The `sandbox` configuration section: provisioning settings plus the (optional) addresses of
/// the control plane and gateway. Both parts are flattened into one YAML table.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxSectionConfig {
    #[serde(flatten)]
    pub provisioning: SandboxProvisioningConfig,
    #[serde(flatten)]
    pub endpoints: SandboxEndpointsConfig,
}

/// Where sandboxes run and how they are provisioned. Handed to the Kubernetes provider as is.
///
/// This is the single place for provisioning defaults: every key missing from the YAML takes
/// its value from [`Default`], except `runtimeImage` and `issuerName` (they follow the release) and
/// `readOnlyDataSizeLimit`, `gitNetworkTimeoutSeconds`, `sharedDirSizeLimit` and
/// `sidecarDefaultResources` (the chart owns them): they have no default and are required. `storageClass` and `runtimeClassName` default to `None` (empty
/// string counts as unset) and then fall back to the cluster's default `StorageClass` and runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SandboxProvisioningConfig {
    /// Namespace holding sandboxes and task PVCs.
    pub namespace: String,
    /// Namespace of the control plane release (Leases, Services, Secrets).
    pub instance_namespace: String,
    pub service_account_name: String,
    #[serde(deserialize_with = "empty_string_is_none")]
    pub storage_class: Option<String>,
    pub pvc_size: String,
    /// Size limit of the `emptyDir` that serves as `/data` for a read-only workspace (a
    /// Kubernetes quantity). A pod above it is evicted.
    pub read_only_data_size_limit: String,
    #[serde(deserialize_with = "empty_string_is_none")]
    pub runtime_class_name: Option<String>,
    pub issuer_name: String,
    pub issuer_kind: String,
    pub issuer_group: String,
    pub certificate_duration: String,
    pub certificate_renew_before: String,
    pub runtime_image: String,
    /// Image of projects that use the instance default; unset (or blank) offers no such choice.
    #[serde(deserialize_with = "empty_string_is_none")]
    pub default_image: Option<String>,
    pub cluster_domain: String,
    /// `RUST_LOG` directive of the sandbox runtime. Passed on as is; an invalid value makes the
    /// runtime fall back to `info`.
    pub log_level: String,
    /// Whether the runtime confines the harness with Landlock.
    pub landlock: LandlockMode,
    /// Time limit of a Git command that talks to the remote in a sandbox (clone, fetch, push,
    /// the checkout of a blobless clone). Required and above zero: the chart owns the value.
    pub git_network_timeout_seconds: u64,
    /// Secrets in the sandbox namespace, applied to every sandbox Pod.
    pub image_pull_secrets: Vec<String>,
    /// Labels a node must carry to run a sandbox pod.
    pub node_selector: BTreeMap<String, String>,
    /// Taints sandbox pods tolerate.
    pub tolerations: Vec<SandboxToleration>,
    /// Kubernetes `affinity` of sandbox pods, passed through as is (`df-k8s` parses and checks
    /// it). An empty object counts as unset.
    #[serde(deserialize_with = "non_empty_object")]
    pub affinity: Option<serde_json::Value>,
    /// Requests and limits of the agent container. No defaults: the chart sets them.
    pub resources: SandboxResources,
    /// Size limit of the shared directory's `emptyDir` (a Kubernetes quantity).
    pub shared_dir_size_limit: String,
    /// Requests and limits a sidecar gets for what it doesn't set itself. Required, but may be
    /// empty; `None` only until validation.
    pub sidecar_default_resources: Option<SandboxResources>,
}

impl SandboxProvisioningConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        for (key, value) in [
            ("runtimeImage", &self.runtime_image),
            ("issuerName", &self.issuer_name),
            ("readOnlyDataSizeLimit", &self.read_only_data_size_limit),
            ("sharedDirSizeLimit", &self.shared_dir_size_limit),
        ] {
            if value.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "`sandbox.{key}` is required: the chart renders it"
                )));
            }
        }
        if self.git_network_timeout_seconds == 0 {
            return Err(ConfigError::Invalid(
                "`sandbox.gitNetworkTimeoutSeconds` is required and must be above zero: the chart renders it"
                    .into(),
            ));
        }
        quantity::validate_positive_quantity("sandbox.pvcSize", &self.pvc_size)?;
        quantity::validate_positive_quantity(
            "sandbox.readOnlyDataSizeLimit",
            &self.read_only_data_size_limit,
        )?;
        quantity::validate_positive_quantity(
            "sandbox.sharedDirSizeLimit",
            &self.shared_dir_size_limit,
        )?;
        let Some(sidecar_defaults) = &self.sidecar_default_resources else {
            return Err(ConfigError::Invalid(
                "`sandbox.sidecarDefaultResources` is required: the chart renders it".into(),
            ));
        };
        sandbox_pod::validate_resources("sandbox.sidecarDefaultResources", sidecar_defaults)?;
        if let Some(name) = self
            .image_pull_secrets
            .iter()
            .find(|name| !crate::host::is_dns_subdomain(name))
        {
            return Err(ConfigError::Invalid(format!(
                "`sandbox.imagePullSecrets` entry {name:?} is not a valid Secret name: \
                 use at most 253 lowercase alphanumerics, `-` or `.`, starting and ending with an alphanumeric"
            )));
        }
        sandbox_pod::validate_node_selector("sandbox.nodeSelector", &self.node_selector)?;
        sandbox_pod::validate_tolerations("sandbox.tolerations", &self.tolerations)?;
        sandbox_pod::validate_resources("sandbox.resources", &self.resources)?;
        match &self.affinity {
            Some(serde_json::Value::Object(_)) | None => Ok(()),
            Some(_) => Err(ConfigError::Invalid(
                "`sandbox.affinity` must be an object with `nodeAffinity`, `podAffinity` or `podAntiAffinity`"
                    .into(),
            )),
        }
    }
}

fn non_empty_object<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.filter(|v| v.as_object().is_none_or(|o| !o.is_empty())))
}

/// Optional overrides for the addresses sandboxes use to reach the control plane and the
/// gateway. They are only read at startup to resolve the final values, which then live in the
/// Kubernetes provider's configuration and nowhere else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SandboxEndpointsConfig {
    /// Fixed control plane `ClusterIP`; resolved from the Service when unset.
    pub control_plane_ip: Option<std::net::IpAddr>,
    /// Fixed gateway `ClusterIP`; resolved from the Service when unset.
    pub gateway_ip: Option<std::net::IpAddr>,
    /// Service name used to look up the control plane `ClusterIP`. Without it, `dark-factory`
    /// tries `<instanceName>-control-plane` and `dark-factory-control-plane`.
    pub control_plane_service_name: Option<String>,
    /// Service name used to look up the gateway `ClusterIP`. Without it, `dark-factory` tries
    /// `<instanceName>-gateway`, `<instanceName>-egress-gateway` and `dark-factory-gateway`.
    pub gateway_service_name: Option<String>,
    /// TLS server name of the control plane agent endpoint; defaults to
    /// `<instanceName>-control-plane`.
    pub control_plane_tls_server_name: Option<String>,
}

fn empty_string_is_none<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    Ok(opt.filter(|s| !s.trim().is_empty()))
}

impl Default for SandboxProvisioningConfig {
    fn default() -> Self {
        Self {
            namespace: default_sandbox_namespace(),
            instance_namespace: default_instance_namespace(),
            service_account_name: "dark-factory-sandbox".to_string(),
            storage_class: None,
            pvc_size: "20Gi".to_string(),
            read_only_data_size_limit: String::new(),
            runtime_class_name: None,
            issuer_name: String::new(),
            issuer_kind: "ClusterIssuer".to_string(),
            issuer_group: "cert-manager.io".to_string(),
            certificate_duration: "6h".to_string(),
            certificate_renew_before: "2h".to_string(),
            runtime_image: String::new(),
            default_image: None,
            cluster_domain: "cluster.local".to_string(),
            log_level: "info".to_string(),
            landlock: LandlockMode::default(),
            // Invalid: the configuration has to set it (the chart does).
            git_network_timeout_seconds: 0,
            image_pull_secrets: Vec::new(),
            node_selector: BTreeMap::new(),
            tolerations: Vec::new(),
            affinity: None,
            resources: SandboxResources::default(),
            shared_dir_size_limit: String::new(),
            sidecar_default_resources: None,
        }
    }
}

/// Agent port settings: server certificate and Git credential user name. The commit identity is
/// the run's persona identity, not an instance setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentConfig {
    /// Server certificate and client CA for the mTLS agent port. Required by `serve`.
    #[serde(default)]
    pub tls: Option<AgentTlsConfig>,
    /// User name sent with the project's forge token in a Git credential grant.
    #[serde(default = "default_git_username")]
    pub git_username: String,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            tls: None,
            git_username: default_git_username(),
        }
    }
}

/// PEM files of the agent port: server certificate chain, its key and the CA bundle that
/// signs the sandbox pods' client certificates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentTlsConfig {
    pub cert_file: PathBuf,
    pub key_file: PathBuf,
    pub client_ca_file: PathBuf,
}

/// Name of the Claude Code harness (persona `harness` value, key of the harness image map).
pub const CLAUDE_CODE_HARNESS: &str = "claude-code";

/// Name of the `OpenCode` harness (persona `harness` value, key of the harness image map).
pub const OPENCODE_HARNESS: &str = "opencode";

/// Name of the Mistral Vibe harness (persona `harness` value, key of the harness image map).
pub const MISTRAL_VIBE_HARNESS: &str = "mistral-vibe";

/// Instance-wide harness defaults; persona fields override them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HarnessConfig {
    #[serde(default)]
    pub claude_code: ClaudeCodeConfig,
    #[serde(default)]
    pub opencode: OpenCodeConfig,
    #[serde(default)]
    pub mistral_vibe: MistralVibeConfig,
}

impl HarnessConfig {
    /// The one place that maps a harness name to its config section; a new harness adds a
    /// profile (`harness::PROFILES`) and an arm here.
    fn entry(&self, harness: &str) -> Option<HarnessEntry<'_>> {
        match harness {
            CLAUDE_CODE_HARNESS => Some(HarnessEntry {
                image: &self.claude_code.image,
                adapter_command: &self.claude_code.adapter_command,
                env: &self.claude_code.env,
                settings_json: Some(&self.claude_code.settings_json),
            }),
            OPENCODE_HARNESS => Some(HarnessEntry {
                image: &self.opencode.image,
                adapter_command: &self.opencode.adapter_command,
                env: &self.opencode.env,
                settings_json: None,
            }),
            MISTRAL_VIBE_HARNESS => Some(HarnessEntry {
                image: &self.mistral_vibe.image,
                adapter_command: &self.mistral_vibe.adapter_command,
                env: &self.mistral_vibe.env,
                settings_json: None,
            }),
            _ => None,
        }
    }

    /// Command that starts the adapter of `harness` unless the project sets its own; `None` for
    /// an unknown harness.
    pub fn adapter_command(&self, harness: &str) -> Option<&[String]> {
        self.entry(harness).map(|e| e.adapter_command)
    }

    /// Non-secret environment configured for `harness`; `None` for an unknown harness.
    pub fn env(&self, harness: &str) -> Option<&BTreeMap<String, String>> {
        self.entry(harness).map(|e| e.env)
    }

    /// The configured settings file content of `harness`; `None` when it has none or is
    /// unknown.
    pub fn settings_json(&self, harness: &str) -> Option<&str> {
        self.entry(harness)?.settings_json
    }

    /// Harness name to image, handed to the sandbox provider. A blank image counts as not
    /// configured and is left out.
    pub fn images(&self) -> BTreeMap<String, String> {
        crate::harness::PROFILES
            .iter()
            .filter_map(|profile| Some((profile.name, self.entry(profile.name)?.image.trim())))
            .filter(|(_, image)| !image.is_empty())
            .map(|(name, image)| (name.to_string(), image.to_string()))
            .collect()
    }
}

/// The configured defaults of one harness, borrowed from [`HarnessConfig`].
struct HarnessEntry<'a> {
    image: &'a str,
    adapter_command: &'a [String],
    env: &'a BTreeMap<String, String>,
    settings_json: Option<&'a str>,
}

/// Defaults for the `claude-code` harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaudeCodeConfig {
    /// Image holding the harness (adapter, Node.js, CLI); the control plane mounts it read-only
    /// at `/opt/harness/claude-code` in the sandbox of every run whose project has no adapter
    /// command of its own.
    #[serde(default = "default_claude_code_image")]
    pub image: String,
    /// Command that starts the adapter, unless the project sets its own.
    #[serde(default = "default_adapter_command")]
    pub adapter_command: Vec<String>,
    /// Non-secret environment, e.g. `DISABLE_AUTOUPDATER=1`.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Claude Code `settings.json` content.
    #[serde(default)]
    pub settings_json: String,
}

impl Default for ClaudeCodeConfig {
    fn default() -> Self {
        Self {
            image: default_claude_code_image(),
            adapter_command: default_adapter_command(),
            env: BTreeMap::new(),
            settings_json: String::new(),
        }
    }
}

/// Defaults for the `opencode` harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenCodeConfig {
    /// Image holding the harness (patched release binary and the musl runtime it needs); the control plane mounts it
    /// read-only at `/opt/harness/opencode` in the sandbox of every run whose project has no
    /// adapter command of its own.
    #[serde(default = "default_opencode_image")]
    pub image: String,
    /// Command that starts the adapter, unless the project sets its own.
    #[serde(default = "default_opencode_adapter_command")]
    pub adapter_command: Vec<String>,
    /// Non-secret environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Default for OpenCodeConfig {
    fn default() -> Self {
        Self {
            image: default_opencode_image(),
            adapter_command: default_opencode_adapter_command(),
            env: BTreeMap::new(),
        }
    }
}

/// Defaults for the `mistral-vibe` harness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MistralVibeConfig {
    /// Image holding the harness (the Vibe prefix with its own Python and C runtime); the control
    /// plane mounts it read-only at `/opt/harness/mistral-vibe` in the sandbox of every run whose
    /// project has no adapter command of its own.
    #[serde(default = "default_mistral_vibe_image")]
    pub image: String,
    /// Command that starts the adapter, unless the project sets its own.
    #[serde(default = "default_mistral_vibe_adapter_command")]
    pub adapter_command: Vec<String>,
    /// Non-secret environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Default for MistralVibeConfig {
    fn default() -> Self {
        Self {
            image: default_mistral_vibe_image(),
            adapter_command: default_mistral_vibe_adapter_command(),
            env: BTreeMap::new(),
        }
    }
}

/// Run budgets and timeouts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunsConfig {
    /// Hard limit handed to the runtime in `Assign.budgets`.
    #[serde(default = "default_max_wall_clock")]
    pub max_wall_clock_seconds: u64,
    /// Time from run creation until the runtime must have opened its stream.
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_seconds: u64,
    /// Extra time after the wall-clock budget before `Cancel`, and again before teardown.
    #[serde(default = "default_cancel_grace")]
    pub cancel_grace_seconds: u64,
    /// How long a run stays up after a normal turn end before the control plane releases it.
    /// `0` releases right after the turn.
    #[serde(default = "default_keep_alive")]
    pub keep_alive_seconds: u64,
    /// The same for runs of chats, which wait for a human. `0` releases right after the turn.
    /// Required: the chart owns the value (`runs.chatKeepAliveSeconds` of `values.yaml`).
    pub chat_keep_alive_seconds: u64,
    /// Runs that may be non-terminal at the same time, across all replicas. Further due tasks
    /// wait in their status until a slot frees.
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent: u32,
    /// Runs of chats that may be non-terminal at the same time, across all replicas. Chat runs
    /// don't count against `max_concurrent`.
    #[serde(default = "default_max_concurrent_chats")]
    pub max_concurrent_chats: u32,
    /// Consecutive automatic resumes after `sandbox_lost`, `connect_timeout` or
    /// `provisioning_failed` before the task becomes `failed`.
    #[serde(default = "default_max_auto_resumes")]
    pub max_auto_resumes: u32,
}

impl Default for RunsConfig {
    fn default() -> Self {
        Self {
            max_wall_clock_seconds: default_max_wall_clock(),
            connect_timeout_seconds: default_connect_timeout(),
            cancel_grace_seconds: default_cancel_grace(),
            keep_alive_seconds: default_keep_alive(),
            // Programmatic use and tests only: a configuration file has to set it.
            chat_keep_alive_seconds: 0,
            max_concurrent: default_max_concurrent(),
            max_concurrent_chats: default_max_concurrent_chats(),
            max_auto_resumes: default_max_auto_resumes(),
        }
    }
}

/// Longest `scheduling.tickMillis`: a due task would wait a minute to start.
pub const MAX_TICK_MILLIS: u64 = 60_000;
/// Longest `scheduling.resumeBackoffSeconds`.
pub const MAX_RESUME_BACKOFF_SECONDS: u64 = 3600;
/// Longest `scheduling.forgeRetryBaseSeconds`: the cap of the retry delay (10 minutes), which stays
/// fixed.
pub const MAX_FORGE_RETRY_BASE_SECONDS: u64 = 600;

/// The waits after which the control plane acts on its own, for test clusters that trade CPU for
/// speed. The defaults are the values of a production instance. Timeouts (handshakes, keepalives,
/// the wall-clock budget) are not part of it: shortening them changes failure behavior, not speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulingConfig {
    /// How often the scheduler looks for due tasks and ends timed-out runs. It also paces the
    /// check for lost sandboxes after a start and the outbox dispatcher's poll.
    #[serde(default = "default_tick_millis")]
    pub tick_millis: u64,
    /// Base of the automatic resume after an infrastructure failure (times the attempt number) and
    /// the wait after a capacity rejection.
    #[serde(default = "default_resume_backoff_seconds")]
    pub resume_backoff_seconds: u64,
    /// First retry delay of the pull request actions (it doubles up to 10 minutes).
    #[serde(default = "default_forge_retry_base_seconds")]
    pub forge_retry_base_seconds: u64,
}

impl Default for SchedulingConfig {
    fn default() -> Self {
        Self {
            tick_millis: default_tick_millis(),
            resume_backoff_seconds: default_resume_backoff_seconds(),
            forge_retry_base_seconds: default_forge_retry_base_seconds(),
        }
    }
}

impl SchedulingConfig {
    pub fn tick(&self) -> Duration {
        Duration::from_millis(self.tick_millis)
    }

    /// Clamped to the limit that `validate` enforces, so a value that skipped validation (the
    /// fields are public) cannot overflow.
    pub fn resume_backoff(&self) -> SignedDuration {
        let seconds = self.resume_backoff_seconds.min(MAX_RESUME_BACKOFF_SECONDS);
        // Cannot fail for the clamped value; the fallback is the longest wait, never "at once".
        SignedDuration::from_secs(i64::try_from(seconds).unwrap_or(i64::MAX))
    }

    pub fn forge_retry_base(&self) -> Duration {
        Duration::from_secs(self.forge_retry_base_seconds)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        for (option, value, max) in [
            ("tickMillis", self.tick_millis, MAX_TICK_MILLIS),
            (
                "resumeBackoffSeconds",
                self.resume_backoff_seconds,
                MAX_RESUME_BACKOFF_SECONDS,
            ),
            (
                "forgeRetryBaseSeconds",
                self.forge_retry_base_seconds,
                MAX_FORGE_RETRY_BASE_SECONDS,
            ),
        ] {
            if !(1..=max).contains(&value) {
                return Err(ConfigError::Invalid(format!(
                    "`scheduling.{option}` is {value}: it must be between 1 and {max}"
                )));
            }
        }
        Ok(())
    }
}

fn default_tick_millis() -> u64 {
    5000
}

fn default_resume_backoff_seconds() -> u64 {
    120
}

fn default_forge_retry_base_seconds() -> u64 {
    30
}

/// Limits of delegation in the task tree (spec `task-tree`, "Delegation limits").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TasksConfig {
    /// Most ancestors a task created by an agent may have.
    #[serde(default = "default_tasks_max_depth")]
    pub max_depth: u32,
    /// Open subtasks a task may have at once.
    #[serde(default = "default_tasks_max_open_subtasks")]
    pub max_open_subtasks: u32,
}

impl Default for TasksConfig {
    fn default() -> Self {
        Self {
            max_depth: default_tasks_max_depth(),
            max_open_subtasks: default_tasks_max_open_subtasks(),
        }
    }
}

impl TasksConfig {
    fn validate(self) -> Result<(), ConfigError> {
        for (option, value) in [
            ("maxDepth", self.max_depth),
            ("maxOpenSubtasks", self.max_open_subtasks),
        ] {
            if value == 0 {
                return Err(ConfigError::Invalid(format!(
                    "`tasks.{option}` must be at least 1: with 0 no agent can create a task"
                )));
            }
        }
        Ok(())
    }
}

fn default_tasks_max_depth() -> u32 {
    5
}

fn default_tasks_max_open_subtasks() -> u32 {
    10
}

/// Automatic deletion of closed tasks and archived chats (spec `task-retention`). Off by
/// default; a project can override the period or opt out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskRetentionConfig {
    /// Days after their closed time that tasks are deleted automatically; 0 turns automatic
    /// deletion off. The effective period and the due date of a task are
    /// [`crate::task_retention`].
    #[serde(default)]
    pub delete_after_days: u32,
}

/// Limits of task artifacts (spec `task-artifacts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactsConfig {
    /// Largest text artifact in bytes.
    #[serde(default = "default_artifact_max_text_bytes")]
    pub max_text_bytes: u64,
    /// Largest image artifact in bytes.
    #[serde(default = "default_artifact_max_image_bytes")]
    pub max_image_bytes: u64,
    /// Artifacts per task.
    #[serde(default = "default_artifact_max_per_task")]
    pub max_per_task: u32,
}

impl Default for ArtifactsConfig {
    fn default() -> Self {
        Self {
            max_text_bytes: default_artifact_max_text_bytes(),
            max_image_bytes: default_artifact_max_image_bytes(),
            max_per_task: default_artifact_max_per_task(),
        }
    }
}

impl ArtifactsConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        let max = crate::artifacts::MAX_ARTIFACT_BYTES;
        for (option, bytes) in [
            ("maxTextBytes", self.max_text_bytes),
            ("maxImageBytes", self.max_image_bytes),
        ] {
            if !(1..=max).contains(&bytes) {
                return Err(ConfigError::Invalid(format!(
                    "`artifacts.{option}` is {bytes}: it must be between 1 and {max} (8 MiB, the most the runtime sends)"
                )));
            }
        }
        if self.max_per_task == 0 {
            return Err(ConfigError::Invalid(
                "`artifacts.maxPerTask` must be at least 1: with 0 no artifact can be written"
                    .into(),
            ));
        }
        Ok(())
    }
}

fn default_artifact_max_text_bytes() -> u64 {
    1024 * 1024
}

fn default_artifact_max_image_bytes() -> u64 {
    3_932_160
}

fn default_artifact_max_per_task() -> u32 {
    50
}

/// Retention of task volumes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VolumesConfig {
    /// The volume of a `completed` or `cancelled` task is deleted this long after its last run.
    #[serde(default = "default_retain_after_close")]
    pub retain_after_close_seconds: u64,
    /// The volume of any task is deleted this long after its last run.
    #[serde(default = "default_idle_ttl")]
    pub idle_ttl_seconds: u64,
}

impl Default for VolumesConfig {
    fn default() -> Self {
        Self {
            retain_after_close_seconds: default_retain_after_close(),
            idle_ttl_seconds: default_idle_ttl(),
        }
    }
}

/// Instance-wide network settings for upstream servers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkConfig {
    /// Allow `http://` upstream URLs: forge plugin calls, the gateway's Git proxy, the model
    /// provider upstreams of the inference endpoint and the project form. Off, only `https://`
    /// is accepted. The credentials then travel unencrypted, so use it for throwaway clusters
    /// only.
    #[serde(default)]
    pub allow_plain_http: bool,
}

/// Web UI settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebConfig {
    /// Show transcript content blocks marked `hidden` (instructions for the agent), for
    /// debugging prompts. Read at startup.
    #[serde(default)]
    pub show_hidden_blocks: bool,
    /// Themes of highlighted code blocks per color scheme. Read at startup.
    #[serde(default)]
    pub code_theme: CodeThemes,
}

/// Names of bundled syntect themes (`web.codeTheme`). The control plane checks them at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeThemes {
    /// Theme in the light UI theme.
    #[serde(default = "default_light_code_theme")]
    pub light: String,
    /// Theme in the dark UI theme.
    #[serde(default = "default_dark_code_theme")]
    pub dark: String,
}

impl Default for CodeThemes {
    fn default() -> Self {
        Self {
            light: default_light_code_theme(),
            dark: default_dark_code_theme(),
        }
    }
}

fn default_light_code_theme() -> String {
    "InspiredGitHub".into()
}

fn default_dark_code_theme() -> String {
    "base16-ocean.dark".into()
}

/// One integration plugin: its component, per-call limits and free-form settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginConfig {
    /// Path of the compiled component.
    pub path: PathBuf,
    /// Upper bound of a single plugin call, retries excluded.
    #[serde(default = "default_plugin_call_timeout")]
    pub call_timeout_seconds: u64,
    /// Linear memory limit of a plugin instance.
    #[serde(default = "default_plugin_memory_mib")]
    pub memory_mib: u64,
    /// Non-secret settings the plugin reads through `wasi:config/store`. The host does not
    /// interpret them; the plugin documents its keys. `base-url` is set by the host and wins.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    /// Forge hosts this plugin serves. Empty marks the default plugin.
    #[serde(default)]
    pub hosts: Vec<HostRoute>,
    /// How the host sends the forge credential.
    #[serde(default)]
    pub auth_scheme: AuthSchemeSetting,
    /// Hosts the plugin may also reach over HTTPS, without the forge credential: a host name,
    /// `*.suffix` for every subdomain (not the suffix itself) or `prefix*.suffix` for one label
    /// starting with `prefix`. For storage hosts a forge redirects to, e.g. GitHub's job logs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_hosts: Vec<String>,
    /// Secret reference of the webhook secret, read at startup. Unset: no webhook endpoint
    /// for the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_secret: Option<WebhookSecretConfig>,
    /// Route the plugin's webhooks through the webhook receiver. Default `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub webhook_receiver: bool,
}

/// Where a plugin's webhook secret lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebhookSecretConfig {
    /// Secret reference of the webhook secret, for example `k8s://df-webhook-forgejo/secret`.
    #[serde(rename = "ref")]
    pub reference: SecretRef,
    /// Create the value with a random one when it does not exist. Default `false`.
    #[serde(default)]
    pub generate: bool,
}

impl PluginConfig {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            call_timeout_seconds: default_plugin_call_timeout(),
            memory_mib: default_plugin_memory_mib(),
            settings: BTreeMap::new(),
            hosts: Vec::new(),
            auth_scheme: AuthSchemeSetting::default(),
            extra_hosts: Vec::new(),
            webhook_secret: None,
            webhook_receiver: false,
        }
    }
}

/// A `hosts` entry of a plugin: a plain host (`ghe.example.org`) or `{host, apiUrl}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HostRoute {
    /// Host only; the API URL defaults to `https://<host>`.
    Host(String),
    /// Host with an explicit API URL.
    WithApiUrl(HostWithApiUrl),
}

/// The `{host, apiUrl}` form of a `hosts` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostWithApiUrl {
    /// `name[:port]` of the forge.
    pub host: String,
    /// Base URL of the forge API.
    pub api_url: String,
}

/// Authorization scheme of the forge credential header.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthScheme {
    /// `Authorization: token <credential>`.
    #[default]
    Token,
    /// `Authorization: Bearer <credential>`.
    Bearer,
}

/// `authScheme` as configured. An unknown value is kept and rejected when the routing table is
/// built, so the error can name the plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AuthSchemeSetting {
    Known(AuthScheme),
    Unknown(String),
}

impl Default for AuthSchemeSetting {
    fn default() -> Self {
        Self::Known(AuthScheme::default())
    }
}

impl From<AuthScheme> for AuthSchemeSetting {
    fn from(scheme: AuthScheme) -> Self {
        Self::Known(scheme)
    }
}

/// Reads a secret from a file, trimming a single trailing `\r\n` or `\n`.
pub fn read_secret_file(path: &Path) -> Result<SecretString, ConfigError> {
    let raw = fs::read_to_string(path).map_err(|source| ConfigError::SecretFile {
        path: path.to_path_buf(),
        source,
    })?;
    let trimmed = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(&raw);
    Ok(SecretString::from(trimmed.to_owned()))
}

fn default_git_username() -> String {
    "dark-factory".to_string()
}

/// The adapter version is the tag of the harness image (`deploy/images/claude-harness`).
fn default_claude_code_image() -> String {
    "ghcr.io/prskr/dark-factory/claude-harness:0.118.1".to_string()
}

fn default_adapter_command() -> Vec<String> {
    vec![
        "/opt/harness/claude-code/bin/node".to_string(),
        "/opt/harness/claude-code/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js"
            .to_string(),
    ]
}

/// The `OpenCode` version is the tag of the harness image (`deploy/images/opencode-harness`).
fn default_opencode_image() -> String {
    "ghcr.io/prskr/dark-factory/opencode-harness:2.5.1".to_string()
}

fn default_opencode_adapter_command() -> Vec<String> {
    vec![
        "/opt/harness/opencode/bin/opencode".to_string(),
        "acp".to_string(),
    ]
}

/// The Vibe version is the tag of the harness image (`deploy/images/mistral-vibe-harness`).
fn default_mistral_vibe_image() -> String {
    "ghcr.io/prskr/dark-factory/mistral-vibe-harness:3.2.9".to_string()
}

fn default_mistral_vibe_adapter_command() -> Vec<String> {
    vec!["/opt/harness/mistral-vibe/bin/vibe-acp".to_string()]
}

fn default_plugin_call_timeout() -> u64 {
    30
}

fn default_plugin_memory_mib() -> u64 {
    64
}

fn default_max_wall_clock() -> u64 {
    2 * 60 * 60
}

fn default_connect_timeout() -> u64 {
    10 * 60
}

fn default_cancel_grace() -> u64 {
    5 * 60
}

fn default_keep_alive() -> u64 {
    10 * 60
}

fn default_retain_after_close() -> u64 {
    7 * 24 * 60 * 60
}

fn default_idle_ttl() -> u64 {
    30 * 24 * 60 * 60
}

fn default_max_concurrent() -> u32 {
    4
}

fn default_max_concurrent_chats() -> u32 {
    2
}

fn default_max_auto_resumes() -> u32 {
    3
}

fn default_instance_name() -> String {
    "dark-factory".to_string()
}

fn default_db_port() -> u16 {
    5432
}

fn default_db_schema() -> String {
    "dark_factory".to_string()
}

fn default_max_connections() -> u32 {
    10
}

fn default_app_role() -> String {
    "dark_factory_app".to_string()
}

fn default_roles_claim() -> String {
    "roles".to_string()
}

fn default_http_port() -> u16 {
    8080
}

fn default_health_port() -> u16 {
    8081
}

fn default_agent_port() -> u16 {
    9443
}

fn default_internal_grpc_port() -> u16 {
    9444
}

fn default_proxy_port() -> u16 {
    3128
}

fn default_git_port() -> u16 {
    8443
}

fn default_mirror_dir() -> PathBuf {
    PathBuf::from("/var/lib/dark-factory/git-mirrors")
}

fn default_max_push_size_bytes() -> u64 {
    268_435_456
}

fn default_flow_buffer_size() -> usize {
    10_000
}

fn default_flow_buffer_max_age_seconds() -> u64 {
    3600
}

fn default_hold_seconds() -> u64 {
    60
}

fn default_sandbox_namespace() -> String {
    "dark-factory-sandboxes".to_string()
}

fn default_instance_namespace() -> String {
    "dark-factory".to_string()
}

#[cfg(test)]
mod tests;
