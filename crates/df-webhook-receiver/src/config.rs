//! The receiver's configuration: one TOML file with `camelCase` keys, overridden by
//! `DF_WEBHOOK_RECEIVER__<SECTION>__<KEY>` variables.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use ipnet::IpNet;
use serde::Deserialize;
use toml::{Table, Value};

/// Prefix of the variables that override the file.
pub const ENV_PREFIX: &str = "DF_WEBHOOK_RECEIVER__";

const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";

#[derive(Debug, thiserror::Error)]
#[error("invalid configuration: {0}")]
pub struct ConfigError(String);

/// Where the certificate of a port comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tls {
    Files { cert: PathBuf, key: PathBuf },
    Acme,
}

#[derive(Debug, Clone)]
pub struct Port {
    pub listen: SocketAddr,
    /// `None`: plain (the webhook port only).
    pub tls: Option<Tls>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Auth {
    /// The receiver ID, the audience of the control plane's token.
    pub id: String,
    /// PEM `PUBLIC KEY`s; a list so that the key can rotate.
    pub public_keys: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Retention {
    pub max_age: jiff::SignedDuration,
    pub max_bytes: u64,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            max_age: jiff::SignedDuration::from_hours(168),
            max_bytes: 1 << 30,
        }
    }
}

impl Retention {
    pub fn max_age(&self) -> Duration {
        self.max_age.unsigned_abs()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Delivery {
    pub in_flight: usize,
}

impl Default for Delivery {
    fn default() -> Self {
        Self { in_flight: 8 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct RateLimit {
    pub per_minute: u32,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self { per_minute: 600 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Acme {
    /// The host names of the certificate.
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default = "lets_encrypt")]
    pub directory: String,
    /// E-mail address for the ACME account.
    pub contact: Option<String>,
    /// PEM CA of a private ACME server.
    pub ca: Option<PathBuf>,
}

fn lets_encrypt() -> String {
    LETS_ENCRYPT.to_owned()
}

#[derive(Debug, Clone)]
pub struct Config {
    pub data_dir: PathBuf,
    pub trusted_proxies: Vec<IpNet>,
    pub webhook: Port,
    pub grpc: Port,
    pub auth: Auth,
    pub retention: Retention,
    pub delivery: Delivery,
    pub rate_limit: RateLimit,
    pub acme: Option<Acme>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct File {
    data_dir: Option<PathBuf>,
    #[serde(default)]
    trusted_proxies: Vec<String>,
    #[serde(default)]
    webhook: FilePort,
    #[serde(default)]
    grpc: FilePort,
    auth: Auth,
    #[serde(default)]
    retention: Retention,
    #[serde(default)]
    delivery: Delivery,
    #[serde(default)]
    rate_limit: RateLimit,
    acme: Option<Acme>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FilePort {
    listen: Option<SocketAddr>,
    tls: Option<FileTls>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FileTls {
    cert_file: Option<PathBuf>,
    key_file: Option<PathBuf>,
    #[serde(default)]
    acme: bool,
}

impl FilePort {
    fn port(self, name: &str, default_port: u16) -> Result<Port, ConfigError> {
        let tls = match self.tls {
            None => None,
            Some(FileTls {
                cert_file: Some(cert),
                key_file: Some(key),
                acme: false,
            }) => Some(Tls::Files { cert, key }),
            Some(FileTls {
                cert_file: None,
                key_file: None,
                acme: true,
            }) => Some(Tls::Acme),
            Some(_) => {
                return Err(ConfigError(format!(
                    "{name}.tls needs either certFile and keyFile, or acme = true"
                )));
            }
        };
        let listen = self
            .listen
            .unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], default_port)));
        Ok(Port { listen, tls })
    }
}

impl Config {
    /// The configuration of the file content `toml`, overridden by the variables of `env` that
    /// start with [`ENV_PREFIX`].
    pub fn parse(
        toml: &str,
        env: impl IntoIterator<Item = (String, String)>,
    ) -> Result<Self, ConfigError> {
        let mut table: Table = toml.parse().map_err(|e: toml::de::Error| {
            // The message without the source line, which may hold a secret value.
            ConfigError(e.message().to_owned())
        })?;
        for (name, value) in env {
            if let Some(path) = name.strip_prefix(ENV_PREFIX) {
                set(&mut table, path, &value)
                    .ok_or_else(|| ConfigError(format!("{name} does not name a setting")))?;
            }
        }
        let file = File::deserialize(table).map_err(|e| ConfigError(e.to_string()))?;
        Self::checked(file)
    }

    fn checked(file: File) -> Result<Self, ConfigError> {
        let invalid = |message: &str| Err(ConfigError(message.to_owned()));
        let webhook = file.webhook.port("webhook", 8080)?;
        let grpc = file.grpc.port("grpc", 9443)?;
        if grpc.tls.is_none() {
            return invalid(
                "grpc.tls is missing: the gRPC port needs a certificate (certFile and keyFile, \
                 or acme = true)",
            );
        }
        let acme_used = [&webhook, &grpc].iter().any(|p| p.tls == Some(Tls::Acme));
        if acme_used {
            if file.acme.as_ref().is_none_or(|a| a.domains.is_empty()) {
                return invalid("acme.domains is missing");
            }
            // The TLS-ALPN-01 challenge is answered on the webhook port (public port 443).
            if webhook.tls != Some(Tls::Acme) {
                return invalid("webhook.tls.acme must be true when a port uses ACME");
            }
            if cfg!(not(feature = "acme")) {
                return invalid("acme = true, but this build has no ACME support");
            }
        }
        if file.auth.id.is_empty() {
            return invalid("auth.id is empty");
        }
        if file.auth.public_keys.is_empty() {
            return invalid("auth.publicKeys is empty");
        }
        if file.delivery.in_flight == 0 {
            return invalid("delivery.inFlight must be at least 1");
        }
        if file.rate_limit.per_minute == 0 {
            return invalid("rateLimit.perMinute must be at least 1");
        }
        if !file.retention.max_age.is_positive() {
            return invalid("retention.maxAge must be positive");
        }
        if file.retention.max_bytes == 0 {
            return invalid("retention.maxBytes must be at least 1");
        }
        let trusted_proxies = file
            .trusted_proxies
            .iter()
            .map(|proxy| {
                proxy
                    .parse::<IpNet>()
                    .ok()
                    .or_else(|| proxy.parse::<std::net::IpAddr>().ok().map(IpNet::from))
                    .ok_or_else(|| {
                        ConfigError(format!(
                            "trustedProxies: {proxy:?} is no address or network"
                        ))
                    })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            data_dir: file
                .data_dir
                .unwrap_or_else(|| PathBuf::from("/var/lib/df-webhook-receiver")),
            trusted_proxies,
            webhook,
            grpc,
            auth: file.auth,
            retention: file.retention,
            delivery: file.delivery,
            rate_limit: file.rate_limit,
            acme: file.acme,
        })
    }
}

/// Sets the key `path` (`RATE_LIMIT__PER_MINUTE`) to `value`: TOML syntax, else a string.
fn set(table: &mut Table, path: &str, value: &str) -> Option<()> {
    let (segment, rest) = match path.split_once("__") {
        Some((segment, rest)) => (segment, Some(rest)),
        None => (path, None),
    };
    let key = camel_case(segment);
    if let Some(rest) = rest {
        let section = table
            .entry(key)
            .or_insert_with(|| Value::Table(Table::new()));
        return set(section.as_table_mut()?, rest, value);
    }
    let parsed = format!("v = {value}")
        .parse::<Table>()
        .ok()
        .and_then(|mut t| t.remove("v"))
        .unwrap_or_else(|| Value::String(value.to_owned()));
    table.insert(key, parsed);
    Some(())
}

/// `PER_MINUTE` as `perMinute`.
fn camel_case(upper_snake: &str) -> String {
    let mut out = String::new();
    for (index, word) in upper_snake.split('_').enumerate() {
        let word = word.to_ascii_lowercase();
        let mut chars = word.chars();
        match chars.next() {
            Some(first) if index > 0 => {
                out.push(first.to_ascii_uppercase());
                out.extend(chars);
            }
            _ => out.push_str(&word),
        }
    }
    out
}

#[cfg(test)]
mod tests;
