//! What the `contents` implementations of both forge plugins share: the limits of the contract and
//! the contents API's response, which Forgejo and GitHub shape alike.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;

/// The most bytes of a file a plugin returns (1 MiB); a larger file is `too-large`.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// The most entries of a directory a plugin returns.
pub const MAX_ENTRIES: usize = 1000;

/// The response of `GET /repos/{owner}/{repo}/contents/{path}`: an array for a directory, an
/// object for a file, symlink or submodule.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Contents {
    Dir(Vec<Item>),
    Item(Item),
}

/// What a path holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    File,
    Dir,
    Symlink,
    Submodule,
}

/// One entry of a directory, or the object of a file.
#[derive(Debug, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    /// The forge's `type`; read through [`Item::kind`].
    #[serde(rename = "type")]
    reported_kind: ItemKind,
    /// Set for a submodule, also where the forge reports it as a `file`.
    submodule_git_url: Option<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha: String,
    /// Link target of a symlink.
    pub target: Option<String>,
    /// Base64, of a file only.
    pub content: Option<String>,
}

/// The content of an [`Item`] as `get-file` returns it.
#[derive(Debug, PartialEq, Eq)]
pub enum Body {
    File(Vec<u8>),
    Symlink(String),
    Submodule,
    /// The path is a directory.
    Dir,
}

/// Why an [`Item`] has no [`Body`].
#[derive(Debug, PartialEq, Eq)]
pub enum BodyError {
    /// A file over [`MAX_FILE_BYTES`]; its size.
    TooLarge(u64),
    /// The response lacks what its type promises.
    Malformed(String),
}

/// Sorts a directory's `items` by name and cuts them at [`MAX_ENTRIES`]; returns how many there
/// were, so the caller applies its forge's rule for `truncated`.
pub fn sort_and_cut(items: &mut Vec<Item>) -> usize {
    let found = items.len();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items.truncate(MAX_ENTRIES);
    found
}

/// The path below `/contents` for `path`: empty for the root, else `/` and each segment
/// percent-encoded.
pub fn contents_path(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        format!("/{}", crate::url::encode_path(path))
    }
}

/// Checks the `len` bytes read for the file `path` against the limit and the `size` the forge
/// reported: never return less (or more) than the file.
pub fn check_file_bytes(path: &str, len: usize, size: u64) -> Result<(), BodyError> {
    let len = len as u64;
    if len > MAX_FILE_BYTES {
        return Err(BodyError::TooLarge(len));
    }
    if len != size {
        return Err(BodyError::Malformed(format!(
            "`{path}` has {len} bytes of content but a size of {size}"
        )));
    }
    Ok(())
}

impl Item {
    /// What the path holds. GitHub Enterprise Server lists a submodule as a `file` with a
    /// `submodule_git_url`.
    pub fn kind(&self) -> ItemKind {
        match self.reported_kind {
            ItemKind::File if self.submodule_git_url.is_some() => ItemKind::Submodule,
            kind => kind,
        }
    }

    /// The size of a file entry, as the listing reports it; none for other kinds.
    pub fn listed_size(&self) -> Option<u64> {
        (self.kind() == ItemKind::File).then_some(self.size)
    }

    /// The content of the item. A file over [`MAX_FILE_BYTES`] is `TooLarge` by its `size`,
    /// before its content is decoded.
    pub fn body(&self) -> Result<Body, BodyError> {
        match self.kind() {
            ItemKind::File => {
                if self.size > MAX_FILE_BYTES {
                    return Err(BodyError::TooLarge(self.size));
                }
                let bytes = self
                    .content
                    .as_deref()
                    .and_then(decode_base64)
                    .ok_or_else(|| {
                        BodyError::Malformed(format!("`{}` has no valid base64 content", self.path))
                    })?;
                check_file_bytes(&self.path, bytes.len(), self.size)?;
                Ok(Body::File(bytes))
            }
            ItemKind::Symlink => self.target.clone().map(Body::Symlink).ok_or_else(|| {
                BodyError::Malformed(format!("symlink `{}` has no target", self.path))
            }),
            ItemKind::Submodule => Ok(Body::Submodule),
            ItemKind::Dir => Ok(Body::Dir),
        }
    }
}

/// Decodes the `content` of a forge response: standard base64, which the forges wrap with line
/// breaks. `None` if it is not valid base64.
pub fn decode_base64(content: &str) -> Option<Vec<u8>> {
    let compact: String = content.chars().filter(|c| !c.is_whitespace()).collect();
    STANDARD.decode(compact).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: &str, size: u64, content: Option<&str>, target: Option<&str>) -> Item {
        serde_json::from_value(serde_json::json!({
            "type": kind, "path": "p", "size": size, "content": content, "target": target
        }))
        .expect("an item")
    }

    #[test]
    fn a_directory_is_an_array_and_a_file_an_object() {
        let dir: Contents = serde_json::from_str(r#"[{"type": "dir", "name": "src"}]"#).unwrap();
        let file: Contents = serde_json::from_str(r#"{"type": "file", "size": 1}"#).unwrap();

        assert!(matches!(dir, Contents::Dir(items) if items.len() == 1));
        assert!(matches!(file, Contents::Item(_)));
    }

    #[test]
    fn a_submodule_listed_as_a_file_is_a_submodule() {
        let legacy: Item = serde_json::from_value(serde_json::json!({
            "type": "file", "name": "vendor", "size": 0, "sha": "c0ffee",
            "submodule_git_url": "https://example.com/vendor.git"
        }))
        .unwrap();
        let file = item("file", 3, Some("YWJj"), None);

        assert_eq!(legacy.kind(), ItemKind::Submodule);
        assert_eq!(legacy.listed_size(), None);
        assert_eq!(legacy.body(), Ok(Body::Submodule));
        assert_eq!(file.kind(), ItemKind::File);
    }

    #[test]
    fn base64_with_line_breaks_decodes() {
        let file = item("file", 5, Some("aGVs\nbG8=\n"), None);
        assert_eq!(file.body(), Ok(Body::File(b"hello".to_vec())));
    }

    #[test]
    fn binary_content_decodes_to_its_exact_bytes() {
        let png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff];
        let file = item("file", 10, Some(&STANDARD.encode(&png)), None);
        assert_eq!(file.body(), Ok(Body::File(png)));
    }

    #[test]
    fn content_shorter_than_the_size_is_never_returned_as_the_file() {
        // GitHub answers a file above its inline limit with `"content": ""`.
        let empty = item("file", 1_000_500, Some(""), None);
        let short = item("file", 6, Some("aGVsbG8="), None);

        assert!(matches!(empty.body(), Err(BodyError::Malformed(m)) if m.contains("1000500")));
        assert!(matches!(short.body(), Err(BodyError::Malformed(_))));
    }

    #[test]
    fn file_bytes_must_fit_the_limit_and_the_reported_size() {
        let limit = 1024 * 1024;

        assert_eq!(check_file_bytes("p", 5, 5), Ok(()));
        assert_eq!(check_file_bytes("p", limit, MAX_FILE_BYTES), Ok(()));
        assert_eq!(
            check_file_bytes("p", limit + 1, MAX_FILE_BYTES + 1),
            Err(BodyError::TooLarge(MAX_FILE_BYTES + 1))
        );
        assert!(
            matches!(check_file_bytes("p", 4, 5), Err(BodyError::Malformed(m)) if m.contains("`p`"))
        );
    }

    #[test]
    fn a_listing_is_sorted_by_name_and_cut_at_the_limit() {
        let mut items: Vec<Item> = (0..=MAX_ENTRIES)
            .rev()
            .map(|i| {
                serde_json::from_value(
                    serde_json::json!({"type": "file", "name": format!("f{i:04}")}),
                )
                .expect("an item")
            })
            .collect();

        let found = sort_and_cut(&mut items);

        assert_eq!(found, MAX_ENTRIES + 1);
        assert_eq!(items.len(), MAX_ENTRIES);
        assert_eq!(items[0].name, "f0000");
    }

    #[test]
    fn the_contents_path_is_empty_for_the_root_and_encoded_per_segment_otherwise() {
        assert_eq!(contents_path(""), "");
        assert_eq!(contents_path("my dir/a#b.md"), "/my%20dir/a%23b.md");
    }

    #[test]
    fn invalid_base64_is_malformed() {
        let file = item("file", 3, Some("not base64!"), None);
        assert!(matches!(file.body(), Err(BodyError::Malformed(_))));
    }

    #[test]
    fn a_file_over_one_mib_is_too_large_by_size_without_decoding() {
        // The content would not decode: the size alone decides.
        let file = item("file", 2_097_152, Some("!!!"), None);
        assert_eq!(file.body(), Err(BodyError::TooLarge(2_097_152)));
    }

    #[test]
    fn content_over_one_mib_is_too_large_even_if_the_size_says_otherwise() {
        let content = STANDARD.encode(vec![0u8; 1024 * 1024 + 1]);
        let file = item("file", 10, Some(&content), None);
        assert_eq!(file.body(), Err(BodyError::TooLarge(MAX_FILE_BYTES + 1)));
    }

    #[test]
    fn symlinks_submodules_and_directories_have_no_content() {
        assert_eq!(
            item("symlink", 9, None, Some("../secret")).body(),
            Ok(Body::Symlink("../secret".into()))
        );
        assert!(matches!(
            item("symlink", 9, None, None).body(),
            Err(BodyError::Malformed(_))
        ));
        assert_eq!(item("submodule", 0, None, None).body(), Ok(Body::Submodule));
        assert_eq!(item("dir", 0, None, None).body(), Ok(Body::Dir));
    }
}
