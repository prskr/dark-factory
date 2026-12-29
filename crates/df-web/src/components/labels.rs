//! Helpers of the display labels: the `f64` cast of a count lives in one place, so a
//! fourth label cannot forget it and a change of the rounding reaches every label.

/// A count as `f64` for a display label. Above 2^53 the cast loses precision, which no shown
/// size or duration reaches; the cast and its `expect` live here only.
#[expect(clippy::cast_precision_loss, reason = "display only")]
pub(crate) fn display_count(value: impl Into<i128>) -> f64 {
    value.into() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_of_every_integer_type_convert() {
        assert_eq!(display_count(1536_u64), 1536.0);
        assert_eq!(display_count(1250_i64), 1250.0);
        assert_eq!(display_count(0_u32), 0.0);
    }
}
