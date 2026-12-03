//! The renewal margin of expiring credential tokens: the one rule for every credential kind that
//! has an expiry.

use jiff::{SignedDuration, Timestamp};

/// The longest renewal margin.
const MAX_MARGIN: SignedDuration = SignedDuration::from_mins(10);

/// The longest margin of the refresh sweep: it renews earlier than a use does, so a grant nobody
/// uses is renewed before a use would find it due.
pub const SWEEP_MAX_MARGIN: SignedDuration = SignedDuration::from_mins(15);

/// How long before `expires_at` a token is renewed: 10 minutes, or half the token's lifetime
/// (`expires_at - obtained_at`) if that is shorter.
pub fn renewal_margin(obtained_at: Timestamp, expires_at: Timestamp) -> SignedDuration {
    capped_margin(MAX_MARGIN, obtained_at, expires_at)
}

/// Whether the refresh sweep renews a token at `now`: it expires within [`SWEEP_MAX_MARGIN`], or
/// within half its lifetime if that is shorter. A token without a known expiry never is.
pub fn is_due_for_sweep(obtained_at: Timestamp, expires_at: Timestamp, now: Timestamp) -> bool {
    expires_at.duration_since(now) <= capped_margin(SWEEP_MAX_MARGIN, obtained_at, expires_at)
}

/// Whether a token may still be handed out: it is valid for longer than its renewal margin.
pub fn is_fresh(obtained_at: Timestamp, expires_at: Timestamp, now: Timestamp) -> bool {
    expires_at.duration_since(now) > renewal_margin(obtained_at, expires_at)
}

fn capped_margin(
    cap: SignedDuration,
    obtained_at: Timestamp,
    expires_at: Timestamp,
) -> SignedDuration {
    cap.min(expires_at.duration_since(obtained_at) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH + SignedDuration::from_mins(minutes)
    }

    #[test]
    fn short_lived_token_is_fresh_after_4_minutes_and_not_after_5() {
        let (obtained, expires) = (at(0), at(10));
        assert!(is_fresh(obtained, expires, at(4)));
        assert!(!is_fresh(obtained, expires, at(5)));
    }

    #[test]
    fn one_hour_token_is_fresh_with_11_minutes_left_and_not_with_9() {
        let (obtained, expires) = (at(0), at(60));
        assert_eq!(
            renewal_margin(obtained, expires),
            SignedDuration::from_mins(10)
        );
        assert!(is_fresh(obtained, expires, at(49)));
        assert!(!is_fresh(obtained, expires, at(51)));
    }

    #[test]
    fn sweep_renews_a_one_hour_token_15_minutes_early_and_a_short_one_at_half_its_life() {
        let hour = (at(0), at(60));
        assert!(!is_due_for_sweep(hour.0, hour.1, at(44)));
        assert!(is_due_for_sweep(hour.0, hour.1, at(45)));
        let short = (at(0), at(10));
        assert!(!is_due_for_sweep(short.0, short.1, at(4)));
        assert!(is_due_for_sweep(short.0, short.1, at(5)));
    }

    #[test]
    fn expired_token_is_never_fresh() {
        assert!(!is_fresh(at(0), at(60), at(61)));
    }
}
