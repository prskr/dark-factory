//! Executes integration plugins (WebAssembly components implementing `darkfactory:integrations`)
//! and exposes the Forgejo plugin as a [`df_core::ForgeClient`].
//!
//! Plugins get standard WASI without capabilities; `wasi:http` is their only way out and the host
//! decides where it may go and injects the credential (ADR-0002, ADR-0028).

mod auth;
mod convert;
mod credential;
mod forge;
mod host;
mod policy;
mod retry;
mod router;
mod secret_store;
mod state;

#[cfg(feature = "test-util")]
pub use auth::Clock;
pub use auth::HostCredentialTokens;
pub use forge::{PluginForgeClient, WebhookError};
pub use host::{Capabilities, LoadError, PluginEngine, PluginHost};
#[cfg(feature = "test-util")]
pub use retry::Sleeper;
pub use router::{ForgeRouter, ForgeTarget, ProjectDirectory};
pub use secret_store::PluginSecretStore;
