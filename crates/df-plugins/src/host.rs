//! Loading, validating and calling plugin components.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use df_core::webhooks::SignatureScheme;
use futures::future::BoxFuture;
use wasmtime::component::{Component, Instance, InstancePre, Linker};
use wasmtime::{Config, Engine, Store, StoreLimitsBuilder};

use crate::convert;
use crate::policy::HttpPolicy;
use crate::state::{State, WebhookCall};

/// What every forge plugin exports.
mod core_bindings {
    wasmtime::component::bindgen!({
        path: "../../contract/wit/integrations",
        world: "forge-core",
        exports: { default: async },
    });
}

/// The optional `ci` export: a plugin without it still loads and its CI calls fail as
/// `unsupported`. Shares the `types` of the core bindings.
mod ci_bindings {
    wasmtime::component::bindgen!({
        path: "../../contract/wit/integrations",
        world: "ci-provider",
        exports: { default: async },
        with: { "darkfactory:integrations/types": super::core_bindings::darkfactory::integrations::types },
    });
}

/// The optional `contents` export: a plugin without it still loads and its repository reads fail
/// as `unsupported`. Shares the `types` of the core bindings.
mod contents_bindings {
    wasmtime::component::bindgen!({
        path: "../../contract/wit/integrations",
        world: "contents-provider",
        exports: { default: async },
        with: { "darkfactory:integrations/types": super::core_bindings::darkfactory::integrations::types },
    });
}

pub(crate) use ci_bindings::CiProvider;
pub(crate) use ci_bindings::exports::darkfactory::integrations::ci;
pub(crate) use contents_bindings::ContentsProvider;
pub(crate) use contents_bindings::exports::darkfactory::integrations::contents;
pub(crate) use core_bindings::ForgeCore as Forge;
use core_bindings::ForgeCorePre;
pub(crate) use core_bindings::darkfactory::integrations::types as wit;
pub(crate) use core_bindings::darkfactory::integrations::webhook_signature;
pub(crate) use core_bindings::exports::darkfactory::integrations::{
    issues, pull_requests, webhooks,
};

/// An export of a plugin instance that `PluginHost::run` can call.
pub(crate) trait Export: Sized {
    /// Fails as `unsupported` if the component doesn't have the export.
    fn check(capabilities: Capabilities, plugin: &str) -> Result<(), wit::Error>;
    fn load(store: &mut Store<State>, instance: &Instance) -> wasmtime::Result<Self>;
}

impl Export for Forge {
    fn check(_: Capabilities, _: &str) -> Result<(), wit::Error> {
        Ok(())
    }

    fn load(store: &mut Store<State>, instance: &Instance) -> wasmtime::Result<Self> {
        Self::new(store, instance)
    }
}

impl Export for CiProvider {
    fn check(capabilities: Capabilities, plugin: &str) -> Result<(), wit::Error> {
        if capabilities.ci {
            return Ok(());
        }
        Err(wit::Error::Unsupported(format!(
            "the forge plugin `{plugin}` doesn't support CI reads"
        )))
    }

    fn load(store: &mut Store<State>, instance: &Instance) -> wasmtime::Result<Self> {
        Self::new(store, instance)
    }
}

impl Export for ContentsProvider {
    fn check(capabilities: Capabilities, plugin: &str) -> Result<(), wit::Error> {
        if capabilities.contents {
            return Ok(());
        }
        Err(wit::Error::Unsupported(format!(
            "the forge plugin `{plugin}` doesn't support repository reads"
        )))
    }

    fn load(store: &mut Store<State>, instance: &Instance) -> wasmtime::Result<Self> {
        Self::new(store, instance)
    }
}

/// Interval of the epoch clock; call timeouts have this granularity.
const EPOCH_TICK: Duration = Duration::from_millis(50);

/// Interfaces a plugin may import (version stripped): world `plugin-base` plus `wasi:io` and
/// `wasi:http/types`, which come with `wasi:http/outgoing-handler`. Ambient authority
/// (`wasi:filesystem`, `wasi:sockets`) is not listed; the WASI context grants nothing for the
/// listed ones except `wasi:http` and stderr.
const ALLOWED_IMPORTS: &[&str] = &[
    "wasi:http/types",
    "wasi:http/outgoing-handler",
    "wasi:config/store",
    "wasi:io/poll",
    "wasi:io/error",
    "wasi:io/streams",
    "wasi:clocks/monotonic-clock",
    "wasi:clocks/wall-clock",
    "wasi:random/random",
    "wasi:random/insecure-seed",
    "wasi:cli/stderr",
    "wasi:cli/environment",
    "wasi:cli/exit",
    "wasi:cli/stdin",
    "wasi:cli/stdout",
    "wasi:cli/terminal-input",
    "wasi:cli/terminal-output",
    "wasi:cli/terminal-stdin",
    "wasi:cli/terminal-stdout",
    "wasi:cli/terminal-stderr",
    "darkfactory:integrations/types",
    "darkfactory:integrations/webhook-signature",
];

/// Interfaces a secret store plugin may import: world `secret-store`, plus `wasi:io` and
/// `wasi:http/types`. No strong randomness, no `darkfactory:integrations` interface.
pub(crate) const SECRET_STORE_IMPORTS: &[&str] = &[
    "wasi:http/types",
    "wasi:http/outgoing-handler",
    "wasi:config/store",
    "wasi:io/poll",
    "wasi:io/error",
    "wasi:io/streams",
    "wasi:clocks/monotonic-clock",
    "wasi:clocks/wall-clock",
    "wasi:random/insecure-seed",
    "wasi:cli/stderr",
    "wasi:cli/environment",
    "wasi:cli/exit",
    "wasi:cli/stdin",
    "wasi:cli/stdout",
    "wasi:cli/terminal-input",
    "wasi:cli/terminal-output",
    "wasi:cli/terminal-stdin",
    "wasi:cli/terminal-stdout",
    "wasi:cli/terminal-stderr",
];

/// Why a component cannot be used as a plugin.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The component file cannot be read.
    #[error("reading plugin `{path}`: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    /// The Wasmtime engine cannot be created.
    #[error("creating the plugin engine: {0}")]
    Engine(String),
    /// Not a valid component, or it does not match world `forge`.
    #[error("invalid plugin component: {0}")]
    Invalid(String),
    /// An import outside the allow-list, e.g. `wasi:filesystem/preopens`.
    #[error("plugin imports `{0}`, which is not allowed")]
    ForbiddenImport(String),
    /// Exports neither `pull-requests` nor `issues`.
    #[error("plugin exports no capability interface (`pull-requests` or `issues`)")]
    NoCapability,
    /// Exports `webhooks` without a usable `signature-scheme`.
    #[error("plugin `{plugin}`: {reason}")]
    SignatureScheme { plugin: String, reason: String },
}

/// Capability interfaces a component exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// Exports `darkfactory:integrations/pull-requests`.
    pub pull_requests: bool,
    /// Exports `darkfactory:integrations/issues`.
    pub issues: bool,
    /// Exports `darkfactory:integrations/webhooks`.
    pub webhooks: bool,
    /// Exports `darkfactory:integrations/ci`.
    pub ci: bool,
    /// Exports `darkfactory:integrations/contents`.
    pub contents: bool,
}

impl Capabilities {
    /// The capabilities of a component with these export names (`darkfactory:integrations/<name>@<version>`).
    fn of_exports(exports: &[&str]) -> Self {
        let exports_interface = |interface: &str| {
            let prefix = format!("darkfactory:integrations/{interface}@");
            exports.iter().any(|e| e.starts_with(&prefix))
        };
        Self {
            pull_requests: exports_interface("pull-requests"),
            issues: exports_interface("issues"),
            webhooks: exports_interface("webhooks"),
            ci: exports_interface("ci"),
            contents: exports_interface("contents"),
        }
    }
}

/// The Wasmtime engine shared by all plugins, with the epoch clock that enforces call timeouts.
/// Clones share the engine and the clock thread; the thread stops with the last clone.
#[derive(Clone)]
pub struct PluginEngine(Arc<EngineClock>);

struct EngineClock {
    engine: Engine,
    ticker: Option<std::thread::JoinHandle<()>>,
    stop_ticker: std::sync::mpsc::Sender<()>,
}

impl PluginEngine {
    /// Creates the engine and starts its epoch clock.
    pub fn new() -> Result<Self, LoadError> {
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config).map_err(|e| LoadError::Engine(format!("{e:#}")))?;

        let (stop_ticker, stopped) = std::sync::mpsc::channel();
        let clock = engine.clone();
        let ticker = std::thread::spawn(move || {
            // Ends when the engine is dropped (sender gone) or told to stop.
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                stopped.recv_timeout(EPOCH_TICK)
            {
                clock.increment_epoch();
            }
        });
        Ok(Self(Arc::new(EngineClock {
            engine,
            ticker: Some(ticker),
            stop_ticker,
        })))
    }

    fn engine(&self) -> &Engine {
        &self.0.engine
    }
}

impl Drop for EngineClock {
    fn drop(&mut self) {
        self.stop_ticker.send(()).ok(); // the ticker may already be gone
        if let Some(ticker) = self.ticker.take() {
            ticker.join().ok(); // a panicked ticker has nothing left to clean up
        }
    }
}

/// One plugin instance: where it may connect, who it acts as, what it is configured with.
pub(crate) struct InstanceSpec {
    /// Where the instance may connect and the credential it carries; `None` allows nothing.
    pub policy: Option<HttpPolicy>,
    /// Non-secret settings handed over through `wasi:config/store`.
    pub settings: HashMap<String, String>,
    /// The webhook `handle-webhook` parses.
    pub webhook: Option<WebhookCall>,
}

/// Why a call did not return a result: instantiation, a trap, the memory limit or the timeout.
#[derive(Debug)]
pub(crate) struct RunFailure(pub(crate) String);

/// A validated component with its limits; creates a fresh instance per call. Shared by the forge
/// host and the secret store host.
pub(crate) struct PluginComponent {
    /// Plugin name from the configuration; tags the plugin's log output.
    name: String,
    engine: PluginEngine,
    pre: InstancePre<State>,
    call_timeout: Duration,
    memory_limit: usize,
}

impl PluginComponent {
    /// Parses `bytes` (a binary or text component).
    pub(crate) fn parse(engine: &PluginEngine, bytes: &[u8]) -> Result<Component, LoadError> {
        Component::new(engine.engine(), bytes).map_err(|e| invalid(&e))
    }

    /// The names of the component's exports (`darkfactory:integrations/issues@0.1.0`).
    pub(crate) fn exports(engine: &PluginEngine, component: &Component) -> Vec<String> {
        component
            .component_type()
            .exports(engine.engine())
            .map(|(name, _)| name.to_owned())
            .collect()
    }

    /// Fails on the first import outside `allowed` (names without version).
    pub(crate) fn check_imports(
        engine: &PluginEngine,
        component: &Component,
        allowed: &[&str],
    ) -> Result<(), LoadError> {
        let ty = component.component_type();
        match ty
            .imports(engine.engine())
            .find(|(name, _)| !allowed.contains(&name.split('@').next().unwrap_or(name)))
        {
            Some((name, _)) => Err(LoadError::ForbiddenImport(name.to_string())),
            None => Ok(()),
        }
    }

    /// Links WASI (nothing granted), `wasi:http` and `wasi:config`, then what `link` adds, and
    /// pre-instantiates.
    pub(crate) fn prepare(
        engine: &PluginEngine,
        name: &str,
        component: &Component,
        call_timeout: Duration,
        memory_limit: usize,
        link: impl FnOnce(&mut Linker<State>) -> wasmtime::Result<()>,
    ) -> Result<Self, LoadError> {
        let mut linker = Linker::new(engine.engine());
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(|e| invalid(&e))?;
        wasmtime_wasi_http::p2::add_only_http_to_linker_async(&mut linker)
            .map_err(|e| invalid(&e))?;
        wasmtime_wasi_config::add_to_linker(&mut linker, State::config).map_err(|e| invalid(&e))?;
        link(&mut linker).map_err(|e| invalid(&e))?;
        let pre = linker.instantiate_pre(component).map_err(|e| invalid(&e))?;
        Ok(Self {
            name: name.to_string(),
            engine: engine.clone(),
            pre,
            call_timeout,
            memory_limit,
        })
    }

    pub(crate) fn pre(&self) -> &InstancePre<State> {
        &self.pre
    }

    /// Runs `call` on a fresh instance. Exceeding the timeout or memory limit fails only this
    /// call; the instance is dropped afterwards. `load` binds the export `call` uses.
    pub(crate) async fn run<E, R>(
        &self,
        spec: InstanceSpec,
        load: impl FnOnce(&mut Store<State>, &Instance) -> wasmtime::Result<E>,
        call: impl for<'a> FnOnce(&'a E, &'a mut Store<State>) -> BoxFuture<'a, wasmtime::Result<R>>,
    ) -> Result<R, RunFailure> {
        let failure = |what: &str, e: wasmtime::Error| RunFailure(format!("{what}: {e:#}"));
        let limits = StoreLimitsBuilder::new()
            .memory_size(self.memory_limit)
            .build();
        let mut store = Store::new(
            self.engine.engine(),
            State::new(&self.name, spec.policy, spec.settings, spec.webhook, limits),
        );
        store.limiter(|state| &mut state.limits);
        store.set_epoch_deadline(epoch_deadline(self.call_timeout));

        let invoke = async {
            let instance = self
                .pre
                .instantiate_async(&mut store)
                .await
                .map_err(|e| failure("instantiating plugin", e))?;
            let plugin =
                load(&mut store, &instance).map_err(|e| failure("loading plugin exports", e))?;
            call(&plugin, &mut store)
                .await
                .map_err(|e| failure("plugin call failed", e))
        };
        // The epoch deadline stops guest code; the timeout covers waiting on the network.
        tokio::time::timeout(self.call_timeout, invoke)
            .await
            .map_err(|_elapsed| RunFailure("plugin call timed out".to_string()))?
    }
}

fn invalid(e: &wasmtime::Error) -> LoadError {
    LoadError::Invalid(format!("{e:#}"))
}

/// A loaded, validated forge plugin component that creates a fresh instance per call.
pub struct PluginHost {
    component: PluginComponent,
    capabilities: Capabilities,
    signature_scheme: Option<SignatureScheme>,
}

impl PluginHost {
    /// Reads and validates the component at `path` and logs its size and the load time
    /// (`compile_ms`): everything after the file read, i.e. import validation, compilation,
    /// pre-instantiation and the `signature-scheme` call.
    pub fn load(
        engine: &PluginEngine,
        name: &str,
        path: &Path,
        call_timeout: Duration,
        memory_limit: usize,
        settings: &BTreeMap<String, String>,
    ) -> Result<Self, LoadError> {
        let bytes = std::fs::read(path).map_err(|source| LoadError::Read {
            path: path.display().to_string(),
            source,
        })?;
        let started = std::time::Instant::now();
        let host = Self::from_bytes_with_settings(
            engine,
            name,
            &bytes,
            call_timeout,
            memory_limit,
            settings,
        )?;
        tracing::info!(
            plugin = name,
            path = %path.display(),
            bytes = bytes.len(),
            compile_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "plugin loaded"
        );
        Ok(host)
    }

    /// Like [`Self::from_bytes_with_settings`] without settings.
    pub fn from_bytes(
        engine: &PluginEngine,
        name: &str,
        bytes: &[u8],
        call_timeout: Duration,
        memory_limit: usize,
    ) -> Result<Self, LoadError> {
        Self::from_bytes_with_settings(
            engine,
            name,
            bytes,
            call_timeout,
            memory_limit,
            &BTreeMap::new(),
        )
    }

    /// Validates `bytes` (a binary or text component), prepares it for calls and reads the
    /// signature scheme of a plugin with `webhooks`, which sees `settings`.
    pub fn from_bytes_with_settings(
        engine: &PluginEngine,
        name: &str,
        bytes: &[u8],
        call_timeout: Duration,
        memory_limit: usize,
        settings: &BTreeMap<String, String>,
    ) -> Result<Self, LoadError> {
        let component = PluginComponent::parse(engine, bytes)?;
        PluginComponent::check_imports(engine, &component, ALLOWED_IMPORTS)?;
        let exports = PluginComponent::exports(engine, &component);
        let capabilities =
            Capabilities::of_exports(&exports.iter().map(String::as_str).collect::<Vec<_>>());
        if !capabilities.pull_requests && !capabilities.issues {
            return Err(LoadError::NoCapability);
        }
        let webhooks = exports_signature_scheme(&component, &exports, name)?;

        let component = PluginComponent::prepare(
            engine,
            name,
            &component,
            call_timeout,
            memory_limit,
            |linker| {
                webhook_signature::add_to_linker::<State, wasmtime::component::HasSelf<State>>(
                    linker,
                    |state| state,
                )
            },
        )?;
        // Rejects a component whose exports don't match the worlds.
        ForgeCorePre::new(component.pre().clone()).map_err(|e| invalid(&e))?;
        if capabilities.ci {
            ci_bindings::CiProviderPre::new(component.pre().clone()).map_err(|e| invalid(&e))?;
        }
        if capabilities.contents {
            contents_bindings::ContentsProviderPre::new(component.pre().clone())
                .map_err(|e| invalid(&e))?;
        }

        let signature_scheme = webhooks
            .then(|| read_signature_scheme(&component, settings))
            .transpose()?;

        Ok(Self {
            component,
            capabilities,
            signature_scheme,
        })
    }

    /// How the plugin's deliveries are authenticated; `None` without `webhooks`.
    pub fn signature_scheme(&self) -> Option<&SignatureScheme> {
        self.signature_scheme.as_ref()
    }

    /// The capability interfaces the component exports.
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// `unsupported` if the component lacks the export `E`.
    pub(crate) fn check<E: Export>(&self) -> Result<(), wit::Error> {
        E::check(self.capabilities, &self.component.name)
    }

    /// Runs `call` on a fresh instance. Exceeding the timeout or memory limit fails only this
    /// call; the instance is dropped afterwards.
    /// `E` is the export `call` uses; a component without it fails as `unsupported`.
    pub(crate) async fn run<E: Export, T>(
        &self,
        spec: InstanceSpec,
        call: impl for<'a> FnOnce(
            &'a E,
            &'a mut Store<State>,
        ) -> BoxFuture<'a, wasmtime::Result<Result<T, wit::Error>>>,
    ) -> Result<T, wit::Error> {
        self.check::<E>()?;
        self.component
            .run(spec, E::load, call)
            .await
            .map_err(|RunFailure(what)| wit::Error::Internal(what))?
    }
}

/// Whether the component exports `webhooks`; one that does must export `signature-scheme` in it.
fn exports_signature_scheme(
    component: &Component,
    exports: &[String],
    plugin: &str,
) -> Result<bool, LoadError> {
    let Some(webhooks) = exports
        .iter()
        .find(|e| e.starts_with("darkfactory:integrations/webhooks@"))
    else {
        return Ok(false);
    };
    component
        .get_export_index(None, webhooks)
        .and_then(|index| component.get_export_index(Some(&index), "signature-scheme"))
        .ok_or_else(|| LoadError::SignatureScheme {
            plugin: plugin.to_string(),
            reason: "exports `webhooks` without `signature-scheme`; rebuild it against the \
                     current contract"
                .to_string(),
        })?;
    Ok(true)
}

/// Calls `signature-scheme` on an instance with `settings` and no policy or webhook. On its own
/// thread and runtime, so that loading stays synchronous.
fn read_signature_scheme(
    component: &PluginComponent,
    settings: &BTreeMap<String, String>,
) -> Result<SignatureScheme, LoadError> {
    let refused = |reason: String| LoadError::SignatureScheme {
        plugin: component.name.clone(),
        reason,
    };
    let spec = InstanceSpec {
        policy: None,
        settings: settings.clone().into_iter().collect(),
        webhook: None,
    };
    let scheme = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                    .map_err(|e| format!("starting a runtime: {e}"))?;
                runtime
                    .block_on(component.run(spec, Forge::load, |plugin, store| {
                        Box::pin(
                            plugin
                                .darkfactory_integrations_webhooks()
                                .call_signature_scheme(store),
                        )
                    }))
                    .map_err(|RunFailure(what)| what)
            })
            .join()
            .map_err(|_panic| "the call panicked".to_string())?
    })
    .map_err(|what| refused(format!("`signature-scheme` failed: {what}")))?;
    let scheme = convert::from_scheme(scheme);
    if scheme.header().trim().is_empty() {
        return Err(refused(
            "`signature-scheme` declares an empty header".to_string(),
        ));
    }
    Ok(scheme)
}

/// Epoch ticks until `timeout` expires, plus one: the epoch advances at an arbitrary point within
/// a tick, so exactly `timeout / tick` ticks could fire early. Saturates for huge timeouts.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the float is a non-negative tick count and `as` saturates"
)]
fn epoch_deadline(timeout: Duration) -> u64 {
    (timeout.div_duration_f64(EPOCH_TICK).ceil() as u64).saturating_add(1)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use wit_parser::{Resolve, WorldId, WorldItem, WorldKey};

    use super::*;

    /// `contract/wit/integrations`: Bazel passes `WIT_INTEGRATIONS_FILE` (a file in it), cargo
    /// finds it relative to the crate.
    fn wit_dir() -> PathBuf {
        match std::env::var_os("WIT_INTEGRATIONS_FILE") {
            Some(file) => PathBuf::from(file)
                .parent()
                .expect("a file in the WIT directory")
                .to_path_buf(),
            None => {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contract/wit/integrations")
            }
        }
    }

    /// Every interface imported by `world`, including those pulled in by `use`, as
    /// `namespace:package/interface` without version; a named interface import
    /// (`import name: interface { … }`) is its plain name. Functions and types are skipped.
    fn interface_imports(resolve: &Resolve, world: WorldId) -> Vec<String> {
        let mut imports = Vec::new();
        for (key, item) in &resolve.worlds[world].imports {
            if !matches!(item, WorldItem::Interface { .. }) {
                continue;
            }
            let name = match key {
                WorldKey::Name(name) => name.clone(),
                WorldKey::Interface(id) => {
                    let name = resolve
                        .id_of(*id)
                        .expect("an imported interface has a name");
                    name.split('@').next().unwrap_or(&name).to_string()
                }
            };
            imports.push(name);
        }
        imports
    }

    /// `contract/wit/secret-store`: Bazel passes `WIT_SECRET_STORE_FILE` (a file in it), cargo
    /// finds it relative to the crate.
    fn secret_store_wit_dir() -> PathBuf {
        match std::env::var_os("WIT_SECRET_STORE_FILE") {
            Some(file) => PathBuf::from(file)
                .parent()
                .expect("a file in the WIT directory")
                .to_path_buf(),
            None => {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contract/wit/secret-store")
            }
        }
    }

    /// Every file below `dir` as a path relative to it.
    fn files_below(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(current) = pending.pop() {
            for entry in std::fs::read_dir(&current)? {
                let path = entry?.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.push(path.strip_prefix(dir).expect("below dir").to_path_buf());
                }
            }
        }
        files.sort();
        Ok(files)
    }

    #[test]
    fn every_import_of_world_secret_store_is_allowed() -> anyhow::Result<()> {
        let mut resolve = Resolve::default();
        let (package, _sources) = resolve.push_dir(secret_store_wit_dir())?;
        let world = resolve.select_world(&[package], Some("secret-store"))?;
        let imports = interface_imports(&resolve, world);
        assert!(
            imports.len() > 10,
            "world secret-store not resolved: {imports:?}"
        );
        let missing: Vec<_> = imports
            .iter()
            .filter(|name| !SECRET_STORE_IMPORTS.contains(&name.as_str()))
            .collect();
        assert!(
            missing.is_empty(),
            "add to SECRET_STORE_IMPORTS in host.rs: {missing:?}"
        );
        assert!(
            !imports.iter().any(|name| name == "wasi:random/random"),
            "the secret store has no strong randomness: {imports:?}"
        );
        Ok(())
    }

    #[test]
    fn the_secret_store_deps_are_byte_equal_to_the_integrations_deps() -> anyhow::Result<()> {
        let (integrations, secret_store) =
            (wit_dir().join("deps"), secret_store_wit_dir().join("deps"));
        let expected = files_below(&integrations)?;
        assert_eq!(
            files_below(&secret_store)?,
            expected,
            "a file is missing or extra"
        );
        for file in expected {
            assert_eq!(
                std::fs::read(integrations.join(&file))?,
                std::fs::read(secret_store.join(&file))?,
                "{} differs: copy contract/wit/integrations/deps again",
                file.display()
            );
        }
        Ok(())
    }

    fn plugin_base_imports() -> anyhow::Result<Vec<String>> {
        let mut resolve = Resolve::default();
        let (package, _sources) = resolve.push_dir(wit_dir())?;
        let world = resolve.select_world(&[package], Some("plugin-base"))?;
        Ok(interface_imports(&resolve, world))
    }

    #[test]
    fn named_interface_imports_are_listed_by_their_plain_name() -> anyhow::Result<()> {
        let mut resolve = Resolve::default();
        let package = resolve.push_str(
            "test.wit",
            "package test:imports;\nworld w {\n  import inline: interface { ping: func(); }\n  import some-func: func();\n}\n",
        )?;
        let world = resolve.select_world(&[package], Some("w"))?;
        assert_eq!(interface_imports(&resolve, world), ["inline"]);
        Ok(())
    }

    #[test]
    fn every_import_of_world_plugin_base_is_allowed() -> anyhow::Result<()> {
        let imports = plugin_base_imports()?;
        assert!(
            imports.len() > 10,
            "world plugin-base not resolved: {imports:?}"
        );
        let missing: Vec<_> = imports
            .iter()
            .filter(|name| !ALLOWED_IMPORTS.contains(&name.as_str()))
            .collect();
        assert!(
            missing.is_empty(),
            "add to ALLOWED_IMPORTS in host.rs: {missing:?}"
        );
        Ok(())
    }

    #[test]
    fn a_component_without_the_ci_export_has_no_ci_capability() {
        let base = [
            "darkfactory:integrations/pull-requests@0.1.0",
            "darkfactory:integrations/issues@0.1.0",
        ];
        let without = Capabilities::of_exports(&base);
        assert!(without.pull_requests && without.issues);
        assert!(!without.webhooks && !without.ci);

        let with =
            Capabilities::of_exports(&[base[0], base[1], "darkfactory:integrations/ci@0.1.0"]);
        assert!(with.ci);
    }

    #[test]
    fn a_component_without_the_contents_export_has_no_contents_capability() {
        let base = [
            "darkfactory:integrations/pull-requests@0.1.0",
            "darkfactory:integrations/issues@0.1.0",
        ];
        assert!(!Capabilities::of_exports(&base).contents);

        let with = Capabilities::of_exports(&[
            base[0],
            base[1],
            "darkfactory:integrations/contents@0.1.0",
        ]);
        assert!(with.contents);
    }

    #[test]
    fn a_component_without_webhooks_has_no_signature_scheme_to_call() -> anyhow::Result<()> {
        let engine = PluginEngine::new()?;
        let component = PluginComponent::parse(&engine, b"(component)")?;
        let exports = ["darkfactory:integrations/issues@0.1.0".to_string()];
        assert!(!exports_signature_scheme(&component, &exports, "tracker")?);
        Ok(())
    }

    #[test]
    fn epoch_deadline_saturates_instead_of_overflowing() {
        assert_eq!(epoch_deadline(Duration::MAX), u64::MAX);
        assert_eq!(epoch_deadline(Duration::from_millis(100)), 3);
    }
}
