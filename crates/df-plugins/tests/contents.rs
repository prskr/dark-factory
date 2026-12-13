//! Repository contents through the host, with the test-probe plugin (scenarios of
//! `repository-contents` and the capability scenarios of `plugin-host`).

mod common;

use std::time::Duration;

use df_core::{
    ForgeClient, IntegrationError, MAX_REPO_FILE_BYTES, ProjectId, RepoContent, RepoEntryKind,
    Revision,
};
use df_plugins::{PluginEngine, PluginHost};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MIB: usize = 1024 * 1024;

fn main_branch() -> Revision {
    Revision::Branch("main".into())
}

fn client(component: &[u8], server: &MockServer) -> anyhow::Result<common::Client> {
    common::client(
        component,
        &format!("{}/o/r.git", server.uri()),
        Duration::from_secs(30),
        64 * MIB,
    )
}

async fn forge_answering_200() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    server
}

async fn requests_made(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}

// plugin-host, scenarios "Forge plugin" (probe stands in for the forge components, which have
// their own tests) and "Plugin without contents".
#[test]
fn only_the_plugin_exporting_contents_reports_the_capability() -> anyhow::Result<()> {
    let load = |component: &[u8]| {
        PluginHost::from_bytes(
            &PluginEngine::new()?,
            "probe",
            component,
            Duration::from_secs(30),
            64 * MIB,
        )
    };

    let with = load(&common::probe())?.capabilities();
    let without = load(&common::probe_core())?.capabilities();

    assert!(with.contents);
    assert!(without.pull_requests && !without.contents);
    Ok(())
}

// plugin-host, scenario "Plugin with only contents".
#[test]
fn a_component_exporting_only_contents_fails_to_load_for_lack_of_a_forge_capability() {
    let result = PluginHost::from_bytes(
        &PluginEngine::new().expect("engine"),
        "contents-only",
        &common::probe_contents_only(),
        Duration::from_secs(30),
        64 * MIB,
    );

    assert!(
        matches!(result, Err(df_plugins::LoadError::NoCapability)),
        "{:?}",
        result.err()
    );
}

// repository-contents, scenario "Hidden path read".
#[tokio::test]
async fn a_hidden_path_is_read_like_any_other() -> anyhow::Result<()> {
    let server = forge_answering_200().await;

    let file = client(&common::probe(), &server)?
        .read_repo_file(
            &ProjectId::new(),
            &main_branch(),
            ".dark-factory/config.toml",
        )
        .await?;

    assert_eq!(file.content, RepoContent::File(b"secret".to_vec()));
    Ok(())
}

// plugin-host, scenario "Forge plugin" for the real components.
#[test]
fn the_forgejo_and_github_components_report_contents() -> anyhow::Result<()> {
    let engine = PluginEngine::new()?;
    for (name, component) in [("forgejo", common::forgejo()), ("github", common::github())] {
        let host =
            PluginHost::from_bytes(&engine, name, &component, Duration::from_secs(30), 64 * MIB)?;
        assert!(host.capabilities().contents, "{name}");
    }
    Ok(())
}

// repository-contents, scenario "Project read": the plugin gets the project's repository.
#[tokio::test]
async fn a_read_reaches_the_repository_of_the_project() -> anyhow::Result<()> {
    let server = forge_answering_200().await;
    let client = client(&common::probe(), &server)?;

    let listing = client
        .list_repo_dir(&ProjectId::new(), &main_branch(), "")
        .await?;
    let file = client
        .read_repo_file(&ProjectId::new(), &Revision::Tag("v1".into()), "README.md")
        .await?;

    assert_eq!(listing.commit, "o/r@main");
    assert_eq!(file.commit, "o/r@v1");
    Ok(())
}

// repository-contents, scenarios "Root listing" and "Symlink and submodule entries" at the
// boundary.
#[tokio::test]
async fn a_listing_converts_entries_with_kinds_sizes_and_object_ids() -> anyhow::Result<()> {
    let server = forge_answering_200().await;

    let listing = client(&common::probe(), &server)?
        .list_repo_dir(&ProjectId::new(), &main_branch(), "")
        .await?;

    let kinds: Vec<_> = listing
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.size))
        .collect();
    assert_eq!(
        kinds,
        [
            ("README.md", RepoEntryKind::File, Some(5)),
            ("at-limit", RepoEntryKind::File, Some(MIB as u64)),
            ("big", RepoEntryKind::File, Some(MIB as u64 + 1)),
            ("link", RepoEntryKind::Symlink, None),
            ("src", RepoEntryKind::Dir, None),
            ("vendor", RepoEntryKind::Submodule, None),
        ]
    );
    assert_eq!(listing.entries[0].sha, "sha-README.md");
    assert!(!listing.truncated);
    Ok(())
}

#[tokio::test]
async fn files_symlinks_and_submodules_are_converted() -> anyhow::Result<()> {
    let server = forge_answering_200().await;
    let client = client(&common::probe(), &server)?;
    let project = ProjectId::new();
    let rev = main_branch();

    let file = client.read_repo_file(&project, &rev, "README.md").await?;
    let link = client.read_repo_file(&project, &rev, "link").await?;
    let sub = client.read_repo_file(&project, &rev, "vendor").await?;

    assert_eq!(file.content, RepoContent::File(b"hello".to_vec()));
    assert_eq!((file.size, file.sha.as_str()), (5, "sha-README.md"));
    assert_eq!(link.content, RepoContent::Symlink("../secret".into()));
    assert_eq!(sub.content, RepoContent::Submodule);
    Ok(())
}

#[tokio::test]
async fn plugin_errors_not_found_and_invalid_input_reach_the_caller() -> anyhow::Result<()> {
    let server = forge_answering_200().await;
    let client = client(&common::probe(), &server)?;
    let project = ProjectId::new();
    let rev = main_branch();

    let missing = client.read_repo_file(&project, &rev, "nope").await;
    let directory = client.read_repo_file(&project, &rev, "src").await;
    let file_listed = client.list_repo_dir(&project, &rev, "README.md").await;

    assert!(matches!(missing, Err(IntegrationError::NotFound(_))));
    assert!(matches!(directory, Err(IntegrationError::InvalidInput(_))));
    assert!(matches!(
        file_listed,
        Err(IntegrationError::InvalidInput(_))
    ));
    Ok(())
}

// repository-contents, scenarios "Large file" (host check: the probe returns 1 MiB + 1 bytes
// without `too-large`) and "File at the limit".
#[tokio::test]
async fn the_host_rejects_plugin_content_over_one_mib_and_keeps_exactly_one_mib()
-> anyhow::Result<()> {
    let server = forge_answering_200().await;
    let client = client(&common::probe(), &server)?;
    let project = ProjectId::new();
    let rev = main_branch();

    let big = client.read_repo_file(&project, &rev, "big").await;
    let at_limit = client.read_repo_file(&project, &rev, "at-limit").await?;

    assert_eq!(
        big.unwrap_err(),
        IntegrationError::TooLarge(MAX_REPO_FILE_BYTES + 1)
    );
    assert_eq!(at_limit.size, MAX_REPO_FILE_BYTES);
    Ok(())
}

// repository-contents, scenario "Parent segment"; the other forms of the requirement too.
#[tokio::test]
async fn a_path_that_leaves_the_repository_is_rejected_before_any_request() -> anyhow::Result<()> {
    let server = forge_answering_200().await;
    let client = client(&common::probe(), &server)?;
    let project = ProjectId::new();
    let rev = main_branch();

    for bad in [".dark-factory/../secrets.env", "/etc/passwd", "a\\b", ".."] {
        let read = client.read_repo_file(&project, &rev, bad).await;
        let list = client.list_repo_dir(&project, &rev, bad).await;
        assert!(
            matches!(read, Err(IntegrationError::InvalidInput(_))),
            "read `{bad}`: {read:?}"
        );
        assert!(
            matches!(list, Err(IntegrationError::InvalidInput(_))),
            "list `{bad}`: {list:?}"
        );
    }

    assert_eq!(requests_made(&server).await, 0);
    Ok(())
}

#[tokio::test]
async fn a_revision_name_with_a_parent_segment_is_rejected_before_any_request() -> anyhow::Result<()>
{
    let server = forge_answering_200().await;
    let client = client(&common::probe(), &server)?;
    let project = ProjectId::new();

    let read = client
        .read_repo_file(&project, &Revision::Branch("../../x".into()), "README.md")
        .await;
    let list = client
        .list_repo_dir(&project, &Revision::Tag("a/../b".into()), "")
        .await;

    assert!(
        matches!(read, Err(IntegrationError::InvalidInput(_))),
        "{read:?}"
    );
    assert!(
        matches!(list, Err(IntegrationError::InvalidInput(_))),
        "{list:?}"
    );
    assert_eq!(requests_made(&server).await, 0);
    Ok(())
}

#[tokio::test]
async fn a_name_that_merely_contains_dots_is_a_valid_path() -> anyhow::Result<()> {
    let server = forge_answering_200().await;

    let read = client(&common::probe(), &server)?
        .read_repo_file(&ProjectId::new(), &main_branch(), "a..b/..c")
        .await;

    assert!(
        matches!(read, Err(IntegrationError::NotFound(_))),
        "{read:?}"
    );
    Ok(())
}

// repository-contents, scenario "Plugin without contents"; plugin-host, "Plugin without contents".
#[tokio::test]
async fn a_plugin_without_contents_makes_every_read_unsupported_without_a_request()
-> anyhow::Result<()> {
    let server = forge_answering_200().await;
    let client = client(&common::probe_core(), &server)?;
    let project = ProjectId::new();

    let list = client.list_repo_dir(&project, &main_branch(), "").await;
    let read = client
        .read_repo_file(&project, &main_branch(), "README.md")
        .await;

    for result in [list.map(drop), read.map(drop)] {
        assert!(
            matches!(&result, Err(IntegrationError::Unsupported(m)) if m.contains("repository reads")),
            "{result:?}"
        );
    }
    assert_eq!(requests_made(&server).await, 0);
    Ok(())
}

#[tokio::test]
async fn a_plugin_without_contents_is_unsupported_even_when_its_token_is_unavailable()
-> anyhow::Result<()> {
    let server = forge_answering_200().await;
    let client =
        common::client_without_token(&common::probe_core(), &format!("{}/o/r.git", server.uri()))?;
    let project = ProjectId::new();

    let list = client.list_repo_dir(&project, &main_branch(), "").await;
    let read = client
        .read_repo_file(&project, &main_branch(), "README.md")
        .await;

    for result in [list.map(drop), read.map(drop)] {
        assert!(
            matches!(&result, Err(IntegrationError::Unsupported(_))),
            "{result:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_rate_limited_read_is_retried() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/contents"))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/contents"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let file = client(&common::probe(), &server)?
        .read_repo_file(&ProjectId::new(), &main_branch(), "README.md")
        .await?;

    assert_eq!(file.size, 5);
    assert_eq!(requests_made(&server).await, 2);
    Ok(())
}
