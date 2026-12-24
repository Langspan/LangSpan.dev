//! The start of the local day: the one place LangSpan turns "today" into a
//! wall-clock instant, by the system's own time-zone rules (honoring `TZ`),
//! which SQLite asks the C library for. No `date` child is started.

/// The start of the local day containing `now_ms` (Unix milliseconds); the
/// start of the UTC day when SQLite cannot answer.
pub(crate) fn midnight_now_ms(now_ms: u64) -> u64 {
    const DAY_MS: u64 = 86_400_000;
    const MIDNIGHT: &str = "SELECT unixepoch(?1, 'unixepoch', 'localtime', 'start of day', 'utc')";
    rusqlite::Connection::open_in_memory()
        .and_then(|sqlite| {
            let now = i64::try_from(now_ms / 1000).unwrap_or(i64::MAX);
            sqlite.query_row(MIDNIGHT, [now], |row| row.get::<_, i64>(0))
        })
        .ok()
        .and_then(|midnight| u64::try_from(midnight).ok())
        .map_or(now_ms - now_ms % DAY_MS, |midnight| midnight * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;
    /// 2026-03-08T00:00:00Z: New York puts its clocks forward at 07:00 UTC.
    const MARCH_8: u64 = 1_772_928_000_000;
    /// 2026-11-01T00:00:00Z: New York puts its clocks back at 06:00 UTC.
    const NOVEMBER_1: u64 = 1_793_491_200_000;

    /// Run by the test below with `TZ` set for its process.
    #[test]
    #[ignore = "a part of the_day_starts_at_local_midnight_when_the_clocks_change"]
    fn new_york_midnights() {
        let midnights = [
            MARCH_8 + 4 * HOUR,
            MARCH_8 + 16 * HOUR,
            NOVEMBER_1 + 4 * HOUR - 1,
            NOVEMBER_1 + 17 * HOUR,
        ]
        .map(midnight_now_ms);
        assert_eq!(
            midnights,
            [
                MARCH_8 - 19 * HOUR,
                MARCH_8 + 5 * HOUR,
                NOVEMBER_1 - 20 * HOUR,
                NOVEMBER_1 + 4 * HOUR,
            ]
        );
    }

    #[test]
    fn the_day_starts_at_local_midnight_when_the_clocks_change() {
        let part = concat!(module_path!(), "::new_york_midnights");
        for zone in ["America/New_York", "EST5EDT,M3.2.0,M11.1.0"] {
            let ran = std::process::Command::new(std::env::current_exe().unwrap())
                .args([part.split_once("::").unwrap().1, "--exact", "--ignored"])
                .env("TZ", zone)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&ran.stdout);
            assert!(said.contains("1 passed"), "{zone}: {said}");
        }
    }
}
