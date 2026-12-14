//! Routine schedules: a five-field cron expression evaluated in an IANA timezone.

use croner::Cron;
use croner::parser::CronParser;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use thiserror::Error;

/// Why a schedule or its timezone is rejected. The routine form shows each at its own field.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ScheduleError {
    #[error(
        "Not a cron expression. Use five fields: minute, hour, day of month, month, day of week."
    )]
    InvalidSchedule,
    #[error("Unknown timezone. Use an IANA name such as Europe/Berlin or UTC.")]
    UnknownTimezone,
}

impl ScheduleError {
    /// The form field the error belongs at: `schedule` or `timezone`.
    #[must_use]
    pub const fn field(&self) -> &'static str {
        match self {
            Self::InvalidSchedule => "schedule",
            Self::UnknownTimezone => "timezone",
        }
    }
}

/// A parsed cron expression with its timezone.
#[derive(Debug, Clone)]
pub struct Schedule {
    cron: Cron,
    tz: TimeZone,
}

impl Schedule {
    /// Parses a cron expression with exactly five whitespace-separated fields (no seconds, no
    /// aliases such as `@daily`) and looks the timezone up in the compiled-in tz database.
    pub fn parse(expr: &str, tz: &str) -> Result<Self, ScheduleError> {
        let tz = TimeZone::get(tz).map_err(|_unknown_zone| ScheduleError::UnknownTimezone)?;
        if expr.split_whitespace().count() != 5 {
            return Err(ScheduleError::InvalidSchedule);
        }
        let cron = CronParser::new()
            .parse(expr)
            .map_err(|_not_cron| ScheduleError::InvalidSchedule)?;
        Ok(Self { cron, tz })
    }

    /// The first time after `after` that the schedule matches, `None` if there is none.
    pub fn next_after(&self, after: Timestamp) -> Option<Timestamp> {
        let local = after.to_zoned_datetime(self.tz.clone());
        let next = self.cron.find_next_occurrence(&local, false).ok()?;
        Some(next.timestamp())
    }

    /// `at` as a zoned time in the schedule's timezone.
    pub fn in_zone(&self, at: Timestamp) -> jiff::ZonedDateTime {
        at.to_zoned_datetime(self.tz.clone())
    }
}

/// The IANA timezone names of the compiled-in tz database, sorted.
pub fn timezone_names() -> Vec<String> {
    let mut names: Vec<String> = jiff::tz::db().available().map(|n| n.to_string()).collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(expr: &str, tz: &str, after: &str) -> String {
        let schedule = Schedule::parse(expr, tz).unwrap();
        schedule
            .next_after(after.parse().unwrap())
            .unwrap()
            .to_string()
    }

    #[test]
    fn nightly_schedule_fires_at_local_time_converted_to_utc() {
        assert_eq!(
            next("0 2 * * *", "Europe/Berlin", "2026-11-03T10:00:00Z"),
            "2026-11-04T01:00:00Z"
        );
    }

    #[test]
    fn firing_stays_at_the_same_local_time_across_the_end_of_daylight_saving() {
        // DST ends in Europe/Berlin on 2026-10-25.
        assert_eq!(
            next("0 2 * * *", "Europe/Berlin", "2026-10-23T12:00:00Z"),
            "2026-10-24T00:00:00Z"
        );
        assert_eq!(
            next("0 2 * * *", "Europe/Berlin", "2026-10-25T12:00:00Z"),
            "2026-10-26T01:00:00Z"
        );
    }

    #[test]
    fn skipped_local_time_fires_once_at_the_next_valid_instant() {
        // 02:30 does not exist in Europe/Berlin on 2026-03-29 (01:59 CET -> 03:00 CEST).
        let schedule = Schedule::parse("30 2 * * *", "Europe/Berlin").unwrap();
        let first = schedule
            .next_after("2026-03-28T12:00:00Z".parse().unwrap())
            .unwrap();
        let second = schedule.next_after(first).unwrap();
        // 03:00 CEST, the first instant after the gap.
        assert_eq!(first.to_string(), "2026-03-29T01:00:00Z");
        assert_eq!(second.to_string(), "2026-03-30T00:30:00Z");
    }

    #[test]
    fn seconds_aliases_and_words_are_invalid_schedules() {
        for expr in ["0 0 2 * * *", "@daily", "every night", "", "61 * * * *"] {
            assert_eq!(
                Schedule::parse(expr, "UTC").unwrap_err(),
                ScheduleError::InvalidSchedule,
                "{expr}"
            );
        }
    }

    #[test]
    fn unknown_timezone_is_rejected() {
        assert_eq!(
            Schedule::parse("0 2 * * *", "Europe/Atlantis").unwrap_err(),
            ScheduleError::UnknownTimezone
        );
    }

    #[test]
    fn each_error_names_the_field_it_belongs_at() {
        assert_eq!(ScheduleError::InvalidSchedule.field(), "schedule");
        assert_eq!(ScheduleError::UnknownTimezone.field(), "timezone");
    }

    #[test]
    fn timezone_names_include_utc_and_berlin() {
        let names = timezone_names();
        assert!(names.iter().any(|n| n == "UTC"));
        assert!(names.iter().any(|n| n == "Europe/Berlin"));
    }
}
