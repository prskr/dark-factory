//! Secret store plugins (components exporting `darkfactory:secret-store/store`): the host adapter
//! that serves the references of one scheme through a plugin (ADR-0067).
//!
//! Every call runs in a fresh instance with the plugin's login settings read anew. The host never
//! logs values and never adds headers: the plugin logs in itself.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use df_core::config::{BASE_URL_SETTING, SecretStorePluginConfig};
use df_core::{SecretError, SecretRef, SecretStore};
use secrecy::{ExposeSecret, SecretString};
use wasmtime::Store;

use crate::host::{
    InstanceSpec, LoadError, PluginComponent, PluginEngine, RunFailure, SECRET_STORE_IMPORTS,
};
use crate::policy::HttpPolicy;
use crate::state::State;

mod bindings {
    wasmtime::component::bindgen!({
        path: "../../contract/wit/secret-store",
        world: "secret-store",
        exports: { default: async },
    });
}

use bindings::SecretStore as Plugin;
use bindings::SecretStorePre;
use bindings::exports::darkfactory::secret_store::store as wit;

/// The interface a secret store plugin exports.
const EXPORT: &str = "darkfactory:secret-store/store@0.1.0";

/// Retries of a call the plugin answered with `unavailable`, and the wait between them.
const MAX_RETRIES: usize = 3;
const RETRY_WAIT: Duration = Duration::from_secs(1);

/// Longest plugin text that reaches an error message.
const MAX_PLUGIN_TEXT_BYTES: usize = 512;

/// Largest setting file.
const MAX_SETTING_FILE_BYTES: usize = 64 * 1024;

/// One loaded secret store plugin serving the references of one scheme.
pub struct PluginSecretStore {
    name: String,
    scheme: String,
    component: PluginComponent,
    base_url: String,
    config: SecretStorePluginConfig,
}

impl PluginSecretStore {
    /// Reads and validates the component at `config.path`; logs "secret store plugin loaded".
    pub fn load(
        engine: &PluginEngine,
        name: &str,
        config: &SecretStorePluginConfig,
    ) -> Result<Self, LoadError> {
        let bytes = std::fs::read(&config.path).map_err(|source| LoadError::Read {
            path: config.path.display().to_string(),
            source,
        })?;
        Self::from_bytes(engine, name, &bytes, config)
    }

    /// Validates `bytes` (a binary or text component) as the secret store plugin `name`.
    pub fn from_bytes(
        engine: &PluginEngine,
        name: &str,
        bytes: &[u8],
        config: &SecretStorePluginConfig,
    ) -> Result<Self, LoadError> {
        let base_url = config
            .settings
            .get(BASE_URL_SETTING)
            .cloned()
            .ok_or_else(|| {
                LoadError::Invalid(format!("setting `{BASE_URL_SETTING}` is missing"))
            })?;
        // Fails here, not at the first call, when the URL has no host.
        HttpPolicy::for_base_url_without_credential(&base_url).map_err(LoadError::Invalid)?;

        let component = PluginComponent::parse(engine, bytes)?;
        let has_export = PluginComponent::exports(engine, &component)
            .iter()
            .any(|e| e == EXPORT);
        if !has_export {
            return Err(LoadError::Invalid(format!(
                "the component does not export `{EXPORT}`"
            )));
        }
        PluginComponent::check_imports(engine, &component, SECRET_STORE_IMPORTS)?;
        let component = PluginComponent::prepare(
            engine,
            name,
            &component,
            Duration::from_secs(config.call_timeout_seconds),
            usize::try_from(config.memory_mib << 20).unwrap_or(usize::MAX),
            |_linker| Ok(()),
        )?;
        SecretStorePre::new(component.pre().clone())
            .map_err(|e| LoadError::Invalid(format!("{e:#}")))?;
        tracing::info!(plugin = name, scheme = %config.scheme, "secret store plugin loaded");
        Ok(Self {
            name: name.to_owned(),
            scheme: config.scheme.clone(),
            component,
            base_url,
            config: config.clone(),
        })
    }

    /// The scheme of the references this plugin serves.
    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    fn backend(&self, r: &SecretRef, what: &str) -> SecretError {
        SecretError::Backend(format!(
            "secret store plugin `{}` for `{r}`: {what}",
            self.name
        ))
    }

    /// Runs `op` for `r`, retrying `unavailable`.
    async fn call(&self, r: &SecretRef, op: Op) -> Result<Option<String>, SecretError> {
        let mut retries = 0;
        loop {
            match self.attempt(r, op.clone()).await? {
                Ok(output) => return Ok(output),
                Err(wit::Error::Unavailable(_)) if retries < MAX_RETRIES => {
                    retries += 1;
                    tracing::warn!(plugin = %self.name, retries, "retrying secret store call");
                    tokio::time::sleep(RETRY_WAIT).await;
                }
                Err(error) => return Err(self.map_error(r, error)),
            }
        }
    }

    /// One call in a fresh instance. The outer error is the host's, the inner one the plugin's.
    async fn attempt(
        &self,
        r: &SecretRef,
        op: Op,
    ) -> Result<Result<Option<String>, wit::Error>, SecretError> {
        let settings = read_settings(&self.name, &self.config)
            .await
            .map_err(|what| self.backend(r, &what))?;
        let policy = HttpPolicy::for_base_url_without_credential(&self.base_url)
            .map_err(|what| self.backend(r, &what))?
            .with_extra_hosts(&self.config.extra_hosts);
        let spec = InstanceSpec {
            policy: Some(policy),
            settings,
            webhook: None,
        };
        self.component
            .run(
                spec,
                |store, instance| Plugin::new(store, instance),
                move |plugin, store| Box::pin(op.invoke(plugin, store)),
            )
            .await
            .map_err(|RunFailure(what)| self.backend(r, &clean(&what)))
    }

    fn map_error(&self, r: &SecretRef, error: wit::Error) -> SecretError {
        let named =
            |variant: &str, text: &str| self.backend(r, &format!("{variant}: {}", clean(text)));
        match error {
            wit::Error::NotFound => SecretError::NotFound(r.clone()),
            wit::Error::InvalidReference(text) => SecretError::InvalidReference {
                reference: r.clone(),
                reason: clean(&text),
            },
            wit::Error::Conflict(text) => named("conflict", &text),
            wit::Error::Unauthorized(text) => named("unauthorized", &text),
            wit::Error::Unavailable(text) => named("unavailable", &text),
            wit::Error::Config(text) => named("config", &text),
            wit::Error::Unsupported(text) => named("unsupported", &text),
            wit::Error::Internal(text) => named("internal", &text),
        }
    }
}

#[async_trait]
impl SecretStore for PluginSecretStore {
    fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        if r.scheme() == self.scheme {
            return Ok(());
        }
        Err(SecretError::InvalidReference {
            reference: r.clone(),
            reason: format!("this secret store serves `{}://` references", self.scheme),
        })
    }

    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError> {
        self.check(r)?;
        self.call(r, Op::Get(r.as_str().to_owned()))
            .await
            .map(output_value)
    }

    async fn create_if_absent(
        &self,
        r: &SecretRef,
        value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        self.check(r)?;
        let op = Op::Create(r.as_str().to_owned(), value.clone());
        self.call(r, op).await.map(output_value)
    }

    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError> {
        self.check(r)?;
        let op = Op::Replace(r.as_str().to_owned(), value.clone());
        self.call(r, op).await.map(drop)
    }

    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.check(r)?;
        self.call(r, Op::Delete(r.as_str().to_owned()))
            .await
            .map(drop)
    }
}

fn output_value(output: Option<String>) -> SecretString {
    SecretString::from(output.unwrap_or_default())
}

/// What one call asks the plugin. The values are the host's, never the plugin's.
#[derive(Clone)]
enum Op {
    Get(String),
    Create(String, SecretString),
    Replace(String, SecretString),
    Delete(String),
}

impl Op {
    /// Calls the export; `Some(value)` for `get` and `create-if-absent`.
    async fn invoke(
        self,
        plugin: &Plugin,
        store: &mut Store<State>,
    ) -> wasmtime::Result<Result<Option<String>, wit::Error>> {
        let guest = plugin.darkfactory_secret_store_store();
        Ok(match self {
            Self::Get(r) => guest.call_get(&mut *store, &r).await?.map(Some),
            Self::Create(r, value) => guest
                .call_create_if_absent(&mut *store, &r, value.expose_secret())
                .await?
                .map(Some),
            Self::Replace(r, value) => guest
                .call_replace(&mut *store, &r, value.expose_secret())
                .await?
                .map(|()| None),
            Self::Delete(r) => guest.call_delete(&mut *store, &r).await?.map(|()| None),
        })
    }
}

/// Plugin text for an error message: control characters replaced by a space, cut at
/// [`MAX_PLUGIN_TEXT_BYTES`] on a character boundary.
fn clean(text: &str) -> String {
    let mut cleaned = String::new();
    for c in text.chars() {
        if cleaned.len() + c.len_utf8() > MAX_PLUGIN_TEXT_BYTES {
            break;
        }
        cleaned.push(if c.is_control() { ' ' } else { c });
    }
    cleaned
}

/// The `wasi:config` settings of one call: `settings`, then the files of `settingsDir`, then the
/// files of `settingFiles`; a later source wins. Errors name the directory or file, never content.
async fn read_settings(
    name: &str,
    config: &SecretStorePluginConfig,
) -> Result<HashMap<String, String>, String> {
    let mut settings: HashMap<String, String> = config.settings.clone().into_iter().collect();
    if let Some(dir) = &config.settings_dir {
        let key = format!("secretStore.plugins.{name}.settingsDir");
        let unreadable = |e: std::io::Error| format!("cannot read `{key}`: {}", e.kind());
        let mut entries = tokio::fs::read_dir(dir).await.map_err(unreadable)?;
        while let Some(entry) = entries.next_entry().await.map_err(unreadable)? {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            // Kubernetes volume internals (`..data`, `..2026_11_30…`) and hidden files.
            if file_name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            // `metadata` follows symlinks: the keys of a mounted Secret are links.
            let is_file = tokio::fs::metadata(&path)
                .await
                .map_err(unreadable)?
                .is_file();
            if is_file {
                not_the_base_url(&file_name)?;
                settings.insert(file_name, read_setting_file(&path).await?);
            }
        }
    }
    for (setting, path) in &config.setting_files {
        not_the_base_url(setting)?;
        settings.insert(setting.clone(), read_setting_file(path).await?);
    }
    Ok(settings)
}

/// The network policy is fixed at startup from `settings.base-url`: a file must not change it.
fn not_the_base_url(setting: &str) -> Result<(), String> {
    if setting == BASE_URL_SETTING {
        return Err(format!(
            "setting `{BASE_URL_SETTING}` must not come from a file: the network policy is fixed at startup"
        ));
    }
    Ok(())
}

/// The content of `path` without trailing line breaks.
async fn read_setting_file(path: &Path) -> Result<String, String> {
    let shown = path.display();
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| format!("cannot read setting file `{shown}`: {}", e.kind()))?;
    if bytes.len() > MAX_SETTING_FILE_BYTES {
        return Err(format!(
            "setting file `{shown}` is larger than {MAX_SETTING_FILE_BYTES} bytes"
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_not_utf8| format!("setting file `{shown}` is not UTF-8"))?;
    Ok(text.trim_end_matches(['\r', '\n']).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_replaces_control_characters_and_cuts_on_a_character_boundary() {
        assert_eq!(clean("a\nb\tc"), "a b c");
        let long = "é".repeat(400);
        let cleaned = clean(&long);
        assert!(cleaned.len() <= MAX_PLUGIN_TEXT_BYTES);
        assert_eq!(cleaned.len(), 512);
        assert!(cleaned.chars().all(|c| c == 'é'));
    }
}
