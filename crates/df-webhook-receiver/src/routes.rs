//! The routes the control plane pushed: per plugin its signature scheme and secret. The names
//! and schemes are kept in `<data>/routes.json` across restarts, the secrets only in memory.

use std::collections::HashMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use df_proto::webhook::v1::{CredentialFormat, Route as WireRoute, signature_scheme};
use serde::{Deserialize, Serialize};

/// The WIT export `webhooks.signature-scheme`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scheme", rename_all = "kebab-case")]
pub(crate) enum Scheme {
    HmacSha256 { header: String, prefix: String },
    StaticCredential { header: String, format: Format },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    Basic,
    Raw,
}

impl From<Format> for CredentialFormat {
    fn from(format: Format) -> Self {
        match format {
            Format::Basic => CredentialFormat::Basic,
            Format::Raw => CredentialFormat::Raw,
        }
    }
}

/// One route. No `Debug`: the secret must not reach a log.
pub(crate) struct Route {
    pub(crate) scheme: Scheme,
    /// `None` after a restart, until the control plane pushes the routes again.
    pub(crate) secret: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Known {
    plugin: String,
    #[serde(flatten)]
    scheme: Scheme,
}

pub(crate) struct Routes {
    file: PathBuf,
    table: HashMap<String, Route>,
}

impl Routes {
    /// The routes of `<data>/routes.json`, without secrets. A file that does not parse is
    /// ignored (and logged): the next push replaces it.
    pub(crate) fn load(data: &Path) -> io::Result<Self> {
        let file = data.join("routes.json");
        let known: Vec<Known> = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!(%error, "route list not readable, waiting for the control plane");
                Vec::new()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
        };
        let table = known
            .into_iter()
            .map(|known| {
                let route = Route {
                    scheme: known.scheme,
                    secret: None,
                };
                (known.plugin, route)
            })
            .collect();
        Ok(Self { file, table })
    }

    pub(crate) fn get(&self, plugin: &str) -> Option<&Route> {
        self.table.get(plugin)
    }

    /// Replaces the table and writes the names and schemes. A route without a secret or with a
    /// scheme this version does not know is left out.
    pub(crate) fn replace(&mut self, routes: Vec<WireRoute>) -> io::Result<()> {
        self.table = routes.into_iter().filter_map(parse).collect();
        let mut known: Vec<Known> = self
            .table
            .iter()
            .map(|(plugin, route)| Known {
                plugin: plugin.clone(),
                scheme: route.scheme.clone(),
            })
            .collect();
        known.sort_by(|a, b| a.plugin.cmp(&b.plugin));
        let tmp = self.file.with_extension("json.tmp");
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&serde_json::to_vec(&known)?)?;
        file.sync_all()?;
        std::fs::rename(&tmp, &self.file)
    }
}

fn parse(route: WireRoute) -> Option<(String, Route)> {
    let scheme = match route.scheme.and_then(|s| s.scheme) {
        Some(signature_scheme::Scheme::HmacSha256(hmac)) => Some(Scheme::HmacSha256 {
            header: hmac.header,
            prefix: hmac.prefix,
        }),
        Some(signature_scheme::Scheme::StaticCredential(credential)) => {
            let format = match credential.format() {
                CredentialFormat::Basic => Some(Format::Basic),
                CredentialFormat::Raw => Some(Format::Raw),
                CredentialFormat::Unspecified => None,
            };
            format.map(|format| Scheme::StaticCredential {
                header: credential.header,
                format,
            })
        }
        None => None,
    };
    // An empty HMAC key would let anyone sign.
    let Some(scheme) = scheme.filter(|_| !route.secret.is_empty()) else {
        tracing::warn!(plugin = %route.plugin, "route without a usable scheme or secret");
        return None;
    };
    let secret = Some(route.secret);
    Some((route.plugin, Route { scheme, secret }))
}
