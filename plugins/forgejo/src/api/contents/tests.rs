use std::cell::RefCell;
use std::collections::HashMap;

use base64::Engine as _;
use serde_json::{Value, json};

use super::*;
use crate::api::{Request, Response};
use forge_common::log::StderrLog;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// Answers by path with query (404 for anything unknown) and records the requests.
#[derive(Default)]
struct Routes {
    responses: RefCell<HashMap<String, Response>>,
    requests: RefCell<Vec<Request>>,
}

impl Transport for &Routes {
    fn send(&self, request: Request) -> Result<Response, Error> {
        let path = request.path.clone();
        self.requests.borrow_mut().push(request);
        let found = self.responses.borrow().get(&path).cloned();
        Ok(found
            .unwrap_or_else(|| json_response(404, &json!({"message": format!("no route {path}")}))))
    }
}

impl Routes {
    fn get(&self, path: &str, body: &Value) {
        self.responses
            .borrow_mut()
            .insert(path.to_string(), json_response(200, body));
    }

    fn paths(&self) -> Vec<String> {
        self.requests
            .borrow()
            .iter()
            .map(|r| r.path.clone())
            .collect()
    }
}

fn json_response(status: u16, body: &Value) -> Response {
    Response {
        status,
        retry_after: None,
        body: body.to_string().into_bytes(),
    }
}

fn repo() -> RepoRef {
    RepoRef {
        owner: "o".into(),
        name: "r".into(),
    }
}

fn forgejo(routes: &Routes) -> Forgejo<&Routes, StderrLog> {
    Forgejo::new(routes, StderrLog, Vec::new())
}

fn main_branch() -> Revision {
    Revision::Branch("main".into())
}

/// `main` points at [`SHA`].
fn with_main(routes: &Routes) {
    routes.get(
        "/api/v1/repos/o/r/branches/main",
        &json!({"name": "main", "commit": {"id": SHA}}),
    );
}

fn contents_path(path: &str) -> String {
    format!("/api/v1/repos/o/r/contents{path}?ref={SHA}")
}

fn item(name: &str, dir: &str, kind: &str, size: u64) -> Value {
    json!({
        "name": name, "path": if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") },
        "type": kind, "size": size, "sha": format!("sha-{name}"),
        "target": null, "submodule_git_url": null, "content": null
    })
}

fn file_json(content: &[u8], size: u64) -> Value {
    json!({
        "name": "x.png", "path": "img/x.png", "type": "file", "size": size, "sha": "blob-sha",
        "encoding": "base64",
        "content": base64::engine::general_purpose::STANDARD.encode(content)
    })
}

#[test]
fn a_branch_resolves_to_its_commit_and_the_read_uses_that_commit() -> anyhow::Result<()> {
    let routes = Routes::default();
    with_main(&routes);
    routes.get(&contents_path("/.dark-factory"), &json!([]));

    let listing = forgejo(&routes).list(&repo(), &main_branch(), ".dark-factory")?;

    assert_eq!(listing.commit, SHA);
    assert_eq!(
        routes.paths(),
        [
            "/api/v1/repos/o/r/branches/main".to_string(),
            contents_path("/.dark-factory")
        ]
    );
    Ok(())
}

#[test]
fn a_tag_resolves_through_the_tags_endpoint() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.get(
        "/api/v1/repos/o/r/tags/v1.0",
        &json!({"name": "v1.0", "commit": {"sha": SHA}}),
    );
    routes.get(&contents_path("/README.md"), &file_json(b"hi", 2));

    let file = forgejo(&routes).get_file(&repo(), &Revision::Tag("v1.0".into()), "README.md")?;

    assert_eq!(file.commit, SHA);
    assert!(matches!(file.blob, Blob::File(b) if b == b"hi"));
    Ok(())
}

#[test]
fn a_commit_is_looked_up_to_name_the_full_sha() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.get(
        "/api/v1/repos/o/r/git/commits/0123456",
        &json!({"sha": SHA}),
    );
    routes.get(&contents_path("/README.md"), &file_json(b"hi", 2));

    let file =
        forgejo(&routes).get_file(&repo(), &Revision::Commit("0123456".into()), "README.md")?;

    assert_eq!(file.commit, SHA);
    Ok(())
}

#[test]
fn an_unknown_branch_is_not_found_and_reads_nothing() {
    let routes = Routes::default();

    let result = forgejo(&routes).get_file(
        &repo(),
        &Revision::Branch("does-not-exist".into()),
        "README.md",
    );

    assert!(matches!(result, Err(Error::NotFound(_))), "{result:?}");
    assert_eq!(routes.paths().len(), 1);
}

#[test]
fn a_branch_with_a_slash_keeps_it_and_a_path_is_encoded_per_segment() -> anyhow::Result<()> {
    let routes = Routes::default();
    routes.get(
        "/api/v1/repos/o/r/branches/feature/x",
        &json!({"commit": {"id": SHA}}),
    );
    routes.get(&contents_path("/my%20dir/a%23b.md"), &file_json(b"", 0));

    forgejo(&routes).get_file(
        &repo(),
        &Revision::Branch("feature/x".into()),
        "my dir/a#b.md",
    )?;
    Ok(())
}

#[test]
fn the_root_listing_has_kinds_sizes_object_ids_and_is_sorted_by_name() -> anyhow::Result<()> {
    let routes = Routes::default();
    with_main(&routes);
    routes.get(
        &contents_path(""),
        &json!([
            item("src", "", "dir", 0),
            item("vendor", "", "submodule", 0),
            item("README.md", "", "file", 5),
            item("link", "", "symlink", 9),
        ]),
    );

    let listing = forgejo(&routes).list(&repo(), &main_branch(), "")?;

    let entries: Vec<_> = listing
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.size, e.sha.as_str()))
        .collect();
    assert_eq!(
        entries,
        [
            ("README.md", EntryKind::File, Some(5), "sha-README.md"),
            ("link", EntryKind::Symlink, None, "sha-link"),
            ("src", EntryKind::Dir, None, "sha-src"),
            ("vendor", EntryKind::Submodule, None, "sha-vendor"),
        ]
    );
    assert!(!listing.truncated);
    Ok(())
}

#[test]
fn a_directory_of_1500_entries_is_cut_at_1000_and_truncated() -> anyhow::Result<()> {
    let routes = Routes::default();
    with_main(&routes);
    let items: Vec<_> = (0..1500)
        .map(|i| item(&format!("f{i:04}"), "d", "file", 1))
        .collect();
    routes.get(&contents_path("/d"), &Value::Array(items));

    let listing = forgejo(&routes).list(&repo(), &main_branch(), "d")?;

    assert_eq!(listing.entries.len(), 1000);
    assert_eq!(listing.entries[999].name, "f0999");
    assert!(listing.truncated);
    Ok(())
}

#[test]
fn listing_a_file_path_is_invalid_input() {
    let routes = Routes::default();
    with_main(&routes);
    routes.get(&contents_path("/README.md"), &file_json(b"hi", 2));

    let result = forgejo(&routes).list(&repo(), &main_branch(), "README.md");

    assert!(matches!(result, Err(Error::InvalidInput(_))), "{result:?}");
}

#[test]
fn a_binary_file_is_returned_byte_for_byte_with_size_and_blob_sha() -> anyhow::Result<()> {
    let routes = Routes::default();
    with_main(&routes);
    let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff];
    routes.get(&contents_path("/img/x.png"), &file_json(&png, 10));

    let file = forgejo(&routes).get_file(&repo(), &main_branch(), "img/x.png")?;

    assert!(matches!(&file.blob, Blob::File(b) if b == &png));
    assert_eq!((file.size, file.sha.as_str()), (10, "blob-sha"));
    Ok(())
}

#[test]
fn a_symlink_returns_its_target_and_a_submodule_a_marker() -> anyhow::Result<()> {
    let routes = Routes::default();
    with_main(&routes);
    routes.get(
        &contents_path("/link"),
        &json!({"name": "link", "path": "link", "type": "symlink", "size": 9, "sha": "s1",
                "target": "../secret", "content": null}),
    );
    routes.get(
        &contents_path("/vendor"),
        &json!({"name": "vendor", "path": "vendor", "type": "submodule", "size": 0, "sha": "s2",
                "submodule_git_url": "https://git/x.git", "content": null}),
    );
    let forgejo = forgejo(&routes);

    let link = forgejo.get_file(&repo(), &main_branch(), "link")?;
    let sub = forgejo.get_file(&repo(), &main_branch(), "vendor")?;

    assert!(matches!(link.blob, Blob::Symlink(t) if t == "../secret"));
    assert!(matches!(sub.blob, Blob::Submodule));
    Ok(())
}

#[test]
fn a_file_over_one_mib_is_too_large_without_decoding_its_content() {
    let routes = Routes::default();
    with_main(&routes);
    // The content is not valid base64: decoding it would fail differently.
    routes.get(
        &contents_path("/big.bin"),
        &json!({"type": "file", "size": 2_097_152, "sha": "s", "content": "!!!", "encoding": "base64"}),
    );

    let result = forgejo(&routes).get_file(&repo(), &main_branch(), "big.bin");

    assert!(
        matches!(result, Err(Error::TooLarge(2_097_152))),
        "{result:?}"
    );
}

#[test]
fn a_file_of_exactly_one_mib_is_returned() -> anyhow::Result<()> {
    let routes = Routes::default();
    with_main(&routes);
    let bytes = vec![7u8; 1024 * 1024];
    routes.get(&contents_path("/at-limit"), &file_json(&bytes, 1024 * 1024));

    let file = forgejo(&routes).get_file(&repo(), &main_branch(), "at-limit")?;

    assert!(matches!(file.blob, Blob::File(b) if b.len() == 1024 * 1024));
    Ok(())
}

#[test]
fn reading_a_directory_path_is_invalid_input() {
    let routes = Routes::default();
    with_main(&routes);
    routes.get(
        &contents_path("/src"),
        &json!([item("a.rs", "src", "file", 1)]),
    );

    let result = forgejo(&routes).get_file(&repo(), &main_branch(), "src");

    assert!(matches!(result, Err(Error::InvalidInput(_))), "{result:?}");
}

#[test]
fn a_missing_path_is_not_found() {
    let routes = Routes::default();
    with_main(&routes);

    let result = forgejo(&routes).get_file(&repo(), &main_branch(), "nope");

    assert!(matches!(result, Err(Error::NotFound(_))), "{result:?}");
}
