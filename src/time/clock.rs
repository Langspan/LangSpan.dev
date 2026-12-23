//! The daemon's clock: milliseconds on a monotonic clock that keeps counting
//! while the machine sleeps.
//!
//! `std::time::Instant` does not promise that. Its documentation names
//! `clock_gettime` with `CLOCK_MONOTONIC` on Unix and with `CLOCK_UPTIME_RAW`
//! on Darwin, and says "it is also not specified whether system suspends
//! count as elapsed time or not". The clocks themselves are documented:
//!
//! - Linux, clock_gettime(2): `CLOCK_MONOTONIC` (and `CLOCK_MONOTONIC_RAW`)
//!   "does not count time that the system is suspended"; `CLOCK_BOOTTIME` is
//!   identical to `CLOCK_MONOTONIC` "except that it also includes any time
//!   that the system is suspended".
//! - macOS, clock_gettime(3): `CLOCK_UPTIME_RAW` "does not increment while
//!   the system is asleep"; `CLOCK_MONOTONIC` "will continue to increment
//!   while the system is asleep". (`CLOCK_MONOTONIC_RAW` is described only as
//!   "like CLOCK_MONOTONIC" but unadjusted, and rustix does not name it on
//!   Apple targets, so the explicitly documented one is used.)
//! - Windows: `QueryInterruptTime` includes time spent in sleep and
//!   hibernation, and `QueryUnbiasedInterruptTime` leaves it out. It is called
//!   through `langspan-windows`, which keeps this crate free of `unsafe`.
//!
//! So `Instant` stops during a laptop's sleep on Linux and macOS, and this clock does
//! not: ages shown to people, the activity, teammate and briefing horizons,
//! and lease expiry all count a night with the lid closed.

use langspan_core::ClockAnchor;
use std::ops::Sub;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Unix-epoch wall time in milliseconds, zero before the epoch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct UnixMs(u64);

/// Milliseconds since boot, restarting at zero on reboot. Never compare with
/// wall time or another machine's clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct BootMs(u64);

macro_rules! same_clock_only {
    ($clock:ty) => {
        impl $clock {
            pub(crate) const fn as_millis(self) -> u64 {
                self.0
            }
        }

        impl Sub for $clock {
            type Output = Duration;

            fn sub(self, earlier: Self) -> Duration {
                Duration::from_millis(self.0.saturating_sub(earlier.0))
            }
        }
    };
}

same_clock_only!(UnixMs);
same_clock_only!(BootMs);

impl UnixMs {
    pub(crate) fn from_system_time(time: SystemTime) -> Self {
        time.duration_since(UNIX_EPOCH)
            .map(|elapsed| Self(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)))
            .unwrap_or_default()
    }

    pub(crate) fn from_anchor(anchor: ClockAnchor, boot: BootMs) -> Self {
        Self(anchor.wall(boot.0))
    }
}

#[cfg(unix)]
use rustix::time::{ClockId, clock_gettime};

/// The sleep-inclusive monotonic clock this platform documents.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) const SOURCE: ClockId = ClockId::Boottime;
#[cfg(target_vendor = "apple")]
pub(crate) const SOURCE: ClockId = ClockId::Monotonic;
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    windows
)))]
compile_error!("no sleep-inclusive monotonic clock is known for this platform");

impl BootMs {
    /// Milliseconds since boot on the interrupt-time clock, sleep included.
    #[cfg(windows)]
    pub(crate) fn now() -> Self {
        Self(langspan_windows::interrupt_time_ms())
    }

    /// Milliseconds since boot on `SOURCE`, sleep included.
    #[cfg(unix)]
    pub(crate) fn now() -> Self {
        let now = clock_gettime(SOURCE);
        let seconds = u64::try_from(now.tv_sec).unwrap_or(0);
        let millis = u64::try_from(now.tv_nsec).unwrap_or(0) / 1_000_000;
        Self(
            seconds
                .saturating_mul(1000)
                .saturating_add(millis)
                .saturating_add(test_ahead_ms()),
        )
    }
}

#[cfg(all(unix, debug_assertions))]
fn test_ahead_ms() -> u64 {
    std::env::var_os("LANGSPAN_TEST_CLOCK_AHEAD")
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map_or(0, |ms| ms.parse().unwrap_or(0))
}
#[cfg(all(unix, not(debug_assertions)))]
const fn test_ahead_ms() -> u64 {
    0
}

pub(crate) fn now_ms() -> u64 {
    BootMs::now().as_millis()
}

/// Distinguishes this process from every other, for its request IDs.
pub(crate) fn run_nonce() -> String {
    format!("{}-{}", std::process::id(), now_ms())
}

pub(crate) trait Clock {
    fn instant(&self) -> std::time::Instant;
    fn now_ms(&self) -> u64;
}

pub(crate) struct HostClock;

impl Clock for HostClock {
    fn instant(&self) -> std::time::Instant {
        std::time::Instant::now()
    }

    fn now_ms(&self) -> u64 {
        now_ms()
    }
}

/// `+HHMM` or `-HHMM` as minutes east of UTC.
pub(crate) fn parse_offset(text: &str) -> Option<i32> {
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    if digits.len() != 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..].parse().ok()?;
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 60 + minutes))
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The civil date of days since 1970-01-01, the inverse of
/// `days_from_civil`.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// Unix milliseconds as an ISO 8601 UTC time, for people.
pub fn utc(ms: u64) -> String {
    let seconds = ms / 1000;
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil_from_days(i64::try_from(days).unwrap_or(i64::MAX));
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daemon_clock_is_the_documented_sleep_inclusive_one() {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        assert_eq!(
            SOURCE,
            ClockId::Boottime,
            "CLOCK_MONOTONIC stops in suspend"
        );
        #[cfg(target_vendor = "apple")]
        assert_eq!(
            SOURCE,
            ClockId::Monotonic,
            "CLOCK_UPTIME_RAW stops in sleep"
        );
    }

    #[test]
    fn the_daemon_clock_never_goes_back() {
        let before = now_ms();
        let after = now_ms();
        assert!(after >= before && before > 0);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let awake = clock_gettime(ClockId::Monotonic);
            let awake_ms = u64::try_from(awake.tv_sec).unwrap() * 1000;
            assert!(now_ms() + 1 >= awake_ms);
        }
    }

    macro_rules! assert_no_mixing {
        ($left:ty, $right:ty) => {
            const _: fn() = || {
                trait AmbiguousIfMixes<Marker> {
                    fn check() {}
                }
                impl<T: ?Sized> AmbiguousIfMixes<()> for T {}
                struct Subtracts;
                impl<T: ?Sized + std::ops::Sub<$right>> AmbiguousIfMixes<Subtracts> for T {}
                struct Compares;
                impl<T: ?Sized + PartialOrd<$right>> AmbiguousIfMixes<Compares> for T {}
                let _ = <$left as AmbiguousIfMixes<_>>::check;
            };
        };
    }

    assert_no_mixing!(UnixMs, BootMs);
    assert_no_mixing!(BootMs, UnixMs);
    assert_no_mixing!(UnixMs, u64);
    assert_no_mixing!(BootMs, u64);

    #[test]
    fn readings_subtract_only_within_one_clock() {
        let later = BootMs(5_000);
        assert_eq!(later - BootMs(2_000), Duration::from_secs(3));
        assert_eq!(BootMs(2_000) - later, Duration::ZERO);
        assert_eq!(UnixMs(9) - UnixMs(4), Duration::from_millis(5));
        assert_eq!(BootMs::now().as_millis().min(1), 1);
    }

    #[test]
    fn wall_readings_keep_the_old_millisecond_values() {
        let before_epoch = UNIX_EPOCH - Duration::from_secs(1);
        assert_eq!(UnixMs::from_system_time(before_epoch).as_millis(), 0);
        let later = UNIX_EPOCH + Duration::from_millis(1_234_567);
        assert_eq!(UnixMs::from_system_time(later).as_millis(), 1_234_567);
        let anchor = ClockAnchor {
            generation: 1,
            clock_ms: 10_000,
            wall_ms: 50_000,
        };
        for boot in [0, 9_000, 10_000, 12_345] {
            assert_eq!(
                UnixMs::from_anchor(anchor, BootMs(boot)).as_millis(),
                anchor.wall(boot)
            );
        }
    }

    #[test]
    fn offsets_parse() {
        assert_eq!(parse_offset("+0100"), Some(60));
        assert_eq!(parse_offset("-0530"), Some(-330));
        assert_eq!(parse_offset("+0000"), Some(0));
        for bad in ["", "0100", "+01", "+01000", "+2460", "+0160", "+01a0"] {
            assert_eq!(parse_offset(bad), None, "{bad:?}");
        }
    }
}
