//! The spans every figure is counted over: four-hour windows, aligned to UTC,
//! ending with the one that holds now, and the last and previous 24 hours.

use crate::time::clock;

pub(super) const HOUR_MS: u64 = 3_600_000;
pub(super) const WINDOW_MS: u64 = 4 * HOUR_MS;
pub(super) const DAY_MS: u64 = 24 * HOUR_MS;
/// Seven days of windows.
const WINDOWS: u64 = 42;

/// `[from, to)`, with `to` never after now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) from: u64,
    pub(super) to: u64,
}

impl Span {
    pub(super) fn holds(&self, at: u64) -> bool {
        self.from <= at && at < self.to
    }
}

/// The windows' starts and spans, oldest first; the last is partial.
pub(super) fn windows(now_ms: u64) -> Vec<(u64, Span)> {
    let last = now_ms - now_ms % WINDOW_MS;
    (0..WINDOWS)
        .rev()
        .filter_map(|back| last.checked_sub(back * WINDOW_MS))
        .map(|from| {
            (
                from,
                Span {
                    from,
                    to: (from + WINDOW_MS).min(now_ms),
                },
            )
        })
        .collect()
}

/// The last 24 hours, which are the newest six windows with the partial
/// one, and the six windows before them.
pub(super) fn days(now_ms: u64) -> [Span; 2] {
    let day = (now_ms - now_ms % WINDOW_MS).saturating_sub(DAY_MS - WINDOW_MS);
    [
        Span {
            from: day,
            to: now_ms,
        },
        Span {
            from: day.saturating_sub(DAY_MS),
            to: day,
        },
    ]
}

/// The earliest time any span starts.
pub(super) fn first(now_ms: u64) -> u64 {
    (now_ms - now_ms % WINDOW_MS).saturating_sub((WINDOWS - 1) * WINDOW_MS)
}

/// The lower median, as the prototype's scorecard takes it.
pub(super) fn median(mut values: Vec<u64>) -> Option<u64> {
    values.sort_unstable();
    values.get(values.len().checked_sub(1)? / 2).copied()
}

/// `part` over `total` in rounded percent, or `None` when `total` is zero.
pub(super) fn percent(part: u64, total: u64) -> Option<u64> {
    (total > 0).then(|| (part * 200 + total) / (2 * total))
}

/// Milliseconds rounded to the nearest minute.
pub(super) fn minutes(ms: u64) -> u64 {
    (ms + 30_000) / 60_000
}

/// The earlier of two optional timestamps.
pub(super) fn min_opt(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a.into_iter().chain(b).min()
}

/// Milliseconds as hours to one decimal place.
pub(super) fn hours(ms: u64) -> f64 {
    ((ms + HOUR_MS / 20) / (HOUR_MS / 10)) as f64 / 10.0
}

/// `2026-11-28T12:00Z`.
pub(super) fn minute(ms: u64) -> String {
    let (date, of_day) = (ms / DAY_MS, ms % DAY_MS);
    let (year, month, day) = clock::civil_from_days(date as i64);
    let (hour, min) = (of_day / HOUR_MS, of_day % HOUR_MS / 60_000);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_aligned_four_hour_spans_ending_at_now() {
        let now = 1_795_000_000_000 + 5 * 60_000;
        let all = windows(now);
        assert_eq!(all.len(), WINDOWS as usize);
        let (from, last) = all[all.len() - 1];
        assert_eq!(from % WINDOW_MS, 0);
        assert_eq!(last, Span { from, to: now }, "the last one is cut at now");
        assert_eq!(all[0].1.to - all[0].1.from, WINDOW_MS);
        assert!(all.windows(2).all(|pair| pair[0].1.to == pair[1].1.from));
        let [day, before] = days(now);
        assert_eq!((day.from, day.to), (all[all.len() - 6].0, now));
        assert_eq!((before.from, before.to), (all[all.len() - 12].0, day.from));
        assert_eq!(first(now), all[0].0.min(before.from));
        assert!(day.holds(day.from) && !day.holds(now));
    }

    #[test]
    fn medians_hours_and_minutes_are_exact() {
        assert_eq!(median(vec![]), None);
        assert_eq!(median(vec![9, 1, 5, 7]), Some(5));
        assert_eq!(hours(HOUR_MS * 3 + HOUR_MS / 4), 3.3);
        assert_eq!(hours(0), 0.0);
        // 1_795_000_000 s is 20_775 days and 40_000 s: 11:06:40.
        assert_eq!(minute(1_795_000_000_000), "2026-11-18T11:06Z");
    }
}
