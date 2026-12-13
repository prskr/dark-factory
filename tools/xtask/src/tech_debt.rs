//! `cargo xtask tech-debt <check|list|for|next-id>`: the register in `docs/tech-debt/`.
//!
//! One file per entry, `TD-<n>.md`: TOML front matter between `+++` lines, then a Markdown body
//! (`docs/tech-debt/README.md` describes the format). `NEXT_ID` holds the next free ID.
//!
//! - `check` fails for a malformed register (stray file, bad front matter, missing path, a body
//!   without `**Fix:**`, a counter that is not above every ID).
//! - `list` prints one row per entry, sorted by ID.
//! - `for <path>...` and `for --since <rev>` print the entries whose paths match the given or the
//!   changed files.
//! - `for --change <dir>` fails and lists, in the error, the entries that match the repo paths an
//!   `OpenSpec` change names in backticks and whose ID the change does not mention.
//! - `next-id` prints the next free ID and advances `NEXT_ID`.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::common;

const DIR: &str = "docs/tech-debt";
const NEXT_ID_FILE: &str = "NEXT_ID";
const OTHER_FILES: [&str; 3] = ["README.md", "accepted.md", NEXT_ID_FILE];
/// Roots below which a change may name a file by its crate (`factory-agent/src/…`).
const CRATE_ROOTS: [&str; 2] = ["crates/", "plugins/"];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Severity {
    Low,
    Medium,
    High,
}

impl Severity {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    title: String,
    severity: Severity,
    area: String,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    locations: Vec<String>,
    #[serde(default)]
    issue: String,
    // Read by people, not by a subcommand.
    #[expect(
        dead_code,
        reason = "front matter field, validated by deny_unknown_fields"
    )]
    origin: String,
}

struct Loaded {
    id: u32,
    entry: Entry,
    body: String,
}

/// An entry that matches a path: `TD-<n> | <title> | <matching path>`.
struct Hit {
    id: u32,
    title: String,
    path: String,
}

impl std::fmt::Display for Hit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TD-{} | {} | {}", self.id, self.title, self.path)
    }
}

pub(crate) const USAGE: &str =
    "tech-debt check | list | next-id | for <path>... | for --since <rev> | for --change <dir>";

#[expect(clippy::print_stdout, reason = "CLI output")]
pub(crate) fn run(root: &Path, args: &[&str]) -> Result<()> {
    let out = execute(root, args)?;
    if !out.is_empty() {
        println!("{out}");
    }
    Ok(())
}

/// The text a subcommand prints. `args` are the arguments after `tech-debt`.
fn execute(root: &Path, args: &[&str]) -> Result<String> {
    match args {
        ["check"] => common::report("tech-debt check", &check(root)?).map(|()| String::new()),
        ["list"] => Ok(load_valid(root)?
            .iter()
            .map(list_row)
            .collect::<Vec<_>>()
            .join("\n")),
        ["next-id"] => Ok(next_id(root)?.to_string()),
        ["for", "--since", rev] => lookup(root, &changed_files(root, rev)?),
        ["for", "--change", dir] => {
            let hits = change_hits(root, &root.join(dir))?;
            if hits.is_empty() {
                return Ok(String::new());
            }
            bail!(
                "{} register hit(s) are not mentioned in {dir}: name each entry in the proposal (fixed, or out of scope with a reason)\n{}",
                hits.len(),
                render_hits(&hits)
            )
        }
        ["for", paths @ ..] if !paths.is_empty() => lookup(
            root,
            &paths.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>(),
        ),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

fn list_row(e: &Loaded) -> String {
    let issue = if e.entry.issue.is_empty() {
        String::new()
    } else {
        format!(" ({})", e.entry.issue)
    };
    format!(
        "TD-{} | {} | {} | {}{issue}",
        e.id,
        e.entry.severity.as_str(),
        e.entry.area,
        e.entry.title
    )
}

fn lookup(root: &Path, given: &[String]) -> Result<String> {
    let given: Vec<String> = given.iter().map(|g| dir_form(root, g)).collect();
    Ok(render_hits(&find(&load_valid(root)?, &given)))
}

/// `path` with a trailing `/` when it names an existing directory, so that it matches the entries
/// below it (`paths_match`); otherwise unchanged.
fn dir_form(root: &Path, path: &str) -> String {
    if !path.ends_with('/') && root.join(path).is_dir() {
        format!("{path}/")
    } else {
        path.to_owned()
    }
}

/// The entries, or an error that lists the violations of the files that are not well-formed.
fn load_valid(root: &Path) -> Result<Vec<Loaded>> {
    let (entries, violations) = load(root)?;
    common::report("tech-debt", &violations)?;
    Ok(entries)
}

/// The ID of a file name `TD-<n>.md`, `None` for any other name. A leading zero is rejected by
/// `load`.
fn entry_number(name: &str) -> Option<&str> {
    let digits = name.strip_prefix("TD-")?.strip_suffix(".md")?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

/// Splits `+++` TOML front matter from the body.
fn split_front_matter(text: &str) -> Result<(&str, &str)> {
    let rest = text
        .strip_prefix("+++\n")
        .context("front matter must start with a `+++` line")?;
    let end = rest
        .find("\n+++\n")
        .map(|i| (i, i + 5))
        .or_else(|| rest.strip_suffix("\n+++").map(|r| (r.len(), rest.len())))
        .context("front matter has no closing `+++` line")?;
    Ok((
        rest.get(..end.0).unwrap_or_default(),
        rest.get(end.1..).unwrap_or_default(),
    ))
}

fn parse_entry(text: &str) -> Result<(Entry, String)> {
    let (front, body) = split_front_matter(text)?;
    let entry = toml::from_str(front).context("front matter")?;
    Ok((entry, body.to_owned()))
}

/// Every well-formed entry, plus the violations of the files that are not.
fn load(root: &Path) -> Result<(Vec<Loaded>, Vec<String>)> {
    let dir = root.join(DIR);
    let mut entries = Vec::new();
    let mut violations = Vec::new();
    for item in std::fs::read_dir(&dir).with_context(|| dir.display().to_string())? {
        let name = item?.file_name().to_string_lossy().into_owned();
        if OTHER_FILES.contains(&name.as_str()) {
            continue;
        }
        let Some(digits) = entry_number(&name) else {
            violations.push(format!(
                "{DIR}/{name}: not an entry (`TD-<n>.md`), README.md, accepted.md or NEXT_ID"
            ));
            continue;
        };
        if digits.starts_with('0') {
            violations.push(format!(
                "{DIR}/{name}: the ID has a leading zero; name it `TD-{}.md`",
                digits.trim_start_matches('0')
            ));
            continue;
        }
        let Ok(id) = digits.parse() else {
            violations.push(format!("{DIR}/{name}: the ID is too large"));
            continue;
        };
        let text =
            std::fs::read_to_string(dir.join(&name)).with_context(|| format!("{DIR}/{name}"))?;
        match parse_entry(&text) {
            Ok((entry, body)) => entries.push(Loaded { id, entry, body }),
            Err(e) => violations.push(format!("{DIR}/{name}: {e:#}")),
        }
    }
    entries.sort_by_key(|e| e.id);
    Ok((entries, violations))
}

fn check(root: &Path) -> Result<Vec<String>> {
    let (entries, mut violations) = load(root)?;
    for Loaded { id, entry, body } in &entries {
        let file = format!("{DIR}/TD-{id}.md");
        if entry.paths.is_empty() && entry.locations.is_empty() {
            violations.push(format!("{file}: `paths` and `locations` are both empty"));
        }
        for path in &entry.paths {
            let target = root.join(path);
            if path.ends_with('/') && !target.is_dir() {
                violations.push(format!("{file}: directory `{path}` does not exist"));
            } else if !path.ends_with('/') && target.is_dir() {
                violations.push(format!("{file}: `{path}` is a directory; end it with `/`"));
            } else if !path.ends_with('/') && !target.is_file() {
                violations.push(format!(
                    "{file}: `{path}` does not exist (stale entry: update or delete it)"
                ));
            }
        }
        if !body.contains("**Fix:**") {
            violations.push(format!("{file}: the body has no `**Fix:**` line"));
        }
    }
    let highest = entries.iter().map(|e| e.id).max().unwrap_or(0);
    match read_next_id(root) {
        Ok(next) if next <= highest => violations.push(format!(
            "{DIR}/{NEXT_ID_FILE}: {next} is not above the highest ID TD-{highest}"
        )),
        Ok(_) => {}
        Err(e) => violations.push(format!("{DIR}/{NEXT_ID_FILE}: {e:#}")),
    }
    Ok(violations)
}

fn read_next_id(root: &Path) -> Result<u32> {
    let path = root.join(DIR).join(NEXT_ID_FILE);
    std::fs::read_to_string(&path)
        .with_context(|| path.display().to_string())?
        .trim()
        .parse()
        .context("must hold one number")
}

fn next_id(root: &Path) -> Result<u32> {
    let id = read_next_id(root)?;
    let path = root.join(DIR).join(NEXT_ID_FILE);
    std::fs::write(&path, format!("{}\n", id + 1)).with_context(|| path.display().to_string())?;
    Ok(id)
}

/// A path of an entry and a given path match when they are equal, or one is a directory (ends
/// with `/`) and the other lies below it.
fn paths_match(entry_path: &str, given: &str) -> bool {
    entry_path == given
        || (entry_path.ends_with('/') && given.starts_with(entry_path))
        || (given.ends_with('/') && entry_path.starts_with(given))
}

/// The hits: one per matching entry and given path, ordered by ID.
fn find(entries: &[Loaded], given: &[String]) -> Vec<Hit> {
    let mut hits = Vec::new();
    for e in entries {
        for g in given {
            if e.entry.paths.iter().any(|p| paths_match(p, g)) {
                hits.push(Hit {
                    id: e.id,
                    title: e.entry.title.clone(),
                    path: g.clone(),
                });
            }
        }
    }
    hits
}

fn changed_files(root: &Path, rev: &str) -> Result<Vec<String>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--name-only"])
        .arg(format!("{rev}...HEAD"))
        .output()
        .context("git diff")?;
    if !out.status.success() {
        bail!(
            "git diff {rev}...HEAD failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// The first of `token`, `crates/<token>`, `plugins/<token>` for which `exists` holds.
fn resolve(token: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    std::iter::once(String::new())
        .chain(CRATE_ROOTS.iter().map(|r| (*r).to_owned()))
        .map(|prefix| format!("{prefix}{token}"))
        .find(|candidate| exists(candidate))
}

/// Drops a trailing line reference (`:786`, `:786-790`).
fn strip_line_reference(token: &str) -> &str {
    match token.rsplit_once(':') {
        Some((path, lines))
            if !lines.is_empty() && lines.bytes().all(|b| b.is_ascii_digit() || b == b'-') =>
        {
            path
        }
        _ => token,
    }
}

/// The repo paths named in backticks: an existing file, an existing directory written with `/`,
/// or a new file below an existing directory.
fn named_paths(root: &Path, text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for line in text.lines() {
        for token in line.split('`').skip(1).step_by(2) {
            let token = strip_line_reference(token);
            if token.is_empty() || token.starts_with('/') || token.contains(char::is_whitespace) {
                continue;
            }
            // `plugins/forgejo` names a directory like `plugins/forgejo/`; a bare word (`x`) does
            // not, it is more often a term than a crate.
            // The first existing candidate decides, so a file wins over a later directory.
            let token = match resolve(token, |p| root.join(p).exists()) {
                Some(found)
                    if token.contains('/')
                        && !token.ends_with('/')
                        && root.join(&found).is_dir() =>
                {
                    format!("{token}/")
                }
                _ => token.to_owned(),
            };
            let is_dir = token.ends_with('/');
            let existing = resolve(&token, |p| {
                let target = root.join(p);
                if is_dir {
                    target.is_dir()
                } else {
                    target.is_file()
                }
            });
            let planned = || {
                let (parent, _) = token.rsplit_once('/')?;
                let prefix = resolve(parent, |p| root.join(p).is_dir())?
                    .strip_suffix(parent)?
                    .to_owned();
                Some(format!("{prefix}{token}"))
            };
            let Some(path) = existing.or_else(|| if is_dir { None } else { planned() }) else {
                continue;
            };
            // A top-level directory (`crates/`) would match nearly every entry.
            if !(is_dir && path.trim_end_matches('/').find('/').is_none()) {
                found.insert(path);
            }
        }
    }
    found
}

fn markdown_files(dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for item in std::fs::read_dir(dir).with_context(|| dir.display().to_string())? {
        let path = item?.path();
        if path.is_dir() {
            markdown_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(std::fs::read_to_string(&path).with_context(|| path.display().to_string())?);
        }
    }
    Ok(())
}

/// Whether `text` contains `id` (`TD-<n>`) as a whole word, so `TD-50` does not mention `TD-5`.
fn mentions(text: &str, id: &str) -> bool {
    text.match_indices(id).any(|(i, _)| {
        let before = text.get(..i).and_then(|t| t.chars().next_back());
        let after = text.get(i + id.len()..).and_then(|t| t.chars().next());
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// The hits for the paths a change names, minus the entries its files mention.
fn change_hits(root: &Path, change: &Path) -> Result<Vec<Hit>> {
    let mut texts = Vec::new();
    markdown_files(change, &mut texts)?;
    let text = texts.join("\n");
    let entries = load_valid(root)?;
    let given: Vec<String> = named_paths(root, &text).into_iter().collect();
    Ok(find(&entries, &given)
        .into_iter()
        .filter(|hit| !mentions(&text, &format!("TD-{}", hit.id)))
        .collect())
}

fn render_hits(hits: &[Hit]) -> String {
    hits.iter()
        .map(Hit::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
