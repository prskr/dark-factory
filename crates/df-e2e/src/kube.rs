//! Reads what the control plane created in the sandbox namespace, through `kubectl`. Read only.

use std::process::Stdio;

use anyhow::{Context, Result, bail, ensure};
use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout};

use crate::E2eEnv;
use crate::wait::RUN_TIMEOUT;

/// The namespace of sandboxes and task volumes (`sandboxNamespace.name` in `deploy/values-e2e.yaml`).
pub const SANDBOX_NAMESPACE: &str = "dark-factory-sandboxes";

/// Upper bound of one `kubectl` call: the API server answers a list at once, or not at all.
const KUBECTL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// One change of an object of a run in the sandbox namespace, as [`Watch`] saw it.
#[derive(Debug)]
pub struct Change {
    /// `ADDED`, `MODIFIED` or `DELETED`.
    pub kind: String,
    /// The object's `resourceVersion`: ordered across the objects of the cluster.
    pub version: u64,
    pub task_key: String,
    /// The phase of a pod; empty for other objects.
    pub phase: String,
}

/// A `kubectl get --watch` of one resource of the sandbox namespace, for the objects of runs.
#[derive(Debug)]
pub struct Watch {
    lines: Lines<BufReader<ChildStdout>>,
    /// Killed when the watch is dropped.
    _kubectl: Child,
}

impl Watch {
    pub fn start(env: &E2eEnv, resource: &str) -> Result<Self> {
        let columns = "{.type} {.object.metadata.resourceVersion} \
                       {.object.metadata.labels.dark-factory\\.io/task-key} {.object.status.phase}{\"\\n\"}";
        let mut kubectl = tokio::process::Command::new("kubectl")
            .args(["--context", &env.kube_context, "-n", SANDBOX_NAMESPACE])
            .args(["get", resource, "-l", "dark-factory.io/run-id"])
            .args(["--watch", "--output-watch-events", "-o"])
            .arg(format!("jsonpath={columns}"))
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("watch {resource}"))?;
        let stdout = kubectl.stdout.take().context("the output of kubectl")?;
        Ok(Self {
            lines: BufReader::new(stdout).lines(),
            _kubectl: kubectl,
        })
    }

    /// The next change of an object of task `task_key` that `matches`.
    pub async fn next_of(
        &mut self,
        task_key: &str,
        matches: impl Fn(&Change) -> bool,
    ) -> Result<Change> {
        let next = async {
            while let Some(line) = self.lines.next_line().await? {
                let mut columns = line.split(' ');
                let mut column = || columns.next().unwrap_or_default().to_owned();
                let change = Change {
                    kind: column(),
                    version: column().parse().context("a resource version")?,
                    task_key: column(),
                    phase: column(),
                };
                if change.task_key == task_key && matches(&change) {
                    return Ok(change);
                }
            }
            bail!("kubectl ended the watch")
        };
        tokio::time::timeout(RUN_TIMEOUT, next)
            .await
            .with_context(|| format!("no matching change of task {task_key}"))?
    }
}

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
