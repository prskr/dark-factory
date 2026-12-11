//! Skills: Markdown instructions a harness loads on demand (`specs/skills/spec.md`). A skill has a
//! name, a description, a body and supporting text files; Dark Factory renders its `SKILL.md`.
//! Built-in skills ship with the release, embedded from `crates/df-core/skills/`.

use std::sync::LazyLock;

use df_sandbox_contract::skill_paths::{is_normal_relative_path, paths_overlap};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Longest skill name, in characters.
pub const NAME_MAX_CHARS: usize = 64;
/// Longest description, in characters.
pub const DESCRIPTION_MAX_CHARS: usize = 1024;
/// Longest supporting file path, in bytes.
pub const FILE_PATH_MAX_BYTES: usize = 255;
/// Most components of a supporting file path.
pub const FILE_PATH_MAX_COMPONENTS: usize = 8;
/// Most supporting files of one skill.
pub const MAX_FILES: usize = 50;
/// Largest skill (see [`encoded_size`]).
pub const MAX_SKILL_BYTES: usize = 256 * 1024;
/// Largest total of all skills of one run.
pub const MAX_RUN_SKILLS_BYTES: usize = 4 * 1024 * 1024;
/// Names of built-in skills start with this; instance skill names must not.
pub const BUILTIN_PREFIX: &str = "dark-factory-";
/// The built-in skill every run gets.
pub const BASICS_SKILL: &str = "dark-factory-basics";
/// The version of a built-in skill: the Dark Factory version.
pub const DARK_FACTORY_VERSION: &str = env!("CARGO_PKG_VERSION");
/// File name of the skill text inside a skill directory.
pub const SKILL_FILE: &str = "SKILL.md";

/// The built-in skill about agent memory every run gets.
pub const MEMORY_SKILL: &str = "dark-factory-memory";

/// The embedded `SKILL.md` of every built-in skill with its scope, ordered by name.
const BUILTIN_SOURCES: [(&str, SkillScope); 2] = [
    (
        include_str!("../skills/dark-factory-basics/SKILL.md"),
        SkillScope::Always,
    ),
    (
        include_str!("../skills/dark-factory-memory/SKILL.md"),
        SkillScope::Always,
    ),
];

static BUILTINS: LazyLock<Vec<BuiltinSkill>> = LazyLock::new(|| {
    BUILTIN_SOURCES
        .iter()
        .map(|(source, scope)| BuiltinSkill {
            skill: parse_builtin(source),
            scope: *scope,
        })
        .collect()
});

/// A supporting file of a skill: a path relative to the skill's directory and UTF-8 text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFile {
    pub path: String,
    pub content: String,
    pub executable: bool,
}

/// A skill without its storage data (version, author, time).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The `SKILL.md` text without frontmatter.
    pub body: String,
    pub files: Vec<SkillFile>,
}

/// Why a skill is invalid. The message is shown at the form field.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SkillError {
    #[error(
        "Use 1 to {NAME_MAX_CHARS} lowercase letters, digits or hyphens, without a leading, trailing or double hyphen."
    )]
    Name,
    #[error("Names starting with `{BUILTIN_PREFIX}` are reserved for built-in skills.")]
    ReservedName,
    #[error("Describe what the skill is for and when to load it.")]
    DescriptionEmpty,
    #[error("Write the description as one line.")]
    DescriptionMultiline,
    #[error("Use at most {DESCRIPTION_MAX_CHARS} characters.")]
    DescriptionTooLong,
    #[error("Use a path inside the skill: no empty, \".\" or \"..\" parts.")]
    FilePath(String),
    #[error(
        "`{first}` and `{second}` clash: a path cannot be the same as, or a folder of, another."
    )]
    FileConflict { first: String, second: String },
    #[error("Use at most {MAX_FILES} supporting files.")]
    TooManyFiles,
    #[error("The skill is larger than 256 KiB: SKILL.md and its supporting files together.")]
    TooLarge,
}

impl Skill {
    /// Checks an instance skill: the name must not use the built-in prefix.
    pub fn validate_instance(&self) -> Result<(), SkillError> {
        if self.name.starts_with(BUILTIN_PREFIX) {
            return Err(SkillError::ReservedName);
        }
        self.validate_common()
    }

    /// Checks a built-in skill: the name must use the built-in prefix.
    pub fn validate_builtin(&self) -> Result<(), SkillError> {
        if !self.name.starts_with(BUILTIN_PREFIX) {
            return Err(SkillError::Name);
        }
        self.validate_common()
    }

    /// `SKILL.md`: YAML frontmatter with `name` and `description`, then the body. The description
    /// is a JSON string, which is a valid YAML double-quoted scalar, so no text can break out.
    pub fn render_skill_md(&self) -> String {
        let description =
            serde_json::to_string(&self.description).unwrap_or_else(|_failed| String::from("\"\""));
        format!(
            "---\nname: {}\ndescription: {description}\n---\n\n{}",
            self.name, self.body
        )
    }

    /// Every file the skill's directory gets: `SKILL.md` first, then the supporting files.
    pub fn rendered_files(&self) -> Vec<SkillFile> {
        let skill_md = SkillFile {
            path: SKILL_FILE.to_string(),
            content: self.render_skill_md(),
            executable: false,
        };
        std::iter::once(skill_md)
            .chain(self.files.iter().cloned())
            .collect()
    }

    /// What the skill adds to `Assign`, see [`encoded_size`].
    pub fn encoded_size(&self, version: &str) -> usize {
        encoded_size(&self.name, version, &self.rendered_files())
    }

    fn validate_common(&self) -> Result<(), SkillError> {
        validate_name(&self.name)?;
        validate_description(&self.description)?;
        validate_files(&self.files)?;
        if self.encoded_size("") > MAX_SKILL_BYTES {
            return Err(SkillError::TooLarge);
        }
        Ok(())
    }
}

/// Which runs get a built-in skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillScope {
    /// Every run; it cannot be assigned or removed.
    Always,
    /// Assigned to personas and projects like an instance skill.
    Assignable,
}

/// A skill that ships with Dark Factory. Its version is [`DARK_FACTORY_VERSION`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinSkill {
    pub skill: Skill,
    pub scope: SkillScope,
}

/// What a skill adds to `Assign`: its name, its `version` and the path and content of every
/// rendered file, in bytes.
pub fn encoded_size(name: &str, version: &str, rendered_files: &[SkillFile]) -> usize {
    let files: usize = rendered_files
        .iter()
        .map(|file| file.path.len() + file.content.len())
        .sum();
    name.len() + version.len() + files
}

/// Splits a `SKILL.md` text into its frontmatter (between the `---` lines) and the body.
pub fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---\n")?;
    let (front, body) = rest.split_once("\n---\n")?;
    Some((front, body.strip_prefix('\n').unwrap_or(body)))
}

/// Every built-in skill, ordered by name.
pub fn builtin_skills() -> &'static [BuiltinSkill] {
    &BUILTINS
}

/// The built-in skill called `name`.
pub fn builtin_skill(name: &str) -> Option<&'static BuiltinSkill> {
    builtin_skills()
        .iter()
        .find(|builtin| builtin.skill.name == name)
}

/// The built-in skills every run gets.
pub fn always_builtin_skills() -> impl Iterator<Item = &'static BuiltinSkill> {
    builtin_skills()
        .iter()
        .filter(|builtin| builtin.scope == SkillScope::Always)
}

#[derive(Deserialize)]
struct Frontmatter {
    name: String,
    description: String,
}

/// Parses an embedded `SKILL.md`. The embedded files are checked by a test, so a failure here is a
/// programming error of the release.
#[expect(
    clippy::expect_used,
    reason = "embedded at compile time and checked by a test"
)]
fn parse_builtin(source: &str) -> Skill {
    let (front, body) = split_frontmatter(source).expect("built-in skill has frontmatter");
    let front: Frontmatter =
        serde_saphyr::from_str(front).expect("built-in skill frontmatter is valid YAML");
    Skill {
        name: front.name,
        description: front.description,
        body: body.to_string(),
        files: Vec::new(),
    }
}

fn validate_name(name: &str) -> Result<(), SkillError> {
    let length_ok = (1..=NAME_MAX_CHARS).contains(&name.len());
    let chars_ok = name
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    let hyphens_ok = !name.starts_with('-') && !name.ends_with('-') && !name.contains("--");
    if length_ok && chars_ok && hyphens_ok {
        Ok(())
    } else {
        Err(SkillError::Name)
    }
}

fn validate_description(description: &str) -> Result<(), SkillError> {
    if description.trim().is_empty() {
        return Err(SkillError::DescriptionEmpty);
    }
    if description.chars().any(char::is_control) {
        return Err(SkillError::DescriptionMultiline);
    }
    if description.chars().count() > DESCRIPTION_MAX_CHARS {
        return Err(SkillError::DescriptionTooLong);
    }
    Ok(())
}

fn validate_files(files: &[SkillFile]) -> Result<(), SkillError> {
    if files.len() > MAX_FILES {
        return Err(SkillError::TooManyFiles);
    }
    for file in files {
        validate_file_path(&file.path)?;
    }
    for (index, first) in files.iter().enumerate() {
        for second in files.iter().skip(index + 1) {
            if paths_overlap(&first.path, &second.path) {
                return Err(SkillError::FileConflict {
                    first: first.path.clone(),
                    second: second.path.clone(),
                });
            }
        }
    }
    Ok(())
}

fn validate_file_path(path: &str) -> Result<(), SkillError> {
    if !is_normal_relative_path(path)
        || path.len() > FILE_PATH_MAX_BYTES
        || path.split('/').count() > FILE_PATH_MAX_COMPONENTS
        || paths_overlap(path, SKILL_FILE)
    {
        return Err(SkillError::FilePath(path.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
