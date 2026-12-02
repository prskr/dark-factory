//! Kubernetes Secrets implementation of `SecretStore`.
//!
//! Serves the scheme `k8s`: `k8s://<secret>/<key>` addresses key `<key>` of Secret `<secret>` in
//! the instance namespace (ADR-0065).

use async_trait::async_trait;
use std::collections::BTreeMap;

use df_core::host::is_dns_subdomain;
use df_core::seams::{SecretError, SecretStore};
use df_core::secret_ref::SecretRef;
use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::Client;
use kube::api::{Api, DeleteParams, PostParams, Preconditions};
use secrecy::{ExposeSecret, SecretString};
use tracing::instrument;

use crate::K8S_API_TIMEOUT;

/// Longest Secret key Kubernetes accepts.
const MAX_KEY_CHARS: usize = 253;

const REFERENCE_FORM: &str = "a Kubernetes reference is `k8s://<secret>/<key>`";

/// Kubernetes-backed secret store reading Secrets from the instance namespace.
#[derive(Clone)]
pub struct K8sSecretStore {
    client: Client,
    instance_namespace: String,
    instance_name: String,
}

impl K8sSecretStore {
    /// Creates a new `K8sSecretStore`. `instance_name` labels the Secrets it creates.
    pub fn new(
        client: Client,
        instance_namespace: impl Into<String>,
        instance_name: impl Into<String>,
    ) -> Self {
        Self {
            client,
            instance_namespace: instance_namespace.into(),
            instance_name: instance_name.into(),
        }
    }

    fn api(&self) -> Api<Secret> {
        Api::namespaced(self.client.clone(), &self.instance_namespace)
    }

    fn labels(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("app.kubernetes.io/name".into(), "dark-factory".into()),
            ("app.kubernetes.io/managed-by".into(), "dark-factory".into()),
            (
                "app.kubernetes.io/instance".into(),
                self.instance_name.clone(),
            ),
        ])
    }

    /// Reads a Secret; `None` when it does not exist.
    async fn fetch(&self, k: &SecretKey<'_>) -> Result<Option<Secret>, SecretError> {
        let fetched = tokio::time::timeout(K8S_API_TIMEOUT, self.api().get(k.name))
            .await
            .map_err(|_elapsed| timeout_error("reading", k))?;
        match fetched {
            Ok(s) => Ok(Some(s)),
            Err(kube::Error::Api(err)) if err.code == 404 => Ok(None),
            Err(err) => Err(SecretError::Backend(err.to_string())),
        }
    }

    async fn write(&self, k: &SecretKey<'_>, secret: &Secret) -> Result<(), SecretError> {
        tokio::time::timeout(
            K8S_API_TIMEOUT,
            self.api().replace(k.name, &PostParams::default(), secret),
        )
        .await
        .map_err(|_elapsed| timeout_error("replacing", k))?
        .map_err(|err| SecretError::Backend(err.to_string()))?;
        Ok(())
    }

    /// Deletes `secret` if nobody changed it since it was fetched.
    async fn delete_secret(&self, k: &SecretKey<'_>, secret: &Secret) -> Result<(), SecretError> {
        let params = DeleteParams::default().preconditions(Preconditions {
            resource_version: secret.metadata.resource_version.clone(),
            uid: None,
        });
        tokio::time::timeout(K8S_API_TIMEOUT, self.api().delete(k.name, &params))
            .await
            .map_err(|_elapsed| timeout_error("deleting", k))?
            .map_err(|err| SecretError::Backend(err.to_string()))?;
        Ok(())
    }
}

#[async_trait]
impl SecretStore for K8sSecretStore {
    fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        SecretKey::parse(r).map(drop)
    }

    #[instrument(skip(self), fields(secret_ref = %r))]
    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError> {
        let k = SecretKey::parse(r)?;
        match self.fetch(&k).await? {
            Some(secret) => extract(&secret, &k),
            None => Err(SecretError::NotFound(r.clone())),
        }
    }

    #[instrument(skip(self, value), fields(secret_ref = %r))]
    async fn create_if_absent(
        &self,
        r: &SecretRef,
        value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        let k = SecretKey::parse(r)?;
        if let Some(secret) = self.fetch(&k).await? {
            return extract(&secret, &k);
        }
        let secret = Secret {
            metadata: ObjectMeta {
                name: Some(k.name.to_owned()),
                labels: Some(self.labels()),
                ..ObjectMeta::default()
            },
            string_data: Some(BTreeMap::from([(
                k.key.to_owned(),
                value.expose_secret().to_string(),
            )])),
            ..Secret::default()
        };
        let created = tokio::time::timeout(
            K8S_API_TIMEOUT,
            self.api().create(&PostParams::default(), &secret),
        )
        .await
        .map_err(|_elapsed| timeout_error("creating", &k))?;
        match created {
            // The API returns the Secret as stored (`data`): use that, not the given value.
            Ok(stored) => {
                tracing::info!(secret_ref = %r, "created secret");
                extract(&stored, &k)
            }
            // Another replica created it first: use its value.
            Err(kube::Error::Api(err)) if err.code == 409 => self.get(r).await,
            Err(err) => Err(SecretError::Backend(err.to_string())),
        }
    }

    #[instrument(skip(self, value), fields(secret_ref = %r))]
    async fn replace(&self, r: &SecretRef, value: &SecretString) -> Result<(), SecretError> {
        let k = SecretKey::parse(r)?;
        let mut secret = self
            .fetch(&k)
            .await?
            .ok_or_else(|| SecretError::NotFound(r.clone()))?;
        // `string_data` is write-only and wins over `data`, so only `data` is edited. The fetched
        // `resourceVersion` makes a concurrent change fail with a conflict instead of being lost.
        let slot = secret
            .data
            .as_mut()
            .and_then(|data| data.get_mut(k.key))
            .ok_or_else(|| SecretError::NotFound(r.clone()))?;
        *slot = ByteString(value.expose_secret().as_bytes().to_vec());
        self.write(&k, &secret).await?;
        tracing::info!(secret_ref = %r, "replaced secret");
        Ok(())
    }

    #[instrument(skip(self), fields(secret_ref = %r))]
    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError> {
        let k = SecretKey::parse(r)?;
        let Some(mut secret) = self.fetch(&k).await? else {
            return Ok(());
        };
        let Some(data) = secret.data.as_mut() else {
            return Ok(());
        };
        if data.remove(k.key).is_none() {
            return Ok(());
        }
        if data.is_empty() {
            self.delete_secret(&k, &secret).await?;
        } else {
            self.write(&k, &secret).await?;
        }
        tracing::info!(secret_ref = %r, "deleted secret value");
        Ok(())
    }
}

/// The Secret name and key a `k8s://` reference addresses.
struct SecretKey<'a> {
    reference: &'a SecretRef,
    name: &'a str,
    key: &'a str,
}

impl<'a> SecretKey<'a> {
    /// Checks that `reference` is `k8s://<secret>/<key>` before any API call.
    fn parse(reference: &'a SecretRef) -> Result<Self, SecretError> {
        let invalid = |reason: &str| SecretError::InvalidReference {
            reference: reference.clone(),
            reason: reason.into(),
        };
        let segments: Vec<&str> = reference.segments().collect();
        let (&[name, key], "k8s", None) =
            (segments.as_slice(), reference.scheme(), reference.field())
        else {
            return Err(invalid(REFERENCE_FORM));
        };
        if !is_dns_subdomain(name) {
            return Err(invalid(
                "the Secret name must be a lower case DNS subdomain",
            ));
        }
        if key.len() > MAX_KEY_CHARS {
            return Err(invalid("the key must be at most 253 characters"));
        }
        Ok(Self {
            reference,
            name,
            key,
        })
    }
}

fn timeout_error(action: &str, k: &SecretKey<'_>) -> SecretError {
    SecretError::Backend(format!("timeout {action} secret `{}`", k.reference))
}

/// Extracts the value of the key from `data` (base64 encoded `ByteString` in `k8s_openapi`).
fn extract(secret: &Secret, k: &SecretKey<'_>) -> Result<SecretString, SecretError> {
    let byte_str = secret
        .data
        .as_ref()
        .and_then(|data| data.get(k.key))
        .ok_or_else(|| SecretError::NotFound(k.reference.clone()))?;
    let s = String::from_utf8(byte_str.0.clone())
        .map_err(|e| SecretError::Backend(format!("secret value is not UTF-8: {e}")))?;
    Ok(SecretString::from(s))
}

#[cfg(test)]
mod tests;
