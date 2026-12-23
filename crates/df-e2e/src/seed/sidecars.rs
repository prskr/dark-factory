//! The projects of the sidecar tests, one per sidecar shape, each with the one sidecar `tools`.
//! The sidecar runs the test project image: `fake-acp-agent --serve-sidecar`.

use anyhow::{Context, Result};
use df_core::ProjectId;
use df_core::sidecar::{SidecarFileEntry, SidecarMcpEndpoint, SidecarSpec, StartProbe};
use df_db::PgPool;
use df_db::catalog::Actor;
use df_db::projects::sidecars;
use uuid::Uuid;

use super::{ensure_project, project_input};
use crate::data;

/// Seconds a probe that cannot pass is given: well below the connect timeout of a run.
const FAILING_PROBE_SECONDS: u32 = 20;
/// A port of the sidecar of `SP` that nothing listens on.
const UNUSED_PORT: u16 = 9999;

/// Creates the sidecar projects and their sidecars when missing.
pub(super) async fn ensure(pool: &PgPool, actor: Actor<'_>, credential: Uuid) -> Result<()> {
    for (key, name, repository, spec) in projects() {
        let script = data::adapter_command(data::SIDECAR_SCRIPT);
        let url = data::repo_url_of(repository);
        let wanted = project_input(
            key,
            name,
            &url,
            None,
            data::PROJECT_IMAGE,
            script,
            credential,
        );
        let project = ProjectId::from_uuid(ensure_project(pool, actor, &wanted, &[]).await?);
        if sidecars::list(pool, project).await? != [spec.clone()] {
            sidecars::insert(pool, actor, project, &spec)
                .await
                .with_context(|| format!("add the sidecar of project {key}"))?;
        }
    }
    Ok(())
}

/// The test sidecar listening on `host`, with its MCP server.
fn test_sidecar(host: &str) -> SidecarSpec {
    let mut spec = SidecarSpec::new(data::SIDECAR_NAME, data::PROJECT_IMAGE);
    spec.command = [
        data::FAKE_AGENT,
        "--serve-sidecar",
        &format!("{host}:{}", data::SIDECAR_MCP_PORT),
    ]
    .map(str::to_owned)
    .to_vec();
    spec.ports = vec![data::SIDECAR_MCP_PORT];
    spec.mcp = Some(SidecarMcpEndpoint {
        port: data::SIDECAR_MCP_PORT,
        path: "/mcp".to_owned(),
    });
    spec
}

fn file_sidecar(path: &str) -> SidecarSpec {
    let mut spec = test_sidecar("0.0.0.0");
    spec.files = vec![SidecarFileEntry {
        path: path.to_owned(),
        mount: data::SIDECAR_CONFIG_MOUNT.to_owned(),
        executable: false,
    }];
    spec
}

/// Key, name, repository and sidecar of every sidecar project.
fn projects() -> [(&'static str, &'static str, &'static str, SidecarSpec); 7] {
    let mut full = test_sidecar("0.0.0.0");
    full.command.extend([
        "--sidecar-tcp".to_owned(),
        format!("0.0.0.0:{}", data::SIDECAR_TCP_PORT),
    ]);
    full.ports.push(data::SIDECAR_TCP_PORT);
    full.shared_dir = true;
    full.scratch_path = Some(data::SIDECAR_SCRATCH_PATH.to_owned());

    let mut wrong_image = test_sidecar("0.0.0.0");
    data::SIDECAR_WRONG_IMAGE.clone_into(&mut wrong_image.image);

    let mut wrong_port = test_sidecar("0.0.0.0");
    wrong_port.ports.push(UNUSED_PORT);
    wrong_port.start_probe = Some(StartProbe::Tcp { port: UNUSED_PORT });
    wrong_port.start_timeout_seconds = FAILING_PROBE_SECONDS;

    let mut loopback = test_sidecar("127.0.0.1");
    loopback.start_timeout_seconds = FAILING_PROBE_SECONDS;

    let mut exits = test_sidecar("0.0.0.0");
    exits.command = ["/bin/sh", "-c", "exit 1"].map(str::to_owned).to_vec();

    let demo = data::FORGE_REPO;
    let files = data::FORGE_SIDECAR_REPO;
    [
        (data::SIDECAR_PROJECT_KEY, "Sidecars", demo, full),
        (
            data::SIDECAR_WRONG_IMAGE_PROJECT_KEY,
            "Sidecar Image",
            demo,
            wrong_image,
        ),
        (
            data::SIDECAR_WRONG_PORT_PROJECT_KEY,
            "Sidecar Probe",
            demo,
            wrong_port,
        ),
        (
            data::SIDECAR_LOOPBACK_PROJECT_KEY,
            "Sidecar Loopback",
            demo,
            loopback,
        ),
        (data::SIDECAR_EXIT_PROJECT_KEY, "Sidecar Exit", demo, exits),
        (
            data::SIDECAR_FILES_PROJECT_KEY,
            "Sidecar Files",
            files,
            file_sidecar(data::SIDECAR_CONFIG_PATH),
        ),
        (
            data::SIDECAR_MISSING_FILE_PROJECT_KEY,
            "Sidecar Missing File",
            files,
            file_sidecar(data::SIDECAR_MISSING_PATH),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use df_core::sidecar::validate_project;

    use super::*;

    #[test]
    fn every_seeded_sidecar_is_a_valid_definition() {
        for (key, _, _, spec) in projects() {
            assert_eq!(spec.validate(), Vec::new(), "{key}");
            assert_eq!(validate_project(&[spec]), Vec::new(), "{key}");
        }
    }
}
