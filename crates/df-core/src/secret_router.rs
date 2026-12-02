//! Routes secret references to the secret store that serves their scheme.

use std::sync::Arc;

use async_trait::async_trait;
use secrecy::SecretString;

use crate::seams::{SecretError, SecretStore};
use crate::secret_ref::SecretRef;

/// The Kubernetes store's scheme; always served first.
pub const KUBERNETES_SCHEME: &str = "k8s";

/// A [`SecretStore`] over several stores, one per scheme. A scheme no store serves is
/// [`SecretError::InvalidReference`], without any store call.
pub struct SecretStoreRouter {
    stores: Vec<(String, Arc<dyn SecretStore>)>,
}

impl SecretStoreRouter {
    /// A router with the built-in Kubernetes store under `k8s`.
    pub fn new(kubernetes: Arc<dyn SecretStore>) -> Self {
        Self {
            stores: vec![(KUBERNETES_SCHEME.to_owned(), kubernetes)],
        }
    }

    /// Adds the store of `scheme`. A scheme that is already served keeps its first store: the
    /// configuration check rejects duplicates before this is called.
    #[must_use]
    pub fn with_store(mut self, scheme: &str, store: Arc<dyn SecretStore>) -> Self {
        if self.store_of(scheme).is_none() {
            self.stores.push((scheme.to_owned(), store));
        }
        self
    }

    /// The served schemes in order: `k8s`, then the plugin stores in the order they were added.
    pub fn schemes(&self) -> Vec<String> {
        self.stores.iter().map(|(s, _)| s.clone()).collect()
    }

    fn store_of(&self, scheme: &str) -> Option<&Arc<dyn SecretStore>> {
        self.stores
            .iter()
            .find_map(|(s, store)| (s == scheme).then_some(store))
    }

    fn route(&self, r: &SecretRef) -> Result<&Arc<dyn SecretStore>, SecretError> {
        self.store_of(r.scheme())
            .ok_or_else(|| SecretError::InvalidReference {
                reference: r.clone(),
                reason: format!("no secret store serves `{}://` references", r.scheme()),
            })
    }
}

#[async_trait]
impl SecretStore for SecretStoreRouter {
    fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.route(r)?.check(r)
    }

    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError> {
        self.route(r)?.get(r).await
    }

    async fn create_if_absent(
        &self,
        r: &SecretRef,
        value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        self.route(r)?.create_if_absent(r, value).await
    }

    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError> {
        self.route(r)?.replace(r, value).await
    }

    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError> {
        self.route(r)?.delete(r).await
    }
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;
    use crate::testing::FakeSecretStore;

    fn r(text: &str) -> SecretRef {
        SecretRef::parse(text).unwrap()
    }

    fn router() -> (SecretStoreRouter, FakeSecretStore, FakeSecretStore) {
        let (k8s, bao) = (FakeSecretStore::new(), FakeSecretStore::new());
        let router =
            SecretStoreRouter::new(Arc::new(k8s.clone())).with_store("bao", Arc::new(bao.clone()));
        (router, k8s, bao)
    }

    #[tokio::test]
    async fn each_store_sees_only_the_references_of_its_scheme() {
        let (router, k8s, bao) = router();
        k8s.insert(&r("k8s://claude/token"), "a");
        bao.insert(&r("bao://secret/forge#token"), "b");

        assert_eq!(
            router
                .get(&r("k8s://claude/token"))
                .await
                .unwrap()
                .expose_secret(),
            "a"
        );
        assert_eq!(
            router
                .get(&r("bao://secret/forge#token"))
                .await
                .unwrap()
                .expose_secret(),
            "b"
        );
        assert_eq!(k8s.calls(), [r("k8s://claude/token")]);
        assert_eq!(bao.calls(), [r("bao://secret/forge#token")]);
    }

    #[tokio::test]
    async fn a_scheme_no_store_serves_is_invalid_and_calls_no_store() {
        let (router, k8s, bao) = router();
        let reference = r("azkv://vault/github-pat");
        let value = SecretString::from("v");
        let failures = [
            router.get(&reference).await.map(drop),
            router.create_if_absent(&reference, &value).await.map(drop),
            router.replace(&reference, &value).await,
            router.delete(&reference).await,
            router.check(&reference),
        ];
        for failure in failures {
            let err = failure.unwrap_err();
            assert!(
                matches!(&err, SecretError::InvalidReference { reference: got, .. } if *got == reference),
                "{err}"
            );
            assert!(err.to_string().contains("azkv://vault/github-pat"), "{err}");
        }
        assert!(k8s.calls().is_empty() && bao.calls().is_empty());
    }

    #[test]
    fn check_goes_to_the_store_of_the_scheme_and_schemes_list_k8s_first() {
        let (router, k8s, _bao) = router();
        k8s.reject(&r("k8s://Claude/token"), "lower case");
        assert!(router.check(&r("k8s://Claude/token")).is_err());
        assert!(router.check(&r("bao://Claude/token")).is_ok());
        assert_eq!(router.schemes(), ["k8s", "bao"]);
    }
}
