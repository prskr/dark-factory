//! Skill delivery (`iter4-skills`, `acp-harness` "Skill directory replaced on every run"). The
//! runtime owns the skill directories below `HOME`: before the harness starts it validates the
//! paths, empties the directories of the harness profile and writes the skills of `Assign` into
//! its own one, read-only. Every operation is relative to a directory descriptor and opens each
//! component without following links, because the agent can plant links there in an earlier run.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Write as _;
use std::os::fd::OwnedFd;
use std::path::Path;

use anyhow::Context as _;
use df_proto::agent::v1::{AcpHarness, Skill};
use df_proto::transcript::v1::{Notice, NoticeLevel};
use df_sandbox_contract::skill_paths::{check_skill_paths, is_normal_relative_path, paths_overlap};
use rustix::fs::{
    AtFlags, CWD, Dir, FileType, Mode, OFlags, fchmod, mkdirat, openat, statat, unlinkat,
};
use rustix::io::Errno;

/// Notice with the delivered skills.
pub const DELIVERED: &str = "skills.delivered";
/// Notice for a repository skill that has the name of a delivered skill.
pub const REPOSITORY_SKILL_SHADOWED: &str = "skills.repository_skill_shadowed";
/// Notice for skills a harness without a skill directory cannot get.
pub const UNSUPPORTED: &str = "skills.unsupported";

/// The entry of a skill directory, named like the file in `SKILL.md`.
const SKILL_FILE: &str = "SKILL.md";
const DIR_OPEN: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// Replaces the skill directories below `home` as `Assign` describes (design D7, steps 1 to 3).
/// Everything is validated first: an error leaves `home` untouched. Without a `skills_dir` nothing
/// happens.
pub fn deliver(home: &Path, acp: &AcpHarness) -> anyhow::Result<()> {
    validate(acp)?;
    if acp.skills_dir.is_empty() {
        return Ok(());
    }
    ensure_real_home(home)?;
    let home_fd = open_dir(home)?;
    for dir in std::iter::once(&acp.skills_dir).chain(&acp.other_home_skill_dirs) {
        remove_dir_at(&home_fd, dir).with_context(|| format!("empty skill directory `{dir}`"))?;
    }
    if acp.skills.is_empty() {
        return Ok(());
    }
    write_skills(&home_fd, acp).with_context(|| format!("write skills to `{}`", acp.skills_dir))
}

/// [`notices`] for the harness of `assign`; none for another kind of harness.
pub fn notices_of(assign: &df_proto::agent::v1::Assign, repo_dir: &Path) -> Vec<Notice> {
    crate::harness::acp_harness(assign).map_or_default(|acp| notices(acp, repo_dir))
}

/// The notices of the skills of a run: what was delivered (or could not be) and the repository
/// skills that have the name of a delivered one. Derived from `Assign` and the workspace, so a
/// run that did not deliver anything has none.
pub fn notices(acp: &AcpHarness, repo_dir: &Path) -> Vec<Notice> {
    if acp.skills.is_empty() {
        return Vec::new();
    }
    let listed = acp
        .skills
        .iter()
        .map(|skill| format!("{}@{}", skill.name, skill.version))
        .collect::<Vec<_>>()
        .join(", ");
    if acp.skills_dir.is_empty() {
        let message = format!(
            "The harness reads no skills; these skills are not delivered: {listed}. Skills that \
             apply to every run are part of the system prompt."
        );
        return vec![notice(NoticeLevel::Warning, UNSUPPORTED, message)];
    }
    let mut notices = vec![notice(
        NoticeLevel::Info,
        DELIVERED,
        format!("Delivered skills to ~/{}: {listed}.", acp.skills_dir),
    )];
    for skill in &acp.skills {
        for dir in &acp.repository_skill_dirs {
            let skill_md = repo_dir.join(dir).join(&skill.name).join(SKILL_FILE);
            if std::fs::symlink_metadata(&skill_md).is_ok() {
                notices.push(notice(
                    NoticeLevel::Warning,
                    REPOSITORY_SKILL_SHADOWED,
                    format!(
                        "The repository skill `{dir}/{name}` has the name of the factory skill \
                         `{name}`. Which one the harness loads follows its own lookup order; \
                         rename one of them to resolve the clash.",
                        name = skill.name
                    ),
                ));
            }
        }
    }
    notices
}

fn notice(level: NoticeLevel, code: &str, message: String) -> Notice {
    Notice {
        level: level as i32,
        code: code.to_string(),
        message,
    }
}

/// Design D5: every path is relative with normal components, a harness without a skill directory
/// has no other global directories, and the directories below `HOME` do not overlap each other or
/// a harness file. Skill names are one component and unique, skill file paths are normal and do
/// not overlap each other.
fn validate(acp: &AcpHarness) -> anyhow::Result<()> {
    if acp.skills_dir.is_empty() {
        anyhow::ensure!(
            acp.other_home_skill_dirs.is_empty(),
            "other global skill directories need a skill directory"
        );
        return Ok(());
    }
    check_skill_paths(
        Some(&acp.skills_dir),
        &strs(&acp.other_home_skill_dirs),
        &strs(&acp.repository_skill_dirs),
        &acp.files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
    )?;
    let mut names = std::collections::HashSet::new();
    for skill in &acp.skills {
        anyhow::ensure!(
            !skill.name.contains('/') && is_normal_relative_path(&skill.name),
            "skill name `{}` is not one normal path component",
            skill.name
        );
        anyhow::ensure!(
            names.insert(skill.name.as_str()),
            "skill `{}` is listed twice",
            skill.name
        );
        let paths: Vec<&str> = skill.files.iter().map(|f| f.path.as_str()).collect();
        for (index, path) in paths.iter().enumerate() {
            anyhow::ensure!(
                is_normal_relative_path(path),
                "file `{path}` of skill `{}` is not a relative path of normal components",
                skill.name
            );
            anyhow::ensure!(
                !paths
                    .iter()
                    .skip(index + 1)
                    .any(|other| paths_overlap(path, other)),
                "files of skill `{}` overlap at `{path}`",
                skill.name
            );
        }
    }
    Ok(())
}

fn strs(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

/// Fails unless `home` is a directory and neither it nor a parent is a symlink (design D7 step 1;
/// the same rule as `sandbox::aliases` applies to the writable roots, but also without Landlock).
fn ensure_real_home(home: &Path) -> anyhow::Result<()> {
    let mut current = std::path::PathBuf::new();
    for component in home.components() {
        current.push(component);
        let metadata = std::fs::symlink_metadata(&current)
            .with_context(|| format!("home {}: {}", home.display(), current.display()))?;
        anyhow::ensure!(
            !metadata.file_type().is_symlink(),
            "home {} passes through the symlink {}",
            home.display(),
            current.display()
        );
    }
    anyhow::ensure!(
        std::fs::symlink_metadata(home)?.file_type().is_dir(),
        "home {} is not a directory",
        home.display()
    );
    Ok(())
}

fn open_dir(path: &Path) -> anyhow::Result<OwnedFd> {
    openat(CWD, path, DIR_OPEN, Mode::empty())
        .with_context(|| format!("open directory {}", path.display()))
}

/// Removes `relative` below `base` with everything in it. A symlink or file at the path or at one
/// of its parents is removed as itself; its target is not touched.
fn remove_dir_at(base: &OwnedFd, relative: &str) -> anyhow::Result<()> {
    let components: Vec<&str> = relative.split('/').collect();
    let Some((last, parents)) = components.split_last() else {
        return Ok(());
    };
    let mut current = rustix::io::fcntl_dupfd_cloexec(base, 0)?;
    for parent in parents {
        match open_component(&current, parent) {
            Ok(next) => current = next,
            Err(Errno::NOENT) => return Ok(()),
            Err(Errno::LOOP | Errno::NOTDIR) => {
                // A link or a file where a directory belongs: it goes, the target stays.
                return remove_entry(&current, parent);
            }
            Err(error) => return Err(error.into()),
        }
    }
    remove_entry(&current, last)
}

fn open_component(parent: &OwnedFd, name: &str) -> Result<OwnedFd, Errno> {
    openat(parent, name, DIR_OPEN, Mode::empty())
}

/// Removes the entry `name` of `parent`: a directory with everything below it, anything else as
/// itself. Modes change only on directories opened without following links.
fn remove_entry(parent: &OwnedFd, name: &str) -> anyhow::Result<()> {
    let stat = match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(Errno::NOENT) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        unlinkat(parent, name, AtFlags::empty())?;
        return Ok(());
    }
    let dir = match open_component(parent, name) {
        Ok(dir) => dir,
        // Replaced by a link between the check and the open: remove the link.
        Err(Errno::LOOP | Errno::NOTDIR) => {
            unlinkat(parent, name, AtFlags::empty())?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    // The directories are read-only after delivery; removing an entry needs write access.
    fchmod(&dir, Mode::from_raw_mode(0o700))?;
    for entry in list(&dir)? {
        remove_entry(&dir, &entry)?;
    }
    unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    Ok(())
}

fn list(dir: &OwnedFd) -> anyhow::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != "." && name != ".." {
            names.push(name);
        }
    }
    Ok(names)
}

/// What a skill directory holds: directories and files, by name.
enum Node {
    Dir(BTreeMap<String, Node>),
    File { content: Vec<u8>, executable: bool },
}

fn skills_tree(skills: &[Skill]) -> BTreeMap<String, Node> {
    let mut root = BTreeMap::new();
    for skill in skills {
        let mut tree = BTreeMap::new();
        for file in &skill.files {
            insert_file(
                &mut tree,
                &file.path,
                file.content.as_bytes(),
                file.executable,
            );
        }
        root.insert(skill.name.clone(), Node::Dir(tree));
    }
    root
}

fn insert_file(tree: &mut BTreeMap<String, Node>, path: &str, content: &[u8], executable: bool) {
    match path.split_once('/') {
        Some((dir, rest)) => {
            let entry = tree
                .entry(dir.to_string())
                .or_insert_with(|| Node::Dir(BTreeMap::new()));
            if let Node::Dir(children) = entry {
                insert_file(children, rest, content, executable);
            }
        }
        None => {
            tree.insert(
                path.to_string(),
                Node::File {
                    content: content.to_vec(),
                    executable,
                },
            );
        }
    }
}

fn write_skills(home: &OwnedFd, acp: &AcpHarness) -> anyhow::Result<()> {
    let mut current = rustix::io::fcntl_dupfd_cloexec(home, 0)?;
    let components: Vec<&str> = acp.skills_dir.split('/').collect();
    let Some((last, parents)) = components.split_last() else {
        return Ok(());
    };
    for parent in parents {
        current = open_or_create_dir(&current, parent)?;
    }
    let skills_dir = open_or_create_dir(&current, last)?;
    write_tree(&skills_dir, &skills_tree(&acp.skills))
}

/// Opens the directory `name` of `parent`, creating it. A link or file in its place is removed
/// first (a link is never followed).
fn open_or_create_dir(parent: &OwnedFd, name: &str) -> anyhow::Result<OwnedFd> {
    for _attempt in 0..2 {
        match open_component(parent, name) {
            Ok(dir) => return Ok(dir),
            Err(Errno::NOENT) => {}
            Err(Errno::LOOP | Errno::NOTDIR) => unlinkat(parent, name, AtFlags::empty())?,
            Err(error) => return Err(error.into()),
        }
        match mkdirat(parent, name, Mode::from_raw_mode(0o755)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
    }
    open_component(parent, name).with_context(|| format!("open directory `{name}`"))
}

/// Writes `tree` into `dir` and makes `dir` read-only afterwards; the directories below it follow.
fn write_tree(dir: &OwnedFd, tree: &BTreeMap<String, Node>) -> anyhow::Result<()> {
    for (name, node) in tree {
        match node {
            Node::Dir(children) => {
                let child = create_dir(dir, name)?;
                write_tree(&child, children)?;
            }
            Node::File {
                content,
                executable,
            } => write_file(dir, name, content, *executable)?,
        }
    }
    fchmod(dir, Mode::from_raw_mode(0o555))?;
    Ok(())
}

/// Creates the new directory `name`; it must not exist (the parent was emptied or is new).
fn create_dir(parent: &OwnedFd, name: &str) -> anyhow::Result<OwnedFd> {
    mkdirat(parent, name, Mode::from_raw_mode(0o755))
        .with_context(|| format!("create directory `{name}`"))?;
    Ok(open_component(parent, name)?)
}

fn write_file(dir: &OwnedFd, name: &str, content: &[u8], executable: bool) -> anyhow::Result<()> {
    let fd = openat(
        dir,
        OsStr::new(name),
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .with_context(|| format!("create file `{name}`"))?;
    let mut file = File::from(fd);
    file.write_all(content)
        .with_context(|| format!("write file `{name}`"))?;
    let mode = if executable { 0o555 } else { 0o444 };
    fchmod(&file, Mode::from_raw_mode(mode))?;
    Ok(())
}
