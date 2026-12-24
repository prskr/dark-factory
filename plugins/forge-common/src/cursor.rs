//! The page cursor of `issues.list`.

/// Where a listing resumes: a forge page and the index of the next raw item in it (counted before
/// dropping pull requests), written `page:offset`.
#[derive(Debug, PartialEq, Eq)]
pub struct Position {
    pub page: usize,
    pub offset: usize,
}

impl Position {
    /// The position of `cursor`, the start without one; the error is the `invalid-input` message.
    pub fn parse(cursor: Option<&str>) -> Result<Self, String> {
        let Some(cursor) = cursor else {
            return Ok(Self { page: 1, offset: 0 });
        };
        cursor
            .split_once(':')
            .and_then(|(page, offset)| {
                Some(Self {
                    page: page.parse().ok().filter(|p| *p >= 1)?,
                    offset: offset.parse().ok()?,
                })
            })
            .ok_or_else(|| format!("invalid cursor `{cursor}`"))
    }

    pub fn cursor(&self) -> String {
        format!("{}:{}", self.page, self.offset)
    }

    /// Adds what `wanted` makes of the items of `raw`, the forge page at this position, to `taken`
    /// until it holds `limit`; `None` skips an item. `true` if a further wanted item did not fit;
    /// the position then names it.
    pub fn take<T, U>(
        &mut self,
        raw: Vec<T>,
        limit: usize,
        taken: &mut Vec<U>,
        wanted: impl Fn(T) -> Option<U>,
    ) -> bool {
        for item in raw.into_iter().skip(self.offset) {
            if let Some(item) = wanted(item) {
                if taken.len() == limit {
                    return true;
                }
                taken.push(item);
            }
            self.offset += 1;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_round_trips_and_a_malformed_one_is_refused() {
        let start = Position { page: 1, offset: 0 };
        assert_eq!(Position::parse(None), Ok(start));
        let at = Position { page: 3, offset: 7 };
        assert_eq!(Position::parse(Some(&at.cursor())), Ok(at));
        for bad in ["nonsense", "0:1", "1", "1:-1"] {
            assert_eq!(
                Position::parse(Some(bad)),
                Err(format!("invalid cursor `{bad}`"))
            );
        }
    }

    #[test]
    fn a_full_page_stops_at_the_first_wanted_item_that_does_not_fit() {
        let mut at = Position { page: 1, offset: 1 };
        let mut taken = Vec::new();
        // 9 is before the offset, 3 is not wanted and counts, 6 does not fit.
        let wanted = |n: u8| (n != 3 && n != 5).then_some(n);
        let full = at.take(vec![9, 2, 3, 4, 5, 6], 2, &mut taken, wanted);
        assert!(full);
        assert_eq!(taken, vec![2, 4]);
        assert_eq!(at.offset, 5);
    }

    #[test]
    fn a_page_that_fits_is_consumed_whole() {
        let mut at = Position { page: 1, offset: 0 };
        let mut taken = Vec::new();
        assert!(!at.take(vec![1, 2], 2, &mut taken, Some));
        assert_eq!((taken, at.offset), (vec![1, 2], 2));
    }
}
