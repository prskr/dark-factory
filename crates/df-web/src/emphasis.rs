//! Words of a text that a rendering wraps in a span of their own (changed words of a diff line).

use std::ops::Range;

/// Byte ranges within one line: sorted, not overlapping, without the line end.
pub(crate) type ByteRanges = Vec<Range<usize>>;

/// The class of the emphasis span and, per line of a text, the byte ranges it wraps.
pub(crate) struct Emphasis {
    pub(crate) class: &'static str,
    pub(crate) lines: Vec<ByteRanges>,
}

impl Emphasis {
    /// The line `0..len` cut at the boundaries of its ranges; the flag marks the parts that lie
    /// in a range. The parts are not checked against the text: slice with `str::get`.
    pub(crate) fn segments(&self, line: usize, len: usize) -> Vec<(Range<usize>, bool)> {
        let mut parts = Vec::new();
        let mut at = 0;
        for range in self.lines.get(line).into_iter().flatten() {
            if range.start > at {
                parts.push((at..range.start, false));
            }
            parts.push((range.clone(), true));
            at = range.end;
        }
        if at < len || parts.is_empty() {
            parts.push((at..len, false));
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::Emphasis;

    #[test]
    fn a_line_is_cut_at_the_boundaries_of_its_ranges() {
        let emphasis = Emphasis {
            class: "w",
            lines: vec![Vec::new(), std::iter::once(2..4).collect()],
        };

        assert_eq!(emphasis.segments(0, 6), [(0..6, false)]);
        assert_eq!(
            emphasis.segments(1, 6),
            [(0..2, false), (2..4, true), (4..6, false)]
        );
        assert_eq!(emphasis.segments(7, 3), [(0..3, false)]);
    }
}
