//! The harness session of a read-only workspace (`read-only-workspace-emptydir` design D4): the
//! runtime packs the session files below `HOME` into a zstd-compressed tar archive when the run
//! ends and restores them into the fresh `HOME` of the next run.
//!
//! The agent controls the files, and the runtime runs outside Landlock. Every path-dependent step
//! therefore works on open file descriptors (`openat` from the `HOME` descriptor, `O_NOFOLLOW`,
//! type and link count from `fstat`), never on paths that can change between two calls.

use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use rustix::fs::{Mode, OFlags, openat};

mod pack;
mod restore;

pub use df_sandbox_contract::session_state::{SESSION_STATE_MAX_BYTES, check_session_state_dir};
pub use pack::{Packed, pack};
#[cfg(test)]
pub(crate) use pack::{Stage, pack_with};
pub use restore::restore;

/// Notice code: entries were left out of the archive, or packing failed (a file changed while it
/// was read, a read error, a compression error, a failed packing task) and the archive is empty.
pub const NOTICE_SKIPPED: &str = "harness.session_state_skipped";
/// Notice code: the session files are over a limit; the control plane drops its state.
pub const NOTICE_TOO_LARGE: &str = "harness.session_state_too_large";
/// Notice code: the stored session state could not be restored; a new session starts.
pub const NOTICE_RESTORE_FAILED: &str = "harness.session_restore_failed";

const MIB: usize = 1024 * 1024;
/// Largest uncompressed tar stream (headers, padded data and end blocks) that is packed. Restore
/// reads 1 MiB more, so packing never produces an archive restore rejects.
const MAX_TAR_BYTES: usize = 64 * MIB;
/// Most entries of an archive.
const MAX_ENTRIES: usize = 10_000;

/// Opens `HOME` as a directory descriptor.
fn open_home(home: &Path) -> io::Result<OwnedFd> {
    Ok(rustix::fs::open(
        home,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

/// Opens `name` below `parent` as a directory; a symbolic link fails.
fn open_dir(parent: impl AsFd, name: &OsStr) -> io::Result<OwnedFd> {
    Ok(openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}
