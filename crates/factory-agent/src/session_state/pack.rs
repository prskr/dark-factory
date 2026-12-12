//! Packing the session files into an archive (design D4, "Packing").

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use df_proto::transcript::v1::{Notice, NoticeLevel};
use rustix::fs::{Dir, FileType, Mode, OFlags, fstat, openat};
use rustix::io::Errno;
use tar::{EntryType, Header};

use super::{
    MAX_ENTRIES, MAX_TAR_BYTES, NOTICE_SKIPPED, NOTICE_TOO_LARGE, SESSION_STATE_MAX_BYTES,
    open_dir, open_home,
};

/// What packing produced. An empty `archive` means nothing usable: nothing found, over a limit or
/// failed; the control plane then drops its stored state.
#[derive(Debug, Default)]
pub struct Packed {
    pub archive: Vec<u8>,
    pub notices: Vec<Notice>,
}

/// A point of the walk at which a test can change the file system under it. The paths are
/// relative to `HOME`.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(test), expect(dead_code, reason = "tests read the paths"))]
pub(crate) enum Stage<'a> {
    /// The entries of this directory were listed, none is opened yet.
    Listed(&'a Path),
    /// This entry was opened and its type read, its content is not read yet.
    Statted(&'a Path),
}

/// Packs the declared `dirs` below `home` (see the module documentation of `session_state`).
pub fn pack(home: &Path, dirs: &[String]) -> Packed {
    pack_with(home, dirs, &mut |_| {})
}

/// [`pack`] with a hook that runs at each [`Stage`] of the walk.
pub(crate) fn pack_with(home: &Path, dirs: &[String], hook: &mut dyn FnMut(Stage<'_>)) -> Packed {
    let mut skipped = 0;
    let mut packed = match build(home, dirs, hook, &mut skipped) {
        Ok(Some(tar)) => compress(&tar),
        Ok(None) => Packed::default(),
        Err(Stop::TooLarge(reason)) => failed(NOTICE_TOO_LARGE, &reason),
        Err(Stop::Shrunk(file)) => failed(
            NOTICE_SKIPPED,
            &format!("{file} changed while it was read; the session files are not stored"),
        ),
        Err(Stop::Io(error)) => failed(
            NOTICE_SKIPPED,
            &format!("the session files could not be read: {error}"),
        ),
    };
    if skipped > 0 {
        packed.notices.push(warning(
            NOTICE_SKIPPED,
            format!(
                "{skipped} entries of the session files were left out: symbolic links, hard \
                 links and special files are not stored"
            ),
        ));
    }
    packed
}

fn warning(code: &str, message: String) -> Notice {
    Notice {
        level: NoticeLevel::Warning as i32,
        code: code.to_string(),
        message,
    }
}

fn failed(code: &str, message: &str) -> Packed {
    tracing::warn!(code, message, "no session state is stored");
    Packed {
        archive: Vec::new(),
        notices: vec![warning(code, message.to_string())],
    }
}

/// zstd level of the archive. Restore declines windows above 8 MiB, so the window is set
/// explicitly (`2^23`, never long mode); the level only trades time for size.
const ZSTD_LEVEL: i32 = 9;
const ZSTD_WINDOW_LOG: u32 = 23;

fn encode(tar: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), ZSTD_LEVEL)?;
    encoder.window_log(ZSTD_WINDOW_LOG)?;
    encoder.write_all(tar)?;
    encoder.finish()
}

/// Compresses the tar stream; an archive over the limit is no archive.
fn compress(tar: &[u8]) -> Packed {
    let archive = match encode(tar) {
        Ok(archive) => archive,
        Err(error) => {
            return failed(
                NOTICE_SKIPPED,
                &format!("the session files could not be compressed: {error}"),
            );
        }
    };
    if archive.len() > SESSION_STATE_MAX_BYTES {
        return failed(
            NOTICE_TOO_LARGE,
            &format!(
                "the session files take {} bytes compressed, over the limit of {} bytes",
                archive.len(),
                SESSION_STATE_MAX_BYTES
            ),
        );
    }
    Packed {
        archive,
        notices: Vec::new(),
    }
}

/// Why the walk stopped.
enum Stop {
    TooLarge(String),
    Shrunk(String),
    Io(io::Error),
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::FileTooLarge {
            return Self::TooLarge(format!(
                "the session files are over the limit of {MAX_TAR_BYTES} bytes uncompressed"
            ));
        }
        Self::Io(error)
    }
}

impl From<Errno> for Stop {
    fn from(errno: Errno) -> Self {
        io::Error::from(errno).into()
    }
}

/// The tar stream in memory, refusing to grow beyond [`MAX_TAR_BYTES`]. The compressor reads its
/// whole source, so the stream is kept until the walk is done.
#[derive(Default)]
struct LimitedBuffer(Vec<u8>);

impl Write for LimitedBuffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.0.len() + data.len() > MAX_TAR_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The uncompressed tar stream of the declared directories; `None` if none of them exists.
fn build(
    home: &Path,
    dirs: &[String],
    hook: &mut dyn FnMut(Stage<'_>),
    skipped: &mut usize,
) -> Result<Option<Vec<u8>>, Stop> {
    let home_fd = open_home(home)?;
    let mut walker = Walker {
        builder: tar::Builder::new(LimitedBuffer::default()),
        entries: 0,
        skipped: 0,
        hook,
    };
    for dir in dirs {
        let Some(fd) = open_declared(&home_fd, dir, &mut walker.skipped)? else {
            continue;
        };
        walker.append_dir(Path::new(dir))?;
        walker.walk(&fd, Path::new(dir))?;
    }
    *skipped = walker.skipped;
    if walker.entries == 0 {
        return Ok(None);
    }
    walker.builder.finish()?;
    Ok(Some(walker.builder.into_inner()?.0))
}

/// Opens a declared directory component by component; a missing one is skipped silently, a
/// symbolic link or anything else that is not a directory counts as a skipped entry.
fn open_declared(
    home_fd: &OwnedFd,
    dir: &str,
    skipped: &mut usize,
) -> Result<Option<OwnedFd>, Stop> {
    let mut fd = home_fd.try_clone()?;
    for component in dir.split('/') {
        fd = match open_dir(&fd, OsStr::new(component)) {
            Ok(next) => next,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                *skipped += 1;
                return Ok(None);
            }
        };
    }
    Ok(Some(fd))
}

struct Walker<'a> {
    builder: tar::Builder<LimitedBuffer>,
    entries: usize,
    skipped: usize,
    hook: &'a mut dyn FnMut(Stage<'_>),
}

impl Walker<'_> {
    /// Appends the entries below the open directory `dir` (named `rel` in the archive).
    fn walk(&mut self, dir: &OwnedFd, rel: &Path) -> Result<(), Stop> {
        let mut names: Vec<OsString> = Dir::read_from(dir)?
            .filter_map(Result::ok)
            .map(|entry| OsStr::from_bytes(entry.file_name().to_bytes()).to_os_string())
            .filter(|name| name != "." && name != "..")
            // One more than the limit is enough to exceed it: a directory with millions of entries
            // is never listed whole.
            .take(MAX_ENTRIES + 1)
            .collect();
        names.sort();
        (self.hook)(Stage::Listed(rel));
        for name in names {
            self.visit(dir, &name, &rel.join(&name))?;
        }
        Ok(())
    }

    /// Opens one entry without following a symbolic link or blocking on a FIFO, and decides on
    /// what the open descriptor says it is.
    fn visit(&mut self, dir: &OwnedFd, name: &OsStr, rel: &Path) -> Result<(), Stop> {
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let fd = match openat(dir, name, flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(()),
            // A symbolic link (`ELOOP`), a socket, no permission.
            Err(_) => {
                self.skipped += 1;
                return Ok(());
            }
        };
        let stat = fstat(&fd)?;
        (self.hook)(Stage::Statted(rel));
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory => {
                self.append_dir(rel)?;
                self.walk(&fd, rel)
            }
            FileType::RegularFile if stat.st_nlink == 1 => {
                self.append_file(fd, rel, u64::try_from(stat.st_size).unwrap_or(0))
            }
            _ => {
                self.skipped += 1;
                Ok(())
            }
        }
    }

    fn count_entry(&mut self) -> Result<(), Stop> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(Stop::TooLarge(format!(
                "the session files have more than {MAX_ENTRIES} entries"
            )));
        }
        Ok(())
    }

    /// Mode bits only, no owner and no times.
    fn header(kind: EntryType, size: u64, mode: u32) -> Header {
        let mut header = Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(size);
        header.set_mode(mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header
    }

    fn append_dir(&mut self, rel: &Path) -> Result<(), Stop> {
        self.count_entry()?;
        let mut header = Self::header(EntryType::Directory, 0, 0o700);
        let mut named = rel.as_os_str().to_os_string();
        named.push("/");
        self.builder
            .append_data(&mut header, Path::new(&named), io::empty())?;
        Ok(())
    }

    /// Appends a regular file, reading at most the size its descriptor reported: a file that
    /// comes up short stops packing, so a stale size never lands in the archive.
    fn append_file(&mut self, fd: OwnedFd, rel: &Path, size: u64) -> Result<(), Stop> {
        self.count_entry()?;
        let room = MAX_TAR_BYTES.saturating_sub(self.builder.get_ref().0.len());
        if usize::try_from(size).map_or(true, |size| size > room) {
            return Err(Stop::TooLarge(format!(
                "{} is larger than the room left for the session files",
                rel.display()
            )));
        }
        let mut data = Vec::new();
        File::from(fd).take(size).read_to_end(&mut data)?;
        if data.len() as u64 != size {
            return Err(Stop::Shrunk(rel.display().to_string()));
        }
        let mut header = Self::header(EntryType::Regular, size, 0o600);
        self.builder
            .append_data(&mut header, rel, data.as_slice())?;
        Ok(())
    }
}
