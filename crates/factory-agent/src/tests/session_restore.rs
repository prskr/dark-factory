//! Restoring a session state archive (`read-only-workspace-emptydir` design D4, "Unpacking").

use std::os::unix::fs::symlink;
use std::path::Path;

use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use tar::{EntryType, Header};

use super::session_pack::entries_of;
use crate::session_state::{SESSION_STATE_MAX_BYTES, pack, restore};

fn dirs() -> Vec<String> {
    vec![".claude/projects".to_string()]
}

/// A header with `name` as it is, without the checks of `Header::set_path`.
fn header(name: &[u8], kind: EntryType, size: u64) -> Header {
    let mut header = Header::new_gnu();
    header.as_old_mut().name[..name.len()].copy_from_slice(name);
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(0o600);
    header.set_cksum();
    header
}

fn file(name: &str, content: &[u8]) -> (Header, Vec<u8>) {
    (
        header(name.as_bytes(), EntryType::Regular, content.len() as u64),
        content.to_vec(),
    )
}

fn dir(name: &str) -> (Header, Vec<u8>) {
    (header(name.as_bytes(), EntryType::Directory, 0), Vec::new())
}

/// A zstd-compressed tar stream of the entries.
fn archive(entries: &[(Header, Vec<u8>)]) -> Vec<u8> {
    let mut tar = Vec::new();
    for (header, data) in entries {
        tar.extend_from_slice(header.as_bytes());
        tar.extend_from_slice(data);
        tar.resize(tar.len().div_ceil(512) * 512, 0);
    }
    tar.extend_from_slice(&[0; 1024]);
    compress_to_vec(tar.as_slice(), CompressionLevel::Fastest)
}

fn restore_error(home: &Path, archive: &[u8]) -> String {
    restore(home, &dirs(), archive)
        .expect_err("the restore fails")
        .to_string()
}

fn is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().next().is_none()
}

#[test]
fn an_archive_of_pack_is_restored_with_its_files_and_directories() {
    let source = tempfile::tempdir().unwrap();
    for (rel, content) in [
        (".claude/projects/a/one.jsonl", &b"one"[..]),
        (".claude/projects/two.jsonl", &b"two!"[..]),
    ] {
        let path = source.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    std::fs::create_dir_all(source.path().join(".claude/projects/empty")).unwrap();
    let packed = pack(source.path(), &dirs());
    assert!(!packed.archive.is_empty());
    let home = tempfile::tempdir().unwrap();

    restore(home.path(), &dirs(), &packed.archive).expect("restore");

    assert_eq!(
        std::fs::read(home.path().join(".claude/projects/a/one.jsonl")).unwrap(),
        b"one"
    );
    assert_eq!(
        std::fs::read(home.path().join(".claude/projects/two.jsonl")).unwrap(),
        b"two!"
    );
    assert!(home.path().join(".claude/projects/empty").is_dir());
    let again = pack(home.path(), &dirs());
    assert_eq!(entries_of(&again.archive), entries_of(&packed.archive));
}

#[test]
fn a_nested_declared_directory_is_created_with_its_parents() {
    let dirs = vec![".local/share/opencode".to_string()];
    let archive = archive(&[
        dir(".local/share/opencode/"),
        file(".local/share/opencode/opencode.db", b"db"),
    ]);
    let home = tempfile::tempdir().unwrap();

    restore(home.path(), &dirs, &archive).expect("restore");

    assert_eq!(
        std::fs::read(home.path().join(".local/share/opencode/opencode.db")).unwrap(),
        b"db"
    );
}

#[test]
fn nothing_is_restored_when_a_declared_directory_exists() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
    std::fs::write(home.path().join(".claude/projects/mine"), b"mine").unwrap();

    restore(
        home.path(),
        &dirs(),
        &archive(&[file(".claude/projects/theirs", b"x")]),
    )
    .expect("restore skips");

    assert!(!home.path().join(".claude/projects/theirs").exists());
    assert_eq!(
        std::fs::read(home.path().join(".claude/projects/mine")).unwrap(),
        b"mine"
    );
}

#[test]
fn a_symlink_at_the_declared_path_is_not_written_through() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude")).unwrap();
    symlink(outside.path(), home.path().join(".claude/projects")).unwrap();

    restore(
        home.path(),
        &dirs(),
        &archive(&[file(".claude/projects/theirs", b"x")]),
    )
    .expect("restore skips");

    assert!(is_empty(outside.path()));
}

#[test]
fn a_symlink_above_the_declared_path_fails_the_restore_and_is_not_written_through() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), home.path().join(".claude")).unwrap();

    let error = restore_error(
        home.path(),
        &archive(&[file(".claude/projects/theirs", b"x")]),
    );

    assert!(error.contains(".claude"), "{error}");
    assert!(is_empty(outside.path()));
}

#[test]
fn entries_that_leave_the_declared_directories_fail_the_restore_and_leave_nothing_behind() {
    let good = file(".claude/projects/ok.jsonl", b"ok");
    for (name, bad) in [
        ("a `..` entry", file(".claude/projects/../escape", b"x")),
        ("an absolute path", file("/tmp/escape", b"x")),
        ("a `.` component", file(".claude/projects/./x", b"x")),
        ("an empty component", file(".claude/projects//x", b"x")),
        ("outside the declared directories", file("other/x", b"x")),
        ("a declared prefix only", file(".claude/projectsX/x", b"x")),
        (
            "a symlink entry",
            (
                header(b".claude/projects/link", EntryType::Symlink, 0),
                Vec::new(),
            ),
        ),
        (
            "a hard link entry",
            (
                header(b".claude/projects/hard", EntryType::Link, 0),
                Vec::new(),
            ),
        ),
        (
            "a FIFO entry",
            (
                header(b".claude/projects/fifo", EntryType::Fifo, 0),
                Vec::new(),
            ),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();

        let result = restore(home.path(), &dirs(), &archive(&[good.clone(), bad]));

        assert!(result.is_err(), "{name}");
        assert!(is_empty(home.path()), "{name}: what was written is removed");
    }
}

#[test]
fn a_decompression_bomb_fails_the_restore() {
    let mut zeros = vec![0_u8; 70 * 1024 * 1024];
    let entry = file(".claude/projects/bomb", &[]);
    let mut header = entry.0;
    header.set_size(zeros.len() as u64);
    header.set_cksum();
    let mut tar = header.as_bytes().to_vec();
    tar.append(&mut zeros);
    tar.extend_from_slice(&[0; 1024]);
    let bomb = compress_to_vec(tar.as_slice(), CompressionLevel::Fastest);
    assert!(
        bomb.len() < SESSION_STATE_MAX_BYTES,
        "it must fit the archive limit"
    );
    let home = tempfile::tempdir().unwrap();

    let error = restore_error(home.path(), &bomb);

    assert!(error.contains("over the limit"), "{error}");
    assert!(is_empty(home.path()));
}

#[test]
fn an_oversized_pax_header_fails_the_restore() {
    let size = 70 * 1024 * 1024;
    let mut tar = header(b"pax", EntryType::XHeader, size as u64)
        .as_bytes()
        .to_vec();
    tar.resize(tar.len() + size, 0);
    tar.extend_from_slice(&[0; 1024]);
    let archive = compress_to_vec(tar.as_slice(), CompressionLevel::Fastest);
    let home = tempfile::tempdir().unwrap();

    let error = restore_error(home.path(), &archive);

    assert!(error.contains("over the limit"), "{error}");
}

/// An empty zstd frame that declares `window_descriptor`.
fn frame_with_window(window_descriptor: u8) -> Vec<u8> {
    vec![
        0x28,
        0xB5,
        0x2F,
        0xFD,
        0x00,
        window_descriptor,
        0x01,
        0x00,
        0x00,
    ]
}

#[test]
fn a_zstd_window_above_8_mib_is_rejected_and_exactly_8_mib_is_accepted() {
    let home = tempfile::tempdir().unwrap();

    // Exponent 14 declares 16 MiB, exponent 13 exactly 8 MiB.
    let error = restore_error(home.path(), &frame_with_window(14 << 3));
    assert!(error.contains("zstd"), "{error}");
    restore(home.path(), &dirs(), &frame_with_window(13 << 3)).expect("8 MiB is accepted");
}

#[test]
fn an_archive_over_the_size_limit_is_rejected_before_it_is_decoded() {
    let home = tempfile::tempdir().unwrap();

    let error = restore_error(home.path(), &vec![0; SESSION_STATE_MAX_BYTES + 1]);

    assert!(error.contains("over the limit"), "{error}");
}

#[test]
fn more_than_10_000_entries_fail_the_restore() {
    let entries: Vec<_> = (0..10_001)
        .map(|index| file(&format!(".claude/projects/{index:05}"), b""))
        .collect();
    let home = tempfile::tempdir().unwrap();

    let error = restore_error(home.path(), &archive(&entries));

    assert!(error.contains("10000"), "{error}");
    assert!(is_empty(home.path()));
}

#[test]
fn restored_files_are_private_to_the_owner() {
    let home = tempfile::tempdir().unwrap();

    restore(
        home.path(),
        &dirs(),
        &archive(&[dir(".claude/projects/"), file(".claude/projects/a", b"a")]),
    )
    .expect("restore");

    let mode = |rel: &str| {
        std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(home.path().join(rel))
                .unwrap()
                .permissions(),
        ) & 0o777
    };
    assert_eq!(mode(".claude/projects"), 0o700);
    assert_eq!(mode(".claude/projects/a"), 0o600);
}
