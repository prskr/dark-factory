//! The secret stores of an instance and the secrets the control plane generates (ADR-0067).

use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;

use crate::ids::PersonaId;
use crate::sealed::KeyId;
use crate::seams::{SecretError, SecretStore};
use crate::secret_cache::ReadCache;
use crate::secret_ref::SecretRef;
use crate::secret_router::{KUBERNETES_SCHEME, SecretStoreRouter};

/// Longest `secretStore.generatedPrefix`: generated names are appended and the whole reference
/// stays within the grammar's limit.
pub const MAX_PREFIX_BYTES: usize = 512;

/// Why a reference cannot be the prefix of generated secrets.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PrefixError {
    #[error("it must not have a field (`#...`)")]
    HasField,
    #[error("it must be at most {MAX_PREFIX_BYTES} bytes")]
    TooLong,
}

/// A reference without a field and of at most [`MAX_PREFIX_BYTES`] bytes, below which the default
/// secret store keeps generated secrets. Only [`GeneratedSecrets::with_prefix`] builds one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedPrefix(SecretRef);

/// Where the secrets Dark Factory generates without an operator-given reference live: the
/// default secret store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeneratedSecrets {
    /// The Kubernetes store with its fixed names.
    Kubernetes,
    /// A plugin store: `<prefix>/<name>`.
    Prefix(GeneratedPrefix),
}

impl GeneratedSecrets {
    /// Generated secrets below `prefix` in the plugin store of its scheme.
    pub fn with_prefix(prefix: &SecretRef) -> Result<Self, PrefixError> {
        if prefix.field().is_some() {
            return Err(PrefixError::HasField);
        }
        if prefix.as_str().len() > MAX_PREFIX_BYTES {
            return Err(PrefixError::TooLong);
        }
        Ok(Self::Prefix(GeneratedPrefix(prefix.clone())))
    }

    /// `Kubernetes` without `generatedPrefix`, else [`GeneratedSecrets::with_prefix`].
    pub fn from_config(prefix: Option<&SecretRef>) -> Result<Self, PrefixError> {
        prefix.map_or(Ok(Self::Kubernetes), Self::with_prefix)
    }

    /// The scheme of the default secret store.
    pub fn scheme(&self) -> &str {
        match self {
            Self::Kubernetes => KUBERNETES_SCHEME,
            Self::Prefix(GeneratedPrefix(prefix)) => prefix.scheme(),
        }
    }

    /// Where the signing key of `persona` lives: `k8s://df-persona-key-<id>/id_ed25519`, or
    /// `<prefix>/df-persona-key-<id>`.
    pub fn persona_key(&self, persona: PersonaId) -> SecretRef {
        let reference = match self {
            Self::Kubernetes => format!("k8s://df-persona-key-{persona}/id_ed25519"),
            Self::Prefix(GeneratedPrefix(prefix)) => format!(
                "{}://{}/df-persona-key-{persona}",
                prefix.scheme(),
                prefix.path()
            ),
        };
        SecretRef::parse(&reference)
            .expect("a checked prefix and a persona id form a valid reference")
    }

    /// Where the generated signing key of the webhook receiver's tokens lives:
    /// `k8s://df-webhook-receiver-key/key`, or `<prefix>/df-webhook-receiver-key`.
    pub fn webhook_receiver_key(&self) -> SecretRef {
        let reference = match self {
            Self::Kubernetes => "k8s://df-webhook-receiver-key/key".to_owned(),
            Self::Prefix(GeneratedPrefix(prefix)) => format!(
                "{}://{}/df-webhook-receiver-key",
                prefix.scheme(),
                prefix.path()
            ),
        };
        SecretRef::parse(&reference).expect("a checked prefix and a fixed name form a reference")
    }

    /// Where data key `id` lives: `k8s://df-db-key-<id>/key`, or `<prefix>/df-db-key-<id>`.
    pub fn data_key(&self, id: KeyId) -> SecretRef {
        let reference = match self {
            Self::Kubernetes => format!("k8s://df-db-key-{id}/key"),
            Self::Prefix(GeneratedPrefix(prefix)) => {
                format!("{}://{}/df-db-key-{id}", prefix.scheme(), prefix.path())
            }
        };
        SecretRef::parse(&reference).expect("a checked prefix and a key ID form a valid reference")
    }
}

/// The secrets Dark Factory generates, in the default secret store. Reads never come from the
/// cache. Only [`SecretStores::new`] (and `for_tests`) builds one.
#[derive(Clone)]
pub struct DefaultSecretStore {
    store: Arc<dyn SecretStore>,
    generated: GeneratedSecrets,
}

impl DefaultSecretStore {
    /// The store and the reference of the signing key of `persona`.
    pub fn persona_key(&self, persona: PersonaId) -> (&dyn SecretStore, SecretRef) {
        (&*self.store, self.generated.persona_key(persona))
    }

    /// The store (uncached view) and the reference of data key `id`.
    pub fn data_key(&self, id: KeyId) -> (&dyn SecretStore, SecretRef) {
        (&*self.store, self.generated.data_key(id))
    }

    /// The store (uncached view) and the reference of the generated signing key of the webhook
    /// receiver's tokens.
    pub fn webhook_receiver_key(&self) -> (&dyn SecretStore, SecretRef) {
        (&*self.store, self.generated.webhook_receiver_key())
    }

    /// A default secret store over any store, for tests of the code that uses it.
    #[cfg(any(test, feature = "test-util"))]
    pub fn for_tests(store: Arc<dyn SecretStore>, generated: GeneratedSecrets) -> Self {
        Self { store, generated }
    }
}

/// The secret stores of the instance. Built once at startup.
#[derive(Clone)]
pub struct SecretStores {
    /// Cached view: for credential resolution only.
    pub credentials: Arc<dyn SecretStore>,
    /// Uncached view, for writes and reads that must be current (webhook secrets at startup).
    pub direct: Arc<dyn SecretStore>,
    /// The default secret store: persona signing keys.
    pub default_store: DefaultSecretStore,
    schemes: Vec<String>,
    default_scheme: String,
    router: Arc<SecretStoreRouter>,
}

impl SecretStores {
    /// Puts the read cache (`cache_ttl`) in front of `router`: `credentials` is its cached view,
    /// `direct` and `default_store` use its uncached view.
    pub fn new(
        router: SecretStoreRouter,
        cache_ttl: Duration,
        generated: GeneratedSecrets,
    ) -> Self {
        let schemes = router.schemes();
        let router = Arc::new(router);
        let cache = ReadCache::new(Arc::clone(&router) as Arc<dyn SecretStore>, cache_ttl);
        let direct = cache.uncached();
        Self {
            credentials: cache.cached(),
            direct: Arc::clone(&direct),
            default_scheme: generated.scheme().to_owned(),
            default_store: DefaultSecretStore {
                store: direct,
                generated,
            },
            schemes,
            router,
        }
    }

    /// The served schemes, `k8s` first.
    pub fn schemes(&self) -> &[String] {
        &self.schemes
    }

    /// The served scheme when only one is (the Kubernetes store), `None` when there is a choice.
    pub fn only_scheme(&self) -> Option<&str> {
        match self.schemes.as_slice() {
            [only] => Some(only),
            _ => None,
        }
    }

    /// Static check through the router: the store of the scheme applies its rules.
    pub fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.router.check(r)
    }

    /// The scheme of generated secrets: `k8s`, or the scheme of `generatedPrefix`.
    pub fn default_scheme(&self) -> &str {
        &self.default_scheme
    }
}

#[cfg(test)]
mod tests;
