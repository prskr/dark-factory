//! Restoring an archive into a fresh `HOME` (design D4, "Unpacking").

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use anyhow::{Context, bail, ensure};
use rustix::fs::{AtFlags, Mode, OFlags, mkdirat, openat, statat, unlinkat};
use rustix::io::Errno;
use ruzstd::decoding::StreamingDecoder;
use tar::EntryType;

use super::{MAX_ENTRIES, MAX_TAR_BYTES, MIB, SESSION_STATE_MAX_BYTES, open_dir, open_home};

/// What the decompressed stream may hold: the packed limit plus 1 MiB of slack.
const MAX_STREAM_BYTES: u64 = (MAX_TAR_BYTES + MIB) as u64;
/// Largest window a frame may declare: the decoder's buffer stays bounded by it.
const MAX_WINDOW_BYTES: u64 = SESSION_STATE_MAX_BYTES as u64;

/// Restores `archive` into `home`, once, before the harness starts. Nothing happens when one of
/// the declared `dirs` exists already (a fresh volume has none; the files of a runtime that
/// restarted in the same pod are the ones to load). A failure removes what was written.
pub fn restore(home: &Path, dirs: &[String], archive: &[u8]) -> anyhow::Result<()> {
    ensure!(
        archive.len() <= SESSION_STATE_MAX_BYTES,
        "the archive takes {} bytes, over the limit of {SESSION_STATE_MAX_BYTES} bytes",
        archive.len()
    );
    let home_fd = open_home(home).context("HOME cannot be opened")?;
    for dir in dirs {
        if declared_dir_exists(&home_fd, dir)? {
            return Ok(());
        }
    }
    let mut created = Created::default();
    let result = unpack(&home_fd, dirs, archive, &mut created);
    if result.is_err() {
        created.remove_all(&home_fd);
    }
    result
}

/// Whether the declared directory exists, a symbolic link at its path included. The components
/// above it are opened without following links.
fn declared_dir_exists(home_fd: &OwnedFd, dir: &str) -> anyhow::Result<bool> {
    let components: Vec<&str> = dir.split('/').collect();
    let (last, above) = components.split_last().context("an empty directory")?;
    let mut fd = home_fd.try_clone()?;
    for component in above {
        fd = match open_dir(&fd, OsStr::new(component)) {
            Ok(next) => next,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => {
                return Err(error).with_context(|| format!("{component} is no directory"));
            }
        };
    }
    match statat(&fd, *last, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Ok(true),
        Err(Errno::NOENT) => Ok(false),
        Err(errno) => Err(io::Error::from(errno).into()),
    }
}

/// What restore created, in order, to remove it again when a later entry fails.
#[derive(Default)]
struct Created(Vec<CreatedEntry>);

/// One thing restore created: its path below `HOME` and what it is.
struct CreatedEntry {
    components: Vec<OsString>,
    kind: CreatedKind,
}

#[derive(Clone, Copy)]
enum CreatedKind {
    Directory,
    File,
}

impl Created {
    fn push(&mut self, components: Vec<OsString>, kind: CreatedKind) {
        self.0.push(CreatedEntry { components, kind });
    }

    /// Removes the entries in reverse order, by descriptor and without following links; what
    /// cannot be removed stays.
    fn remove_all(&self, home_fd: &OwnedFd) {
        for entry in self.0.iter().rev() {
            let Some((name, above)) = entry.components.split_last() else {
                continue;
            };
            let Some(parent) = walk_down(home_fd, above) else {
                continue;
            };
            let flags = match entry.kind {
                CreatedKind::Directory => AtFlags::REMOVEDIR,
                CreatedKind::File => AtFlags::empty(),
            };
            unlinkat(&parent, name, flags).ok();
        }
    }
}

/// The directory `components` below `home_fd`, opened without following links.
fn walk_down(home_fd: &OwnedFd, components: &[OsString]) -> Option<OwnedFd> {
    let mut fd = home_fd.try_clone().ok()?;
    for component in components {
        fd = open_dir(&fd, component).ok()?;
    }
    Some(fd)
}

/// Caps the decompressed stream: more than `remaining` bytes is an error, not an end of data.
struct CappedReader<R> {
    inner: R,
    remaining: u64,
}

impl<R: Read> Read for CappedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            let mut probe = [0_u8; 1];
            return match self.inner.read(&mut probe)? {
                0 => Ok(0),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the decompressed archive is over the limit",
                )),
            };
        }
        let room = usize::try_from(self.remaining)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let Some(window) = buf.get_mut(..room) else {
            return Ok(0);
        };
        let read = self.inner.read(window)?;
        self.remaining -= read as u64;
        Ok(read)
    }
}

fn unpack(
    home_fd: &OwnedFd,
    dirs: &[String],
    archive: &[u8],
    created: &mut Created,
) -> anyhow::Result<()> {
    // The decoder refuses a frame whose declared window is above the limit before it decodes.
    let decoder = StreamingDecoder::new_with_max_window_size(archive, MAX_WINDOW_BYTES)
        .map_err(|error| anyhow::anyhow!("not a usable zstd frame: {error}"))?;
    let mut tar = tar::Archive::new(CappedReader {
        inner: decoder,
        remaining: MAX_STREAM_BYTES,
    });
    for (index, entry) in tar.entries()?.enumerate() {
        ensure!(
            index < MAX_ENTRIES,
            "the archive has more than {MAX_ENTRIES} entries"
        );
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        let components = components_below(&entry.path_bytes(), dirs)?;
        match kind {
            EntryType::Directory => {
                open_or_create_dir(home_fd, &components, created)?;
            }
            EntryType::Regular => {
                let (name, above) = components.split_last().context("an empty path")?;
                let parent = open_or_create_dir(home_fd, above, created)?;
                let fd = openat(
                    &parent,
                    name,
                    OFlags::WRONLY
                        | OFlags::CREATE
                        | OFlags::EXCL
                        | OFlags::NOFOLLOW
                        | OFlags::CLOEXEC,
                    Mode::RUSR | Mode::WUSR,
                )?;
                created.push(components.clone(), CreatedKind::File);
                io::copy(&mut entry, &mut File::from(fd))?;
            }
            other => bail!("entry type {other:?} is not allowed"),
        }
    }
    Ok(())
}

/// The components of an entry path: relative, none empty, `.` or `..`, and below a declared
/// directory. One trailing `/` (a directory) is allowed.
fn components_below(raw: &[u8], dirs: &[String]) -> anyhow::Result<Vec<OsString>> {
    let path = raw.strip_suffix(b"/").unwrap_or(raw);
    let components: Vec<&[u8]> = path.split(|byte| *byte == b'/').collect();
    ensure!(
        components
            .iter()
            .all(|c| !c.is_empty() && *c != b"." && *c != b".." && !c.contains(&0)),
        "the entry path {:?} is not a plain relative path",
        String::from_utf8_lossy(raw)
    );
    let below_declared = dirs.iter().any(|dir| {
        let declared: Vec<&[u8]> = dir.as_bytes().split(|byte| *byte == b'/').collect();
        components.starts_with(&declared)
    });
    ensure!(
        below_declared,
        "the entry path {:?} is outside the declared directories",
        String::from_utf8_lossy(raw)
    );
    Ok(components
        .into_iter()
        .map(|c| OsStr::from_bytes(c).to_os_string())
        .collect())
}

/// Opens the directory `components` below `home_fd`, creating what is missing; every component is
/// opened without following a link.
fn open_or_create_dir(
    home_fd: &OwnedFd,
    components: &[OsString],
    created: &mut Created,
) -> anyhow::Result<OwnedFd> {
    let mut fd = home_fd.try_clone()?;
    let mut below = Vec::with_capacity(components.len());
    for component in components {
        below.push(component.clone());
        fd = match open_dir(&fd, component) {
            Ok(next) => next,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                mkdirat(&fd, component, Mode::RWXU)?;
                created.push(below.clone(), CreatedKind::Directory);
                open_dir(&fd, component)?
            }
            Err(error) => return Err(error.into()),
        };
    }
    Ok(fd)
}
