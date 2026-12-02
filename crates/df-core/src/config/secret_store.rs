//! The `secretStore` section: secret store plugins, the read cache and the default secret store
//! for generated secrets (ADR-0067).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::ConfigError;
use crate::secret_ref::SecretRef;
use crate::secret_router::KUBERNETES_SCHEME;
use crate::secret_stores::GeneratedSecrets;

/// Longest `secretStore.cacheTtlSeconds`.
pub const MAX_CACHE_TTL_SECONDS: u32 = 300;

/// Longest `secretStore.plugins.<name>.callTimeoutSeconds`.
const MAX_CALL_TIMEOUT_SECONDS: u64 = 300;

/// The setting every secret store plugin needs: where its backend is.
pub const BASE_URL_SETTING: &str = "base-url";

/// Secret store plugins by name, the read cache and where generated secrets go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretStoreConfig {
    /// How long a successful read is kept; `0` turns the cache off.
    #[serde(default = "default_cache_ttl")]
    pub cache_ttl_seconds: u32,
    /// Where generated secrets go. Unset: the Kubernetes store with its fixed names. Set: a
    /// reference prefix without a field, at most 512 bytes, whose scheme a plugin serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_prefix: Option<SecretRef>,
    /// Secret store plugins by name (log tag, Helm volume name).
    #[serde(default)]
    pub plugins: BTreeMap<String, SecretStorePluginConfig>,
}

impl Default for SecretStoreConfig {
    fn default() -> Self {
        Self {
            cache_ttl_seconds: default_cache_ttl(),
            generated_prefix: None,
            plugins: BTreeMap::new(),
        }
    }
}

impl SecretStoreConfig {
    /// Checks the section; errors name the key. `allow_plain_http` is `network.allowPlainHttp`.
    pub(super) fn validate(&self, allow_plain_http: bool) -> Result<(), ConfigError> {
        if self.cache_ttl_seconds > MAX_CACHE_TTL_SECONDS {
            return Err(invalid(format!(
                "`secretStore.cacheTtlSeconds` is {}: it must be between 0 and {MAX_CACHE_TTL_SECONDS}",
                self.cache_ttl_seconds
            )));
        }
        let mut by_scheme: BTreeMap<&str, &str> = BTreeMap::new();
        for (name, plugin) in &self.plugins {
            plugin.validate(name, allow_plain_http)?;
            if let Some(other) = by_scheme.insert(&plugin.scheme, name) {
                return Err(invalid(format!(
                    "scheme `{}` is served by plugins `{other}` and `{name}` (`secretStore.plugins.{name}.scheme`)",
                    plugin.scheme
                )));
            }
        }
        if let Some(prefix) = &self.generated_prefix {
            GeneratedSecrets::with_prefix(prefix)
                .map_err(|e| invalid(format!("`secretStore.generatedPrefix`: {e}")))?;
            if !by_scheme.contains_key(prefix.scheme()) {
                return Err(invalid(format!(
                    "`secretStore.generatedPrefix` uses the scheme `{}`, which no plugin of `secretStore.plugins` serves",
                    prefix.scheme()
                )));
            }
        }
        Ok(())
    }
}

/// One secret store plugin: its component, the scheme it serves and its login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretStorePluginConfig {
    /// Path of the compiled component.
    pub path: PathBuf,
    /// The scheme of the references this plugin serves, for example `bao`. Not `k8s`; unique.
    pub scheme: String,
    /// Settings the plugin reads through `wasi:config/store`; must contain `base-url`.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    /// A directory whose files are settings too (a mounted Secret): file name, content. Read on
    /// every call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_dir: Option<PathBuf>,
    /// Setting name to file; wins over `settingsDir`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub setting_files: BTreeMap<String, PathBuf>,
    /// Further HTTPS hosts the plugin may reach (`host` or `*.suffix`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_hosts: Vec<String>,
    /// Upper bound of one call, retries excluded.
    #[serde(default = "default_call_timeout")]
    pub call_timeout_seconds: u64,
    /// Linear memory limit of an instance.
    #[serde(default = "default_memory_mib")]
    pub memory_mib: u64,
}

impl SecretStorePluginConfig {
    fn validate(&self, name: &str, allow_plain_http: bool) -> Result<(), ConfigError> {
        let key = format!("secretStore.plugins.{name}");
        let scheme_ok = SecretRef::parse(&format!("{}://x", self.scheme))
            .is_ok_and(|r| r.scheme() == self.scheme);
        if !scheme_ok {
            return Err(invalid(format!(
                "`{key}.scheme` is not a valid scheme: 1 to 32 characters of a-z, 0-9 and -, starting with a letter"
            )));
        }
        if self.scheme == KUBERNETES_SCHEME {
            return Err(invalid(format!(
                "`{key}.scheme` must not be `{KUBERNETES_SCHEME}`: the built-in Kubernetes secret store serves it"
            )));
        }
        if !(1..=MAX_CALL_TIMEOUT_SECONDS).contains(&self.call_timeout_seconds) {
            return Err(invalid(format!(
                "`{key}.callTimeoutSeconds` is {}: it must be between 1 and {MAX_CALL_TIMEOUT_SECONDS}",
                self.call_timeout_seconds
            )));
        }
        self.validate_base_url(&key, allow_plain_http)
    }

    fn validate_base_url(&self, key: &str, allow_plain_http: bool) -> Result<(), ConfigError> {
        let setting = format!("`{key}.settings.{BASE_URL_SETTING}`");
        let raw = self
            .settings
            .get(BASE_URL_SETTING)
            .ok_or_else(|| invalid(format!("{setting} is missing")))?;
        let url = url::Url::parse(raw)
            .map_err(|_not_a_url| invalid(format!("{setting} is not a URL")))?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid(format!(
                "{setting} must not have userinfo, a query or a fragment"
            )));
        }
        let host = url.host_str().unwrap_or_default();
        match url.scheme() {
            "https" if !host.is_empty() => Ok(()),
            "http"
                if !host.is_empty() && (allow_plain_http || is_cluster_internal_service(host)) =>
            {
                Ok(())
            }
            "http" => Err(invalid(format!(
                "{setting} must be `https://`: plain `http://` is only accepted for a cluster-internal service (`<name>.<namespace>.svc`) or with `network.allowPlainHttp`"
            ))),
            _ => Err(invalid(format!("{setting} must be an `https://` URL"))),
        }
    }
}

fn default_cache_ttl() -> u32 {
    30
}

fn default_call_timeout() -> u64 {
    30
}

fn default_memory_mib() -> u64 {
    64
}

/// Whether `host` is a cluster-internal service name: at least three labels, the third `svc`
/// (`openbao.openbao.svc`, `openbao.openbao.svc.cluster.local`).
fn is_cluster_internal_service(host: &str) -> bool {
    host.split('.').nth(2) == Some("svc")
}

fn invalid(message: String) -> ConfigError {
    ConfigError::Invalid(message)
}

#[cfg(test)]
mod tests;
