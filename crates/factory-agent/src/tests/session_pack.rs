//! Packing the session files (`read-only-workspace-emptydir` design D4, "Packing").

use std::io::Read;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;
use std::time::Duration;

use rustix::fs::{CWD, FileType, Mode, mknodat};
use ruzstd::decoding::StreamingDecoder;
use tar::EntryType;

use crate::session_state::{
    NOTICE_SKIPPED, NOTICE_TOO_LARGE, Packed, SESSION_STATE_MAX_BYTES, Stage, pack, pack_with,
};

const DIRS: [&str; 1] = [".claude/projects"];

fn dirs() -> Vec<String> {
    DIRS.iter().map(ToString::to_string).collect()
}

fn write(home: &Path, rel: &str, content: &[u8]) {
    let path = home.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

struct Item {
    path: String,
    kind: EntryType,
    mode: u32,
    content: Vec<u8>,
}

/// The entries of an archive, in order.
pub(super) fn entries_of(archive: &[u8]) -> Vec<(String, EntryType, Vec<u8>)> {
    items_of(archive)
        .into_iter()
        .map(|item| (item.path, item.kind, item.content))
        .collect()
}

fn items_of(archive: &[u8]) -> Vec<Item> {
    let decoder = StreamingDecoder::new(archive).expect("a zstd frame");
    let mut tar = tar::Archive::new(decoder);
    tar.entries()
        .unwrap()
        .map(|entry| {
            let mut entry = entry.unwrap();
            let mut content = Vec::new();
            entry.read_to_end(&mut content).unwrap();
            Item {
                path: entry.path().unwrap().to_string_lossy().into_owned(),
                kind: entry.header().entry_type(),
                mode: entry.header().mode().unwrap(),
                content,
            }
        })
        .collect()
}

fn codes(packed: &Packed) -> Vec<&str> {
    packed.notices.iter().map(|n| n.code.as_str()).collect()
}

#[test]
fn the_declared_directories_are_packed_with_plain_modes_and_no_owner_or_time() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".claude/projects/a/one.jsonl", b"one");
    write(home.path(), ".claude/projects/two.jsonl", b"two!");
    write(home.path(), ".claude/settings.json", b"not declared");
    std::fs::set_permissions(
        home.path().join(".claude/projects/two.jsonl"),
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )
    .unwrap();

    let packed = pack(home.path(), &dirs());

    assert!(packed.notices.is_empty(), "{:?}", packed.notices);
    let items = items_of(&packed.archive);
    let seen: Vec<_> = items
        .iter()
        .map(|i| (i.path.as_str(), i.kind, i.mode, i.content.as_slice()))
        .collect();
    assert_eq!(
        seen,
        [
            (".claude/projects/", EntryType::Directory, 0o700, &b""[..]),
            (".claude/projects/a/", EntryType::Directory, 0o700, &b""[..]),
            (
                ".claude/projects/a/one.jsonl",
                EntryType::Regular,
                0o600,
                &b"one"[..]
            ),
            (
                ".claude/projects/two.jsonl",
                EntryType::Regular,
                0o600,
                &b"two!"[..]
            ),
        ]
    );
    let decoder = StreamingDecoder::new(packed.archive.as_slice()).unwrap();
    let mut tar = tar::Archive::new(decoder);
    for entry in tar.entries().unwrap() {
        let header = entry.unwrap().header().clone();
        assert_eq!(
            (
                header.uid().unwrap(),
                header.gid().unwrap(),
                header.mtime().unwrap()
            ),
            (0, 0, 0)
        );
    }
}

#[test]
fn a_missing_declared_directory_is_skipped_and_nothing_found_gives_an_empty_archive() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".claude/settings.json", b"x");

    let packed = pack(home.path(), &dirs());

    assert!(packed.archive.is_empty());
    assert!(packed.notices.is_empty(), "{:?}", packed.notices);
}

#[test]
fn a_symlink_to_a_file_outside_is_left_out_and_counted() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), b"TOPSECRET").unwrap();
    write(home.path(), ".claude/projects/ok.jsonl", b"ok");
    symlink(
        outside.path().join("secret"),
        home.path().join(".claude/projects/link"),
    )
    .unwrap();

    let packed = pack(home.path(), &dirs());

    let paths: Vec<_> = entries_of(&packed.archive)
        .into_iter()
        .map(|(path, _, _)| path)
        .collect();
    assert_eq!(paths, [".claude/projects/", ".claude/projects/ok.jsonl"]);
    assert!(!String::from_utf8_lossy(&packed.archive).contains("TOPSECRET"));
    assert_eq!(codes(&packed), [NOTICE_SKIPPED]);
    assert!(packed.notices[0].message.starts_with("1 entries"));
}

#[test]
fn a_declared_directory_that_is_a_symlink_is_not_followed() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), b"TOPSECRET").unwrap();
    std::fs::create_dir_all(home.path().join(".claude")).unwrap();
    symlink(outside.path(), home.path().join(".claude/projects")).unwrap();

    let packed = pack(home.path(), &dirs());

    assert!(packed.archive.is_empty());
    assert_eq!(codes(&packed), [NOTICE_SKIPPED]);
}

#[test]
fn a_directory_replaced_by_a_symlink_after_it_was_listed_is_not_followed() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), b"TOPSECRET").unwrap();
    write(home.path(), ".claude/projects/sub/inner.jsonl", b"inner");
    write(home.path(), ".claude/projects/top.jsonl", b"top");
    let swap = home.path().join(".claude/projects/sub");
    let target = outside.path().to_path_buf();
    let mut swapped = false;

    let packed = pack_with(home.path(), &dirs(), &mut |stage| {
        if let Stage::Listed(dir) = stage
            && dir == Path::new(".claude/projects")
            && !swapped
        {
            swapped = true;
            std::fs::remove_dir_all(&swap).unwrap();
            symlink(&target, &swap).unwrap();
        }
    });

    assert!(swapped);
    let paths: Vec<_> = entries_of(&packed.archive)
        .into_iter()
        .map(|(path, _, _)| path)
        .collect();
    assert_eq!(paths, [".claude/projects/", ".claude/projects/top.jsonl"]);
    assert!(!String::from_utf8_lossy(&packed.archive).contains("TOPSECRET"));
    assert_eq!(codes(&packed), [NOTICE_SKIPPED]);
}

#[test]
fn a_hard_linked_file_is_left_out() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), b"TOPSECRET").unwrap();
    write(home.path(), ".claude/projects/ok.jsonl", b"ok");
    std::fs::hard_link(
        outside.path().join("secret"),
        home.path().join(".claude/projects/hard"),
    )
    .unwrap();
    assert_eq!(
        std::fs::metadata(outside.path().join("secret"))
            .unwrap()
            .nlink(),
        2
    );

    let packed = pack(home.path(), &dirs());

    assert!(!String::from_utf8_lossy(&packed.archive).contains("TOPSECRET"));
    assert_eq!(codes(&packed), [NOTICE_SKIPPED]);
}

#[test]
fn a_fifo_does_not_block_packing_and_is_left_out() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".claude/projects/ok.jsonl", b"ok");
    mknodat(
        CWD,
        home.path().join(".claude/projects/fifo"),
        FileType::Fifo,
        Mode::RUSR | Mode::WUSR,
        0,
    )
    .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let path = home.path().to_path_buf();
    std::thread::spawn(move || tx.send(pack(&path, &dirs())).ok());

    let packed = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("packing did not block on the FIFO");

    assert_eq!(codes(&packed), [NOTICE_SKIPPED]);
    assert_eq!(entries_of(&packed.archive).len(), 2);
}

#[test]
fn a_directory_with_several_links_is_included() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".claude/projects/a/b/c.jsonl", b"c");
    // `a` has the links of `.`, its name and `b/..`.
    assert!(
        std::fs::metadata(home.path().join(".claude/projects/a"))
            .unwrap()
            .nlink()
            > 1
    );

    let packed = pack(home.path(), &dirs());

    let paths: Vec<_> = entries_of(&packed.archive)
        .into_iter()
        .map(|(path, _, _)| path)
        .collect();
    assert_eq!(
        paths,
        [
            ".claude/projects/",
            ".claude/projects/a/",
            ".claude/projects/a/b/",
            ".claude/projects/a/b/c.jsonl"
        ]
    );
    assert!(packed.notices.is_empty());
}

/// Bytes that do not compress.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

#[test]
fn an_archive_above_the_limit_is_empty_and_says_how_large_it_is() {
    let home = tempfile::tempdir().unwrap();
    write(
        home.path(),
        ".claude/projects/big.jsonl",
        &noise(SESSION_STATE_MAX_BYTES + 1024 * 1024),
    );

    let packed = pack(home.path(), &dirs());

    assert!(packed.archive.is_empty());
    assert_eq!(codes(&packed), [NOTICE_TOO_LARGE]);
    assert!(packed.notices[0].message.contains("bytes compressed"));
}

#[test]
fn a_huge_sparse_file_ends_packing_without_being_read() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".claude/projects/small.jsonl", b"small");
    let sparse = std::fs::File::create(home.path().join(".claude/projects/sparse")).unwrap();
    sparse.set_len(1 << 36).unwrap();
    let started = std::time::Instant::now();

    let packed = pack(home.path(), &dirs());

    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(packed.archive.is_empty());
    assert_eq!(codes(&packed), [NOTICE_TOO_LARGE]);
}

#[test]
fn more_than_10_000_entries_end_packing() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude/projects");
    std::fs::create_dir_all(&dir).unwrap();
    for index in 0..10_001 {
        std::fs::write(dir.join(format!("{index:05}")), b"").unwrap();
    }

    let packed = pack(home.path(), &dirs());

    assert!(packed.archive.is_empty());
    assert_eq!(codes(&packed), [NOTICE_TOO_LARGE]);
}

#[test]
fn content_below_64_mib_can_still_overflow_the_tar_stream() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude/projects");
    std::fs::create_dir_all(&dir).unwrap();
    let content = vec![b'x'; 16_383];
    for index in 0..4096 {
        std::fs::write(dir.join(format!("{index:04}")), &content).unwrap();
    }
    assert!(4096 * content.len() < 64 * 1024 * 1024);

    let packed = pack(home.path(), &dirs());

    // Every file takes a 512-byte header and 16,384 bytes of padded data in the stream.
    assert!(packed.archive.is_empty());
    assert_eq!(codes(&packed), [NOTICE_TOO_LARGE]);
}

#[test]
fn a_file_that_shrinks_during_the_read_gives_an_empty_archive_naming_it() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".claude/projects/ok.jsonl", b"ok");
    write(home.path(), ".claude/projects/shrinks.jsonl", &[b'x'; 4096]);
    let path = home.path().join(".claude/projects/shrinks.jsonl");

    let packed = pack_with(home.path(), &dirs(), &mut |stage| {
        if let Stage::Statted(rel) = stage
            && rel.ends_with("shrinks.jsonl")
        {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(10)
                .unwrap();
        }
    });

    assert!(packed.archive.is_empty());
    assert_eq!(codes(&packed), [NOTICE_SKIPPED]);
    assert!(
        packed.notices[0].message.contains("shrinks.jsonl"),
        "{}",
        packed.notices[0].message
    );
}

#[test]
fn the_window_the_encoder_declares_is_accepted_by_the_restore_check() {
    let home = tempfile::tempdir().unwrap();
    // Data that does not compress makes the encoder use its whole window.
    write(
        home.path(),
        ".claude/projects/big.jsonl",
        &noise(7 * 1024 * 1024),
    );

    let packed = pack(home.path(), &dirs());

    assert!(!packed.archive.is_empty(), "{:?}", packed.notices);
    StreamingDecoder::new_with_max_window_size(
        packed.archive.as_slice(),
        SESSION_STATE_MAX_BYTES as u64,
    )
    .expect("the declared window is at most 8 MiB");
}

#[test]
fn a_highly_compressible_large_session_fits_under_the_limit() {
    let home = tempfile::tempdir().unwrap();
    let line = b"{\"type\":\"assistant\",\"text\":\"the same tool output again and again\"}\n";
    write(
        home.path(),
        ".claude/projects/long.jsonl",
        &line.repeat(900_000),
    );

    let packed = pack(home.path(), &dirs());

    assert!(!packed.archive.is_empty(), "{:?}", packed.notices);
    assert!(packed.archive.len() < SESSION_STATE_MAX_BYTES);
}
