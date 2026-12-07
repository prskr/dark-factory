//! Reads Kubernetes Secrets of the release namespace through `kubectl`, so a test can open what the
//! control plane sealed with a data key (`df-db-key-<id>`). Read only.

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use df_core::{SecretError, SecretRef, SecretStore};
use secrecy::SecretString;

/// The Secrets of `namespace` in the kube context `context` (`E2E_KUBE_CONTEXT`,
/// `E2E_NAMESPACE`).
pub struct KubectlSecrets {
    pub context: String,
    pub namespace: String,
}

impl KubectlSecrets {
    /// Creates the Secret `name` with the one key `key` in the release namespace (the e2e tests
    /// use it for the client secret of an OAuth application they register). It fails when the
    /// Secret exists.
    pub async fn create(&self, name: &str, key: &str, value: &str) -> anyhow::Result<()> {
        let output = tokio::process::Command::new("kubectl")
            .args(["--context", &self.context, "-n", &self.namespace])
            .args(["create", "secret", "generic", name])
            .arg(format!("--from-literal={key}={value}"))
            .output()
            .await
            .map_err(|error| anyhow::anyhow!("run kubectl: {error}"))?;
        anyhow::ensure!(
            output.status.success(),
            "kubectl create secret {name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }
}

#[async_trait]
impl SecretStore for KubectlSecrets {
    fn check(&self, r: &SecretRef) -> Result<(), SecretError> {
        if r.scheme() == "k8s" {
            Ok(())
        } else {
            Err(SecretError::InvalidReference {
                reference: r.clone(),
                reason: "only `k8s` references".into(),
            })
        }
    }

    async fn get(&self, r: &SecretRef) -> Result<SecretString, SecretError> {
        self.check(r)?;
        let mut segments = r.segments();
        let (Some(name), Some(key)) = (segments.next(), segments.next()) else {
            return Err(SecretError::NotFound(r.clone()));
        };
        let output = tokio::process::Command::new("kubectl")
            .args(["--context", &self.context, "-n", &self.namespace])
            .args(["get", "secret", name, "-o"])
            .arg(format!("jsonpath={{.data.{key}}}"))
            .output()
            .await
            .map_err(|error| SecretError::Backend(format!("run kubectl: {error}")))?;
        if !output.status.success() || output.stdout.is_empty() {
            return Err(SecretError::NotFound(r.clone()));
        }
        let bytes = STANDARD
            .decode(&output.stdout)
            .map_err(|error| SecretError::Backend(format!("decode the Secret: {error}")))?;
        String::from_utf8(bytes)
            .map(SecretString::from)
            .map_err(|error| SecretError::Backend(format!("the Secret is not text: {error}")))
    }

    async fn create_if_absent(
        &self,
        r: &SecretRef,
        _value: &SecretString,
    ) -> Result<SecretString, SecretError> {
        self.get(r).await
    }

    async fn replace(&self, r: &SecretRef, _value: &SecretString) -> Result<(), SecretError> {
        Err(SecretError::InvalidReference {
            reference: r.clone(),
            reason: "read only".into(),
        })
    }

    async fn delete(&self, r: &SecretRef) -> Result<(), SecretError> {
        Err(SecretError::InvalidReference {
            reference: r.clone(),
            reason: "read only".into(),
        })
    }
}
