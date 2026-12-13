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
use std::ops::{Add, Sub};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Unix-epoch wall time in milliseconds, zero before the epoch.
///
/// ```compile_fail,E0277
/// use langspan::time::clock::{BootMs, UnixMs};
/// let _ = UnixMs::now() - BootMs::now();
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnixMs(u64);

/// Milliseconds since boot, restarting at zero on reboot. Never compare with wall time
/// or another machine's clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BootMs(u64);

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

macro_rules! millisecond_arithmetic {
    ($clock:ty) => {
        impl $clock {
            pub const fn from_millis(ms: u64) -> Self {
                Self(ms)
            }

            pub const fn as_millis(self) -> u64 {
                self.0
            }
        }

        impl Sub for $clock {
            type Output = Duration;

            fn sub(self, earlier: Self) -> Duration {
                Duration::from_millis(self.0.saturating_sub(earlier.0))
            }
        }

        impl Add<Duration> for $clock {
            type Output = Self;

            fn add(self, duration: Duration) -> Self {
                Self(self.0.saturating_add(millis(duration)))
            }
        }

        impl Sub<Duration> for $clock {
            type Output = Self;

            fn sub(self, duration: Duration) -> Self {
                Self(self.0.saturating_sub(millis(duration)))
            }
        }
    };
}

millisecond_arithmetic!(UnixMs);
millisecond_arithmetic!(BootMs);

impl UnixMs {
    pub(crate) fn from_system_time(time: SystemTime) -> Option<Self> {
        time.duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| Self(millis(d)))
    }

    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now()).unwrap_or_default()
    }
}

/// The wall clock in Unix milliseconds; 0 if it reads before the epoch.
pub fn wall_now_ms() -> u64 {
    UnixMs::now().as_millis()
}

/// Returns the anchor's wall time for this boot reading, or the current wall time without an anchor.
pub fn anchored_wall(anchor: Option<ClockAnchor>, boot: BootMs) -> UnixMs {
    anchor.map_or_else(UnixMs::now, |anchor| UnixMs(anchor.wall(boot.as_millis())))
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
    #[cfg(windows)]
    pub fn now() -> Self {
        Self(langspan_windows::interrupt_time_ms())
    }

    #[cfg(unix)]
    pub fn now() -> Self {
        let now = clock_gettime(SOURCE);
        let seconds = u64::try_from(now.tv_sec).unwrap_or(0);
        let millis = u64::try_from(now.tv_nsec).unwrap_or(0) / 1_000_000;
        Self(seconds.saturating_mul(1000).saturating_add(millis))
    }
}

pub(crate) trait Clock {
    fn instant(&self) -> std::time::Instant;
    fn boot(&self) -> BootMs;
}

pub(crate) struct HostClock;

impl Clock for HostClock {
    fn instant(&self) -> std::time::Instant {
        std::time::Instant::now()
    }

    fn boot(&self) -> BootMs {
        BootMs::now()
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
        let before = BootMs::now().as_millis();
        let after = BootMs::now().as_millis();
        assert!(after >= before && before > 0);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let awake = clock_gettime(ClockId::Monotonic);
            let awake_ms = u64::try_from(awake.tv_sec).unwrap() * 1000;
            assert!(BootMs::now().as_millis() + 1 >= awake_ms);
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
