//! Time text shared by the views. All times are UTC.

use jiff::Timestamp;

/// Month, day and clock of `time`, for example `Oct 03 04:05`.
pub fn short_time(time: Timestamp) -> String {
    time.strftime("%b %d %H:%M").to_string()
}

/// A span as the build list shows it: `45 s`, `3 min 12 s`, `1 h 05 min`. Negative spans (clock
/// skew between replicas) read as zero.
pub fn duration_label(span: jiff::SignedDuration) -> String {
    let seconds = span.as_secs().max(0);
    match seconds {
        ..60 => format!("{seconds} s"),
        60..3600 => format!("{} min {:02} s", seconds / 60, seconds % 60),
        _ => format!("{} h {:02} min", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_in_seconds_minutes_and_hours() {
        use jiff::SignedDuration;
        assert_eq!(duration_label(SignedDuration::from_secs(45)), "45 s");
        assert_eq!(duration_label(SignedDuration::from_secs(192)), "3 min 12 s");
        assert_eq!(
            duration_label(SignedDuration::from_secs(3900)),
            "1 h 05 min"
        );
        assert_eq!(duration_label(SignedDuration::from_secs(-5)), "0 s");
    }

    #[test]
    fn the_short_time_shows_month_day_and_utc_clock() {
        let at: Timestamp = "2026-10-03T04:05:06Z".parse().unwrap();
        assert_eq!(short_time(at), "Oct 03 04:05");
    }
}
