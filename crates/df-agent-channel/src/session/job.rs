//! The wire form of a job's end.

use std::time::Duration;

use df_db::jobs::{EndedJob, JobEnd};
use df_proto::agent::v1::{self as wire, JobEnded};

/// `job` as the database takes it. An unknown `end` counts as an exit, a negative or missing
/// duration as zero.
pub(super) fn ended(job: JobEnded) -> EndedJob {
    let end = match job.end() {
        wire::JobEnd::TimedOut => JobEnd::TimedOut,
        wire::JobEnd::Exited | wire::JobEnd::Unspecified => JobEnd::Exited,
    };
    let seconds = job.duration.as_ref().map_or(0, |d| d.seconds);
    EndedJob {
        end,
        duration: Duration::from_secs(u64::try_from(seconds).unwrap_or_default()),
        job_id: job.job_id,
        command: job.command,
        log_path: job.log_path,
        exit_code: job.exit_code,
        signal: job.signal,
        output_tail: job.output_tail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use df_proto::pbjson_types;

    #[test]
    fn an_unknown_end_is_an_exit_and_a_negative_or_missing_duration_is_zero() {
        let seconds = |seconds| Some(pbjson_types::Duration { seconds, nanos: 0 });
        let cases = [
            (wire::JobEnd::Unspecified, seconds(7), JobEnd::Exited, 7),
            (wire::JobEnd::Exited, seconds(-7), JobEnd::Exited, 0),
            (wire::JobEnd::TimedOut, None, JobEnd::TimedOut, 0),
        ];
        for (end, duration, expected_end, expected_seconds) in cases {
            let job = ended(JobEnded {
                end: end.into(),
                duration,
                ..JobEnded::default()
            });
            assert_eq!(
                (job.end, job.duration),
                (expected_end, Duration::from_secs(expected_seconds)),
                "{end:?} {duration:?}"
            );
        }
    }
}
