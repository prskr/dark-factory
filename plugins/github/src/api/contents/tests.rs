//! Scenarios of the `github-integration` spec for `contents`, with recorded-style responses.

use base64::Engine as _;
use serde_json::{Value, json};

use super::super::Response;
use super::super::tests::{Fake, fake, github, reply};
use super::*;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const API: &str = "https://api.github.com/repos/o/r";

fn repo() -> RepoRef {
    RepoRef {
        owner: "o".into(),
        name: "r".into(),
    }
}

fn main_branch() -> Revision {
    Revision::Branch("main".into())
}

/// The plain-text answer of the `sha` media type.
fn sha_response() -> Response {
    Response {
        status: 200,
        body: SHA.as_bytes().to_vec(),
        ..Response::default()
    }
}

fn urls(fake: &Fake) -> Vec<String> {
    fake.requests
        .borrow()
        .iter()
        .map(|r| r.url.clone())
        .collect()
}

fn accept(fake: &Fake, index: usize) -> String {
    fake.requests.borrow()[index]
        .headers
        .iter()
        .find(|(n, _)| *n == "accept")
        .map(|(_, v)| v.clone())
        .expect("an accept header")
}

fn item(name: &str, dir: &str, kind: &str, size: u64) -> Value {
    json!({
        "name": name, "path": if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") },
        "type": kind, "size": size, "sha": format!("sha-{name}")
    })
}

fn file_json(path: &str, content: &[u8], size: u64) -> Value {
    json!({
        "name": path.rsplit('/').next(), "path": path, "type": "file", "size": size,
        "sha": "blob-sha", "encoding": "base64",
        "content": base64::engine::general_purpose::STANDARD.encode(content)
    })
}

// Scenarios "Revisions" of `repository-contents`: each kind is resolved first, with the `sha`
// media type, and the read then names that commit.
#[test]
fn a_branch_is_resolved_with_the_sha_media_type_before_the_read() -> anyhow::Result<()> {
    let fake = fake(vec![sha_response(), reply(200, json!([]))]);

    let listing = github(&fake, &[]).list(&repo(), &main_branch(), ".dark-factory")?;

    assert_eq!(listing.commit, SHA);
    assert_eq!(
        urls(&fake),
        [
            format!("{API}/commits/heads/main"),
            format!("{API}/contents/.dark-factory?ref={SHA}")
        ]
    );
    assert_eq!(accept(&fake, 0), "application/vnd.github.sha");
    Ok(())
}

#[test]
fn a_tag_and_a_commit_are_resolved_through_their_own_refs() -> anyhow::Result<()> {
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("README.md", b"hi", 2)),
        sha_response(),
        reply(200, file_json("README.md", b"hi", 2)),
    ]);
    let github = github(&fake, &[]);

    github.get_file(&repo(), &Revision::Tag("v1.0".into()), "README.md")?;
    let by_commit = github.get_file(&repo(), &Revision::Commit("0123456".into()), "README.md")?;

    assert_eq!(by_commit.commit, SHA);
    let resolved: Vec<_> = urls(&fake).into_iter().step_by(2).collect();
    assert_eq!(
        resolved,
        [
            format!("{API}/commits/tags/v1.0"),
            format!("{API}/commits/0123456")
        ]
    );
    Ok(())
}

#[test]
fn an_unknown_branch_is_not_found_whether_github_says_422_or_404() {
    for status in [422, 404] {
        let fake = fake(vec![reply(
            status,
            json!({"message": "No commit found for SHA: heads/nope"}),
        )]);

        let result =
            github(&fake, &[]).get_file(&repo(), &Revision::Branch("nope".into()), "README.md");

        assert!(
            matches!(result, Err(Error::NotFound(_))),
            "{status}: {result:?}"
        );
        assert_eq!(urls(&fake).len(), 1, "nothing is read");
    }
}

#[test]
fn a_branch_with_a_slash_keeps_it_and_a_path_is_encoded_per_segment() -> anyhow::Result<()> {
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("my dir/a#b.md", b"", 0)),
    ]);

    github(&fake, &[]).get_file(
        &repo(),
        &Revision::Branch("feature/x".into()),
        "my dir/a#b.md",
    )?;

    assert_eq!(
        urls(&fake),
        [
            format!("{API}/commits/heads/feature/x"),
            format!("{API}/contents/my%20dir/a%23b.md?ref={SHA}")
        ]
    );
    Ok(())
}

#[test]
fn the_root_listing_has_kinds_sizes_object_ids_and_is_sorted_by_name() -> anyhow::Result<()> {
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!([
                item("src", "", "dir", 0),
                item("vendor", "", "submodule", 0),
                item("README.md", "", "file", 5),
                item("link", "", "symlink", 9),
            ]),
        ),
    ]);

    let listing = github(&fake, &[]).list(&repo(), &main_branch(), "")?;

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
    assert_eq!(urls(&fake)[1], format!("{API}/contents?ref={SHA}"));
    Ok(())
}

// Scenario "Directory above GitHub's listing limit".
#[test]
fn exactly_1000_entries_are_reported_truncated_and_999_are_not() -> anyhow::Result<()> {
    let listing_of = |count: usize| -> anyhow::Result<Listing> {
        let items: Vec<_> = (0..count)
            .map(|i| item(&format!("f{i:04}"), "d", "file", 1))
            .collect();
        let fake = fake(vec![sha_response(), reply(200, Value::Array(items))]);
        Ok(github(&fake, &[]).list(&repo(), &main_branch(), "d")?)
    };

    let full = listing_of(1000)?;
    let almost = listing_of(999)?;

    assert_eq!((full.entries.len(), full.truncated), (1000, true));
    assert_eq!((almost.entries.len(), almost.truncated), (999, false));
    Ok(())
}

#[test]
fn listing_a_file_path_is_invalid_input() {
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("README.md", b"hi", 2)),
    ]);

    let result = github(&fake, &[]).list(&repo(), &main_branch(), "README.md");

    assert!(matches!(result, Err(Error::InvalidInput(_))), "{result:?}");
}

#[test]
fn a_binary_file_is_read_as_the_object_media_type_byte_for_byte() -> anyhow::Result<()> {
    let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff];
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("img/x.png", &png, 10)),
    ]);

    let file = github(&fake, &[]).get_file(&repo(), &main_branch(), "img/x.png")?;

    assert!(matches!(&file.blob, Blob::File(b) if b == &png));
    assert_eq!(
        (file.size, file.sha.as_str(), file.commit.as_str()),
        (10, "blob-sha", SHA)
    );
    assert_eq!(accept(&fake, 1), "application/vnd.github.object+json");
    Ok(())
}

#[test]
fn a_symlink_to_a_directory_or_outside_the_repository_returns_its_target() -> anyhow::Result<()> {
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!({"name": "vendor", "path": "vendor", "type": "symlink", "size": 12,
                   "sha": "s1", "target": "third_party/"}),
        ),
    ]);

    let file = github(&fake, &[]).get_file(&repo(), &main_branch(), "vendor")?;

    assert!(matches!(file.blob, Blob::Symlink(t) if t == "third_party/"));
    assert_eq!(urls(&fake).len(), 2, "no further request");
    Ok(())
}

#[test]
fn a_submodule_is_a_marker_without_content() -> anyhow::Result<()> {
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!({"name": "ext", "path": "ext", "type": "submodule", "size": 0, "sha": "s2",
                   "submodule_git_url": "https://github.com/x/y.git"}),
        ),
    ]);

    let file = github(&fake, &[]).get_file(&repo(), &main_branch(), "ext")?;

    assert!(matches!(file.blob, Blob::Submodule));
    Ok(())
}

// Scenario "Symlink to a file in the repository": GitHub follows the link and describes the
// target file; the plugin finds the link in the parent listing and reads its blob.
#[test]
fn a_followed_symlink_is_detected_by_its_path_and_its_target_is_read_from_the_blob()
-> anyhow::Result<()> {
    let target_blob = base64::engine::general_purpose::STANDARD.encode("../README.md");
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("README.md", b"# the readme", 12)),
        reply(
            200,
            json!([
                item("link.md", "docs", "symlink", 12),
                item("a.md", "docs", "file", 1)
            ]),
        ),
        reply(
            200,
            json!({"content": target_blob, "encoding": "base64", "size": 12}),
        ),
    ]);

    let file = github(&fake, &[]).get_file(&repo(), &main_branch(), "docs/link.md")?;

    assert!(
        matches!(&file.blob, Blob::Symlink(t) if t == "../README.md"),
        "{:?}",
        file.size
    );
    assert_eq!((file.sha.as_str(), file.size), ("sha-link.md", 12));
    assert_eq!(
        urls(&fake)[2..],
        [
            format!("{API}/contents/docs?ref={SHA}"),
            format!("{API}/git/blobs/sha-link.md")
        ]
    );
    Ok(())
}

#[test]
fn a_path_mismatch_for_something_other_than_a_symlink_is_an_internal_error_naming_both_paths() {
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("elsewhere.md", b"x", 1)),
        reply(200, json!([item("a.md", "docs", "file", 1)])),
    ]);

    let result = github(&fake, &[]).get_file(&repo(), &main_branch(), "docs/a.md");

    assert!(
        matches!(&result, Err(Error::Internal(m)) if m.contains("docs/a.md") && m.contains("elsewhere.md")),
        "{result:?}"
    );
}

#[test]
fn a_response_path_that_is_the_encoded_form_of_the_requested_path_is_no_mismatch()
-> anyhow::Result<()> {
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("my%20dir/a.md", b"hi", 2)),
    ]);

    let file = github(&fake, &[]).get_file(&repo(), &main_branch(), "my dir/a.md")?;

    assert!(matches!(file.blob, Blob::File(b) if b == b"hi"));
    assert_eq!(urls(&fake).len(), 2, "no parent listing");
    Ok(())
}

#[test]
fn a_file_over_one_mib_is_too_large_without_decoding_its_content() {
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!({"type": "file", "path": "big.bin", "size": 2_097_152, "sha": "s",
                   "content": "", "encoding": "none"}),
        ),
    ]);

    let result = github(&fake, &[]).get_file(&repo(), &main_branch(), "big.bin");

    assert!(
        matches!(result, Err(Error::TooLarge(2_097_152))),
        "{result:?}"
    );
}

// Scenario "File at the limit".
#[test]
fn a_file_of_exactly_one_mib_is_returned_in_full() -> anyhow::Result<()> {
    let bytes = vec![7u8; 1024 * 1024];
    let fake = fake(vec![
        sha_response(),
        reply(200, file_json("at-limit", &bytes, 1024 * 1024)),
    ]);

    let file = github(&fake, &[]).get_file(&repo(), &main_branch(), "at-limit")?;

    assert!(matches!(&file.blob, Blob::File(b) if b.len() == 1024 * 1024));
    assert_eq!(urls(&fake).len(), 2, "no raw read");
    Ok(())
}

// GitHub sends `content: ""` and `encoding: "none"` above its inline limit, which may be below
// 1 MiB: the plugin reads the bytes with the raw media type.
#[test]
fn a_file_without_inline_content_is_read_with_the_raw_media_type() -> anyhow::Result<()> {
    let bytes = vec![9u8; 1_048_000];
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!({"type": "file", "path": "mid.bin", "name": "mid.bin", "size": 1_048_000,
                   "sha": "blob-sha", "content": "", "encoding": "none"}),
        ),
        Response {
            status: 200,
            body: bytes.clone(),
            ..Response::default()
        },
    ]);

    let file = github(&fake, &[]).get_file(&repo(), &main_branch(), "mid.bin")?;

    assert!(matches!(&file.blob, Blob::File(b) if b == &bytes));
    assert_eq!((file.size, file.sha.as_str()), (1_048_000, "blob-sha"));
    assert_eq!(urls(&fake)[2], format!("{API}/contents/mid.bin?ref={SHA}"));
    assert_eq!(accept(&fake, 2), "application/vnd.github.raw");
    Ok(())
}

#[test]
fn raw_content_shorter_than_the_size_is_an_internal_error_naming_the_path() {
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!({"type": "file", "path": "mid.bin", "size": 1_048_000, "sha": "s", "content": ""}),
        ),
        Response {
            status: 200,
            body: vec![0; 1000],
            ..Response::default()
        },
    ]);

    let result = github(&fake, &[]).get_file(&repo(), &main_branch(), "mid.bin");

    assert!(
        matches!(&result, Err(Error::Internal(m)) if m.contains("mid.bin")),
        "{result:?}"
    );
}

#[test]
fn only_a_file_within_the_limit_without_content_lacks_inline_content() {
    let item = |kind: &str, size: u64, content: Option<&str>| -> Item {
        serde_json::from_value(json!({"type": kind, "path": "p", "size": size, "content": content}))
            .expect("an item")
    };

    assert!(lacks_inline_content(&item("file", 1_000_500, Some(""))));
    assert!(lacks_inline_content(&item("file", 1_000_500, None)));
    assert!(
        !lacks_inline_content(&item("file", 0, Some(""))),
        "an empty file"
    );
    assert!(!lacks_inline_content(&item("file", 5, Some("aGVsbG8="))));
    assert!(
        !lacks_inline_content(&item("file", 2_097_152, Some(""))),
        "too large"
    );
    assert!(!lacks_inline_content(&item("symlink", 9, None)));
}

#[test]
fn raw_content_over_one_mib_is_too_large() {
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!({"type": "file", "path": "x", "size": 1_048_000, "sha": "s", "content": ""}),
        ),
        Response {
            status: 200,
            body: vec![0; 1024 * 1024 + 1],
            ..Response::default()
        },
    ]);

    let result = github(&fake, &[]).get_file(&repo(), &main_branch(), "x");

    assert!(
        matches!(result, Err(Error::TooLarge(1_048_577))),
        "{result:?}"
    );
}

#[test]
fn reading_a_directory_path_is_invalid_input() {
    let fake = fake(vec![
        sha_response(),
        reply(
            200,
            json!({"type": "dir", "path": "src", "name": "src", "size": 0, "sha": "t",
                   "entries": [item("a.rs", "src", "file", 1)]}),
        ),
    ]);

    let result = github(&fake, &[]).get_file(&repo(), &main_branch(), "src");

    assert!(matches!(result, Err(Error::InvalidInput(_))), "{result:?}");
}

#[test]
fn a_missing_path_is_not_found() {
    let fake = fake(vec![
        sha_response(),
        reply(404, json!({"message": "Not Found"})),
    ]);

    let result = github(&fake, &[]).get_file(&repo(), &main_branch(), "nope");

    assert!(matches!(result, Err(Error::NotFound(_))), "{result:?}");
}
