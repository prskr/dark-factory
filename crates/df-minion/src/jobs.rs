//! The job kinds of the minion: their prompts, input caps, output ceilings and deadlines
//! (factory-minion design D4, D5).

use std::time::Duration;

/// What the minion is asked to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    /// The title of a task or chat, from its description.
    TaskTitle,
    /// The description of a persona, from its system prompt.
    PersonaDescription,
    /// The description of a skill, from its body: what it is for and when to load it.
    SkillDescription,
    /// A structured summary of a transcript.
    ContinuationSummary,
}

impl JobKind {
    /// The name in usage records, logs and `df.minion.jobs`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::TaskTitle => "task-title",
            Self::PersonaDescription => "persona-description",
            Self::SkillDescription => "skill-description",
            Self::ContinuationSummary => "continuation-summary",
        }
    }

    /// The longest input in bytes; longer input is cut on a character boundary.
    pub const fn input_cap(self) -> usize {
        match self {
            Self::TaskTitle => 8 * 1024,
            Self::PersonaDescription | Self::SkillDescription => 32 * 1024,
            Self::ContinuationSummary => 256 * 1024,
        }
    }

    /// The output token ceiling. It leaves room for reasoning; the answer itself is short, and
    /// the length of what is stored is set by sanitizing.
    pub const fn max_output_tokens(self) -> u32 {
        match self {
            Self::TaskTitle => 2048,
            Self::PersonaDescription | Self::SkillDescription => 4096,
            Self::ContinuationSummary => 32768,
        }
    }

    /// How long the caller waits, reasoning time included.
    pub const fn deadline(self) -> Duration {
        match self {
            Self::TaskTitle => Duration::from_secs(60),
            Self::PersonaDescription | Self::SkillDescription => Duration::from_secs(90),
            Self::ContinuationSummary => Duration::from_secs(300),
        }
    }

    /// The longest text in characters that the job stores, for the kinds that ask the model for
    /// a text of a given length. A longer answer gets one retry with its exact length.
    pub const fn text_limit(self) -> Option<usize> {
        match self {
            Self::PersonaDescription => Some(df_core::PERSONA_DESCRIPTION_MAX_CHARS),
            Self::SkillDescription => Some(df_core::skill::DESCRIPTION_MAX_CHARS),
            Self::TaskTitle | Self::ContinuationSummary => None,
        }
    }

    /// What the job is, without the framing of the data block: `prompts/<name>.md`.
    pub fn instructions(self) -> &'static str {
        match self {
            Self::TaskTitle => include_str!("../prompts/task-title.md"),
            Self::PersonaDescription => include_str!("../prompts/persona-description.md"),
            Self::SkillDescription => include_str!("../prompts/skill-description.md"),
            Self::ContinuationSummary => include_str!("../prompts/continuation-summary.md"),
        }
        .trim_end()
    }

    /// The instructions for a job that updates a previous summary: `prompts/<name>-update.md`.
    /// Only the summary job has one; the other kinds use [`Self::instructions`].
    pub fn update_instructions(self) -> &'static str {
        match self {
            Self::ContinuationSummary => {
                include_str!("../prompts/continuation-summary-update.md").trim_end()
            }
            Self::TaskTitle | Self::PersonaDescription | Self::SkillDescription => {
                self.instructions()
            }
        }
    }
}

/// The headings a summary must have, or it is rejected (design D13).
pub(crate) const REQUIRED_SUMMARY_HEADINGS: [&str; 3] =
    ["## Requests and intent", "## User messages", "## Next step"];
