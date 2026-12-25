//! The `webhookReceiver` section and the plugins' opt-in to it (`webhook-receiver` design D2).

use std::path::{Path, PathBuf};

use jiff::SignedDuration;
use serde::{Deserialize, Serialize};

use super::{ConfigError, InstanceConfig, deserialize_public_url, serialize_public_url};
use crate::secret_ref::SecretRef;

/// The link to the webhook receiver. Without the section there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebhookReceiverConfig {
    /// The receiver's gRPC endpoint, `https://host:port`, which the leader dials.
    #[serde(
        deserialize_with = "deserialize_address",
        serialize_with = "serialize_address"
    )]
    pub address: url::Url,
    /// The receiver ID, the audience of the control plane's token.
    pub id: String,
    /// The public base URL of the receiver's webhook port, shown on the project webhook page.
    #[serde(
        default,
        deserialize_with = "deserialize_public_url",
        serialize_with = "serialize_public_url"
    )]
    pub public_url: Option<url::Url>,
    /// Lifetime of a delivery record; at least the receiver's `retention.maxAge`.
    #[serde(default = "default_retention")]
    pub retention: SignedDuration,
    /// An existing signing key; absent: generated in the default secret store.
    #[serde(default)]
    pub signing_key: Option<SigningKeyReference>,
    #[serde(default)]
    pub tls: Option<ReceiverTls>,
}

impl WebhookReceiverConfig {
    /// The CA bundle of the receiver's certificate; `None`: the system's trusted CAs.
    pub fn tls_ca(&self) -> Option<&Path> {
        self.tls.as_ref()?.ca.as_deref()
    }
}

/// `webhookReceiver.signingKey`: a key the operator manages. It is only read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SigningKeyReference {
    #[serde(rename = "ref")]
    pub reference: SecretRef,
}

/// `webhookReceiver.tls`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiverTls {
    #[serde(default)]
    pub ca: Option<PathBuf>,
}

fn deserialize_address<'de, D>(deserializer: D) -> Result<url::Url, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    url::Url::parse(&raw).map_err(|e| {
        serde::de::Error::custom(format!("`webhookReceiver.address` is not a URL: {e}"))
    })
}

fn serialize_address<S>(url: &url::Url, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(url.as_str())
}

fn default_retention() -> SignedDuration {
    SignedDuration::from_hours(168)
}

/// Checks the section and every plugin that opts in. The `webhooks` export of those plugins is
/// checked at startup, once they are loaded.
pub(super) fn validate(cfg: &InstanceConfig) -> Result<(), ConfigError> {
    let invalid = |message: String| Err(ConfigError::Invalid(message));
    if let Some(receiver) = &cfg.webhook_receiver {
        if receiver.address.scheme() != "https" {
            return invalid("`webhookReceiver.address` must be an `https://` URL".into());
        }
        if receiver.id.is_empty() {
            return invalid("`webhookReceiver.id` is empty".into());
        }
        if !receiver.retention.is_positive() {
            return invalid("`webhookReceiver.retention` must be positive".into());
        }
    }
    for (name, plugin) in &cfg.plugins {
        if !plugin.webhook_receiver {
            continue;
        }
        let missing = if cfg.webhook_receiver.is_none() {
            "webhookReceiver.address".to_string()
        } else if plugin.webhook_secret.is_none() {
            format!("plugins.{name}.webhookSecret")
        } else {
            continue;
        };
        return invalid(format!(
            "`plugins.{name}.webhookReceiver` needs `{missing}`, which is not set"
        ));
    }
    Ok(())
}
