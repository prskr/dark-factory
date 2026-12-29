//! Where the time of a transcript page render goes: the phase totals on the `transcript.render`
//! span (`docs/content/observability/telemetry.md`, "Spans").
//!
//! Rendering is synchronous, so a scoped thread-local collector records the phases instead of a
//! parameter through every render function. Only the innermost active phase accumulates time,
//! which makes the totals exclusive: the highlighting inside a Markdown fence or a diff counts
//! as highlighting only, and the phase times add up to at most the duration of the span. Outside
//! a scope nothing is recorded, so live updates and previews keep their cost and cannot leak
//! into another render's totals.

use std::cell::RefCell;
use std::time::{Duration, Instant};

/// A phase of a render the totals distinguish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// `markdown::render*`: Markdown to HTML, without the highlighting of its code fences.
    Markdown,
    /// One highlighting of one text (`highlight::parts`).
    Highlight,
    /// The line diff of a stored file change.
    DiffLine,
    /// The changed words of the line pairs of a diff.
    DiffWord,
}

/// The totals of one render scope.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Totals {
    pub markdown_calls: u64,
    pub markdown_time: Duration,
    pub highlight_calls: u64,
    pub highlight_time: Duration,
    pub diff_line_calls: u64,
    pub diff_line_time: Duration,
    pub diff_word_calls: u64,
    pub diff_word_time: Duration,
}

impl Totals {
    fn call(&mut self, phase: Phase) {
        match phase {
            Phase::Markdown => self.markdown_calls += 1,
            Phase::Highlight => self.highlight_calls += 1,
            Phase::DiffLine => self.diff_line_calls += 1,
            Phase::DiffWord => self.diff_word_calls += 1,
        }
    }

    fn time(&mut self, phase: Phase, elapsed: Duration) {
        match phase {
            Phase::Markdown => self.markdown_time += elapsed,
            Phase::Highlight => self.highlight_time += elapsed,
            Phase::DiffLine => self.diff_line_time += elapsed,
            Phase::DiffWord => self.diff_word_time += elapsed,
        }
    }
}

/// The collector of the current scope: the stack of active phases, the start of the current
/// interval and the totals. The time between two events belongs to the phase on top of the
/// stack, which is what makes the totals exclusive.
struct Collector {
    stack: Vec<Phase>,
    last: Instant,
    totals: Totals,
}

thread_local! {
    static COLLECTOR: RefCell<Option<Collector>> = const { RefCell::new(None) };
}

/// The scope of one page render; [`Scope::finish`] returns its totals. A scope still open when
/// the thread enters the next one is replaced: a panicked render must not poison the next.
pub(crate) struct Scope;

pub(crate) fn enter() -> Scope {
    COLLECTOR.with(|cell| {
        *cell.borrow_mut() = Some(Collector {
            stack: Vec::new(),
            last: Instant::now(),
            totals: Totals::default(),
        });
    });
    Scope
}

impl Scope {
    #[expect(
        clippy::unused_self,
        reason = "a scope guard: finishing consumes the scope, so it cannot finish twice"
    )]
    pub(crate) fn finish(self) -> Totals {
        COLLECTOR.with(|cell| {
            cell.borrow_mut()
                .take()
                .map_or_else(Totals::default, |collector| collector.totals)
        })
    }
}

/// Records one call of `phase` until the returned guard drops. Without a scope the guard does
/// nothing, at the cost of one thread-local access.
pub(crate) fn track(phase: Phase) -> PhaseGuard {
    let active = COLLECTOR.with(|cell| {
        let mut cell = cell.borrow_mut();
        let Some(collector) = cell.as_mut() else {
            return false;
        };
        let now = Instant::now();
        if let Some(top) = collector.stack.last() {
            let elapsed = now.duration_since(collector.last);
            collector.totals.time(*top, elapsed);
        }
        collector.totals.call(phase);
        collector.stack.push(phase);
        collector.last = now;
        true
    });
    PhaseGuard(active)
}

/// The guard of [`track`]; dropping it ends the phase.
pub(crate) struct PhaseGuard(bool);

impl Drop for PhaseGuard {
    fn drop(&mut self) {
        if !self.0 {
            return;
        }
        COLLECTOR.with(|cell| {
            let mut cell = cell.borrow_mut();
            let Some(collector) = cell.as_mut() else {
                return;
            };
            let now = Instant::now();
            if let Some(top) = collector.stack.pop() {
                let elapsed = now.duration_since(collector.last);
                collector.totals.time(top, elapsed);
                collector.last = now;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// Real work so the clock moves between the phase events.
    fn work() {
        std::hint::black_box((0..100_000u64).map(|i| i.wrapping_mul(i)).sum::<u64>());
    }

    #[test]
    fn a_nested_phase_counts_once_and_only_as_its_own() {
        let scope = enter();
        let started = Instant::now();
        {
            let _markdown = track(Phase::Markdown);
            work();
            {
                let _highlight = track(Phase::Highlight);
                work();
            }
            work();
        }
        let totals = scope.finish();
        let total = started.elapsed();

        assert_eq!(totals.markdown_calls, 1);
        assert_eq!(totals.highlight_calls, 1);
        assert_eq!(totals.diff_line_calls, 0);
        assert_eq!(totals.diff_word_calls, 0);
        // Exclusive: the highlight time is not part of the markdown time, and no instant is
        // counted twice.
        assert!(totals.highlight_time > Duration::ZERO);
        assert!(totals.markdown_time > Duration::ZERO);
        assert!(
            totals.markdown_time + totals.highlight_time <= total,
            "markdown {:?} + highlight {:?} > total {total:?}",
            totals.markdown_time,
            totals.highlight_time
        );
        assert!(totals.markdown_time < total);
    }

    #[test]
    fn outside_a_scope_nothing_is_recorded() {
        // No scope: the guard is inert and nothing panics.
        drop(track(Phase::Markdown));

        let scope = enter();
        let totals = scope.finish();
        assert_eq!(totals.markdown_calls, 0);
        assert_eq!(totals.markdown_time, Duration::ZERO);

        // After finish the collector is gone: tracking is inert again.
        drop(track(Phase::Highlight));
    }

    #[test]
    fn a_finished_scope_does_not_leak_into_the_next() {
        let first = enter();
        {
            let _markdown = track(Phase::Markdown);
            work();
        }
        let totals = first.finish();
        assert_eq!(totals.markdown_calls, 1);

        let second = enter();
        let totals = second.finish();
        assert_eq!(totals.markdown_calls, 0);
        assert_eq!(totals.highlight_calls, 0);
        assert_eq!(totals.markdown_time, Duration::ZERO);
    }
}
