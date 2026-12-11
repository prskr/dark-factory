//! The requests the proxy holds while a board member can still approve them
//! (egress-held-connections design D3 and D4): which holds are active per run, host and port, and
//! how many a sandbox has.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::time::Instant;

/// Held requests per sandbox and gateway pod; further ones are refused at once.
// ponytail: fixed cap, make it a setting if real workloads hit it.
pub(crate) const MAX_PER_SANDBOX: usize = 32;

/// The active holds of a gateway pod.
#[derive(Default)]
pub(crate) struct Holds {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Holds per run.
    per_run: HashMap<String, usize>,
    /// The deadline and the number of the active holds of a run, host and port.
    pairs: HashMap<Pair, (Instant, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Pair {
    run_id: String,
    host: String,
    port: u16,
}

/// A started hold. Ends it when dropped.
pub(crate) struct Hold {
    holds: Arc<Holds>,
    run_id: String,
    pair: Pair,
    /// When the hold ends.
    pub(crate) deadline: Instant,
}

impl Holds {
    /// Starts a hold of `run_id` for `host` and `port` that lasts until `now + hold`, or until the
    /// deadline of an active hold of the same run, host and port. A new deadline is reported with
    /// `report` while the lock is held, so no request joins a hold whose report was not queued.
    /// `None` if the run has [`MAX_PER_SANDBOX`] holds already or `report` returns `false`.
    pub(crate) fn start(
        self: &Arc<Self>,
        run_id: &str,
        host: &str,
        port: u16,
        hold: std::time::Duration,
        report: impl FnOnce() -> bool,
    ) -> Option<Hold> {
        let now = Instant::now();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let count = state.per_run.get(run_id).copied().unwrap_or(0);
        if count >= MAX_PER_SANDBOX {
            return None;
        }
        let pair = Pair {
            run_id: run_id.to_string(),
            host: host.to_string(),
            port,
        };
        let active = state
            .pairs
            .get(&pair)
            .copied()
            .filter(|(deadline, _)| *deadline > now);
        // A joining hold ends with the active one and was reported with it.
        let deadline = if let Some((deadline, holders)) = active {
            state.pairs.insert(pair.clone(), (deadline, holders + 1));
            deadline
        } else {
            if !report() {
                return None;
            }
            // A leftover entry whose deadline passed belongs to holds that are ending.
            let deadline = now + hold;
            state.pairs.insert(pair.clone(), (deadline, 1));
            deadline
        };
        state.per_run.insert(run_id.to_string(), count + 1);
        Some(Hold {
            holds: self.clone(),
            run_id: run_id.to_string(),
            pair,
            deadline,
        })
    }

    #[cfg(test)]
    pub(crate) fn active(&self) -> usize {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.per_run.values().sum()
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut state = self
            .holds
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = state.per_run.get_mut(&self.run_id) {
            *count -= 1;
            if *count == 0 {
                state.per_run.remove(&self.run_id);
            }
        }
        // Only the entry of this hold's own deadline: a newer hold may have replaced it.
        if let Some((deadline, holders)) = state.pairs.get_mut(&self.pair)
            && *deadline == self.deadline
        {
            *holders -= 1;
            if *holders == 0 {
                state.pairs.remove(&self.pair);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const HOLD: Duration = Duration::from_secs(60);

    /// Starts a hold that must report a new deadline.
    fn new_hold(holds: &Arc<Holds>, run_id: &str, host: &str, port: u16) -> Hold {
        let mut reported = false;
        let hold = holds
            .start(run_id, host, port, HOLD, || {
                reported = true;
                true
            })
            .unwrap();
        assert!(reported, "a new hold reports its deadline");
        hold
    }

    /// Starts a hold that must join an active one without reporting.
    fn joined_hold(holds: &Arc<Holds>, run_id: &str, host: &str, port: u16) -> Hold {
        holds
            .start(run_id, host, port, HOLD, || {
                panic!("a joining hold reported")
            })
            .unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn an_overlapping_hold_joins_the_first_deadline() {
        let holds = Arc::new(Holds::default());
        let first = new_hold(&holds, "run-1", "pypi.org", 443);
        tokio::time::advance(Duration::from_secs(30)).await;
        let second = joined_hold(&holds, "run-1", "pypi.org", 443);
        assert_eq!(first.deadline, second.deadline);
        assert_eq!(first.deadline, Instant::now() + Duration::from_secs(30));

        let _other_port = new_hold(&holds, "run-1", "pypi.org", 80);
        let _other_run = new_hold(&holds, "run-2", "pypi.org", 443);
    }

    #[tokio::test(start_paused = true)]
    async fn a_hold_whose_report_is_dropped_registers_nothing_to_join() {
        let holds = Arc::new(Holds::default());
        assert!(
            holds
                .start("run-1", "pypi.org", 443, HOLD, || false)
                .is_none()
        );
        assert_eq!(holds.active(), 0);

        let _next = new_hold(&holds, "run-1", "pypi.org", 443);
        let _joined = joined_hold(&holds, "run-1", "pypi.org", 443);
    }

    #[tokio::test(start_paused = true)]
    async fn a_hold_after_the_deadline_starts_a_new_one() {
        let holds = Arc::new(Holds::default());
        let first = new_hold(&holds, "run-1", "pypi.org", 443);
        tokio::time::advance(HOLD).await;
        let second = new_hold(&holds, "run-1", "pypi.org", 443);
        assert_eq!(second.deadline, Instant::now() + HOLD);
        // The ending hold does not remove the entry of the new one.
        drop(first);
        let third = joined_hold(&holds, "run-1", "pypi.org", 443);
        assert_eq!(third.deadline, second.deadline);
    }

    #[tokio::test(start_paused = true)]
    async fn a_sandbox_holds_at_most_32_requests_and_a_finished_hold_frees_its_slot() {
        let holds = Arc::new(Holds::default());
        let mut started: Vec<_> = (0..MAX_PER_SANDBOX)
            .map(|i| {
                holds
                    .start("run-1", &format!("h{i}.example.com"), 443, HOLD, || true)
                    .unwrap()
            })
            .collect();
        assert!(
            holds
                .start("run-1", "extra.example.com", 443, HOLD, || true)
                .is_none()
        );
        // Joining an active hold of the pair takes a slot too.
        assert!(
            holds
                .start("run-1", "h0.example.com", 443, HOLD, || true)
                .is_none()
        );
        assert!(
            holds
                .start("run-2", "extra.example.com", 443, HOLD, || true)
                .is_some()
        );

        started.pop();
        assert!(
            holds
                .start("run-1", "extra.example.com", 443, HOLD, || true)
                .is_some()
        );
        drop(started);
        assert_eq!(holds.active(), 0);
    }
}
