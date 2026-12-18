//! The project setting `continuation_summary`: how the summary for a new run of a task is built.

use std::{fmt, str::FromStr};

use serde::Serialize;

use crate::domain::ParseEnumError;

/// A project's `continuation_summary` setting. The effective strategy is `minion` only while
/// the instance also has a factory minion model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(into = "&'static str")]
pub enum ContinuationSummary {
    /// Built from the transcript, no model call.
    #[default]
    Mechanical,
    /// The factory minion rewrites it after each run.
    Minion,
}

impl ContinuationSummary {
    /// Every value, in the order of a select.
    pub const ALL: &'static [Self] = &[Self::Mechanical, Self::Minion];

    /// The strategy that applies: `minion` only if the project chose it and the instance has a
    /// factory minion model (`minion_on`), else `mechanical` (design D5).
    #[must_use]
    pub const fn effective(self, minion_on: bool) -> Self {
        match (self, minion_on) {
            (Self::Minion, true) => Self::Minion,
            _ => Self::Mechanical,
        }
    }

    /// The stored form (`projects.continuation_summary`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mechanical => "mechanical",
            Self::Minion => "minion",
        }
    }
}

impl fmt::Display for ContinuationSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ContinuationSummary {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|strategy| strategy.as_str() == s)
            .ok_or_else(|| ParseEnumError {
                kind: "continuation summary",
                value: s.to_string(),
            })
    }
}

impl From<ContinuationSummary> for &'static str {
    fn from(strategy: ContinuationSummary) -> Self {
        strategy.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_summary_defaults_to_mechanical_and_round_trips() {
        assert_eq!(
            ContinuationSummary::default(),
            ContinuationSummary::Mechanical
        );
        for value in ContinuationSummary::ALL {
            assert_eq!(
                value.as_str().parse::<ContinuationSummary>().unwrap(),
                *value
            );
        }
        assert!("model".parse::<ContinuationSummary>().is_err());
    }

    #[test]
    fn the_minion_strategy_applies_only_while_the_minion_is_on() {
        use ContinuationSummary::{Mechanical, Minion};

        assert_eq!(Minion.effective(true), Minion);
        assert_eq!(Minion.effective(false), Mechanical);
        assert_eq!(Mechanical.effective(true), Mechanical);
        assert_eq!(Mechanical.effective(false), Mechanical);
    }
}
