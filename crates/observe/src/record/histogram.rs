//! How durations are spread: forty fixed ranges, so that counts from different processes,
//! minutes and operations can simply be added together.

/// The number of ranges.
pub(crate) const RANGES: usize = 40;

/// The upper bound of each range, in microseconds. The last range is open-ended.
pub(crate) const BOUNDS: [u64; RANGES] = [
    200,
    300,
    500,
    700,
    1_000,
    1_500,
    2_000,
    3_000,
    5_000,
    7_000,
    10_000,
    15_000,
    20_000,
    30_000,
    50_000,
    70_000,
    100_000,
    150_000,
    200_000,
    300_000,
    500_000,
    700_000,
    1_000_000,
    1_500_000,
    2_000_000,
    3_000_000,
    5_000_000,
    7_000_000,
    10_000_000,
    15_000_000,
    20_000_000,
    30_000_000,
    60_000_000,
    120_000_000,
    300_000_000,
    600_000_000,
    1_800_000_000,
    3_600_000_000,
    7_200_000_000,
    u64::MAX,
];

/// The range a duration falls in.
pub(crate) fn range_of(micros: u64) -> usize {
    BOUNDS
        .partition_point(|bound| *bound < micros)
        .min(RANGES - 1)
}

/// The name of a range's column in the rollup table.
pub(crate) fn column(range: usize) -> String {
    format!("b{range:02}")
}

/// The duration below which the given share of executions finished, read from the counts
/// per range. Inside a range the value is placed in proportion, which is as exact as the
/// counts allow: within half a range's width of the truth.
pub(crate) fn percentile(counts: &[u64; RANGES], share: f64) -> Option<u64> {
    let total: u64 = counts.iter().sum();

    if total == 0 {
        return None;
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let wanted = ((total as f64 * share).ceil() as u64).clamp(1, total);
    let mut seen = 0;

    for (range, count) in counts.iter().enumerate() {
        if *count == 0 {
            continue;
        }

        if seen + count >= wanted {
            let lower = if range == 0 { 0 } else { BOUNDS[range - 1] };

            // The open-ended range has no upper bound to interpolate towards.
            if range == RANGES - 1 {
                return Some(lower);
            }

            // The executions of a range are taken to be spread evenly over it, each in the
            // middle of its own share. One execution alone sits in the middle of the range.
            let upper = BOUNDS[range];
            #[expect(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss
            )]
            let inside =
                (((wanted - seen) as f64 - 0.5) / *count as f64 * (upper - lower) as f64) as u64;

            return Some(lower + inside);
        }

        seen += count;
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_lands_in_the_first_range_that_holds_it() {
        assert_eq!(range_of(0), 0);
        assert_eq!(range_of(200), 0);
        assert_eq!(range_of(201), 1);
        assert_eq!(range_of(1_000), 4);
        assert_eq!(range_of(1_001), 5);
        assert_eq!(range_of(7_200_000_000), 38);
        assert_eq!(range_of(7_200_000_001), 39);
        assert_eq!(range_of(u64::MAX), 39);
    }

    #[test]
    fn the_bounds_only_grow() {
        assert!(BOUNDS.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_percentile_is_read_from_the_counts() {
        let mut counts = [0; RANGES];

        assert_eq!(percentile(&counts, 0.5), None);

        // A hundred executions between 1 ms and 1.5 ms.
        counts[5] = 100;
        assert_eq!(percentile(&counts, 0.5), Some(1_247));
        assert_eq!(percentile(&counts, 0.95), Some(1_472));
        assert_eq!(percentile(&counts, 1.0), Some(1_497));

        // Ten slow ones move the tail, not the middle.
        counts[22] = 10;
        assert_eq!(percentile(&counts, 0.5), Some(1_272));
        assert!(percentile(&counts, 0.95).is_some_and(|value| value > 700_000));

        // One execution alone is placed in the middle of its range.
        let mut one = [0; RANGES];
        one[17] = 1;
        assert_eq!(percentile(&one, 0.5), Some(125_000));
        assert_eq!(percentile(&one, 0.95), Some(125_000));
    }

    #[test]
    fn the_open_range_answers_with_its_lower_bound() {
        let mut counts = [0; RANGES];
        counts[RANGES - 1] = 3;

        assert_eq!(percentile(&counts, 0.95), Some(7_200_000_000));
    }
}
