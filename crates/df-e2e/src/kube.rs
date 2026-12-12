//! Reads what the control plane created in the sandbox namespace, through `kubectl`. Read only.

use anyhow::{Context, Result, ensure};

use crate::E2eEnv;

/// The namespace of sandboxes and task volumes (`sandboxNamespace.name` in `deploy/values-e2e.yaml`).
pub const SANDBOX_NAMESPACE: &str = "dark-factory-sandboxes";

/// Upper bound of one `kubectl` call: the API server answers a list at once, or not at all.
const KUBECTL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The volume claims (`PersistentVolumeClaim`) of task `task_key` in the sandbox namespace, by their label
/// `dark-factory.io/task-key`. A read-only workspace (a chat) has none.
pub async fn volume_claims_of(env: &E2eEnv, task_key: &str) -> Result<Vec<String>> {
    let output = tokio::time::timeout(
        KUBECTL_TIMEOUT,
        tokio::process::Command::new("kubectl")
            .args(["--context", &env.kube_context, "-n", SANDBOX_NAMESPACE])
            .args(["--request-timeout", "20s", "get", "pvc", "-o", "name", "-l"])
            .arg(format!("dark-factory.io/task-key={task_key}"))
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("kubectl get pvc did not answer in time")?
    .context("run kubectl")?;
    ensure!(
        output.status.success(),
        "kubectl get pvc: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}
