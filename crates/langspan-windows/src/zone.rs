//! The system's time zone as a POSIX `TZ` rule, the counterpart of
//! `/etc/localtime`. Windows keeps no zone files: its settings give the
//! standard and daylight offsets and the day each starts, which is what a
//! POSIX rule says, so `langspan` reads both with one parser. The rules are
//! this year's; earlier years' changes are not kept.

/// When one offset starts, as Windows gives it in a `SYSTEMTIME`: with year
/// 0, weekday `weekday` (0 is Sunday) of week `week` (5 is the last) of
/// `month`, at a local time. A nonzero year is a fixed date in that year.
#[derive(Clone, Copy)]
struct Change {
    year: u16,
    month: u16,
    week: u16,
    weekday: u16,
    hour: u16,
    minute: u16,
    second: u16,
}

/// The rule for minutes `bias` west of UTC, plus `standard_bias` from
/// `standard` and `daylight_bias` from `daylight`. No daylight month means
/// no daylight saving. `None` for a fixed-date change, which a POSIX rule
/// cannot say for every year.
fn posix(bias: i32, standard: (i32, Change), daylight: (i32, Change)) -> Option<String> {
    let offset = |minutes: i32| {
        let sign = if minutes < 0 { "-" } else { "" };
        let minutes = minutes.unsigned_abs();
        format!("{sign}{}:{:02}", minutes / 60, minutes % 60)
    };
    let at = |c: Change| {
        (c.year == 0).then(|| {
            format!(
                "M{}.{}.{}/{}:{:02}:{:02}",
                c.month, c.week, c.weekday, c.hour, c.minute, c.second
            )
        })
    };
    let std = offset(bias + standard.0);
    if daylight.1.month == 0 {
        return Some(format!("<STD>{std}"));
    }
    let dst = offset(bias + daylight.0);
    Some(format!(
        "<STD>{std}<DST>{dst},{},{}",
        at(daylight.1)?,
        at(standard.1)?
    ))
}

/// The system's time zone as a POSIX `TZ` rule, such as
/// `<STD>5:00<DST>4:00,M3.2.0/2:00:00,M11.1.0/2:00:00` for New York.
/// `None` when Windows can't say, or gives a change on a fixed date.
#[cfg(windows)]
pub fn local_zone() -> Option<String> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::{
        GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION,
    };
    // SAFETY: TIME_ZONE_INFORMATION is plain integers and UTF-16 arrays,
    // for which all zero bytes are a valid value.
    let mut info: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid, writable TIME_ZONE_INFORMATION.
    if unsafe { GetTimeZoneInformation(&mut info) } == TIME_ZONE_ID_INVALID {
        return None;
    }
    let change = |t: SYSTEMTIME| Change {
        year: t.wYear,
        month: t.wMonth,
        week: t.wDay,
        weekday: t.wDayOfWeek,
        hour: t.wHour,
        minute: t.wMinute,
        second: t.wSecond,
    };
    posix(
        info.Bias,
        (info.StandardBias, change(info.StandardDate)),
        (info.DaylightBias, change(info.DaylightDate)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(month: u16, week: u16, hour: u16) -> Change {
        Change {
            year: 0,
            month,
            week,
            weekday: 0,
            hour,
            minute: 0,
            second: 0,
        }
    }

    /// Windows' own fields for three zones, and a fixed-date change.
    #[test]
    fn windows_zone_settings_become_posix_rules() {
        let none = change(0, 0, 0);
        // Eastern Standard Time: UTC-5, daylight UTC-4 from the second
        // Sunday of March to the first Sunday of November, at 02:00.
        assert_eq!(
            posix(300, (0, change(11, 1, 2)), (-60, change(3, 2, 2))).as_deref(),
            Some("<STD>5:00<DST>4:00,M3.2.0/2:00:00,M11.1.0/2:00:00")
        );
        // India Standard Time: UTC+5:30, no daylight saving.
        assert_eq!(
            posix(-330, (0, none), (-60, none)).as_deref(),
            Some("<STD>-5:30")
        );
        // AUS Eastern Standard Time: daylight from October to April.
        assert_eq!(
            posix(-600, (0, change(4, 1, 3)), (-60, change(10, 1, 2))).as_deref(),
            Some("<STD>-10:00<DST>-11:00,M10.1.0/2:00:00,M4.1.0/3:00:00")
        );
        let fixed = Change {
            year: 2026,
            ..change(3, 8, 2)
        };
        assert_eq!(posix(300, (0, change(11, 1, 2)), (-60, fixed)), None);
    }
}
