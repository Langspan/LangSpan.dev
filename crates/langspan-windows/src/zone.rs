//! The system's time zone as a POSIX `TZ` rule, the counterpart of
//! `/etc/localtime`.

/// `[year, month, week, weekday, hour, minute, second]` from a Win32 `SYSTEMTIME`.
type Change = [u16; 7];

/// Builds a POSIX `TZ` rule from minutes west of UTC and standard/daylight
/// transitions. Returns `None` for fixed-date transitions (`year != 0`).
fn posix(bias: i32, standard: (i32, Change), daylight: (i32, Change)) -> Option<String> {
    let offset = |minutes: i32| {
        let sign = if minutes < 0 { "-" } else { "" };
        let m = minutes.unsigned_abs();
        format!("{sign}{}:{:02}", m / 60, m % 60)
    };
    let at = |[year, month, week, weekday, hour, minute, second]: Change| {
        (year == 0).then(|| format!("M{month}.{week}.{weekday}/{hour}:{minute:02}:{second:02}"))
    };
    let std = offset(bias + standard.0);
    if let [_, 0, ..] = daylight.1 {
        return Some(format!("<STD>{std}"));
    }
    let dst = offset(bias + daylight.0);
    Some(format!(
        "<STD>{std}<DST>{dst},{},{}",
        at(daylight.1)?,
        at(standard.1)?
    ))
}

/// Returns the system's time zone as a POSIX `TZ` rule (such as
/// `<STD>5:00<DST>4:00,M3.2.0/2:00:00,M11.1.0/2:00:00`), or `None` when
/// Windows cannot report it or gives a fixed-date transition.
#[cfg(windows)]
pub fn local_zone() -> Option<String> {
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME,
        System::Time::{GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION},
    };
    let mut info = TIME_ZONE_INFORMATION::default();
    // SAFETY: `info` is a valid, writable TIME_ZONE_INFORMATION.
    if unsafe { GetTimeZoneInformation(&mut info) } == TIME_ZONE_ID_INVALID {
        return None;
    }
    let change = |t: SYSTEMTIME| {
        [
            t.wYear,
            t.wMonth,
            t.wDay,
            t.wDayOfWeek,
            t.wHour,
            t.wMinute,
            t.wSecond,
        ]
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

    #[test]
    fn windows_zone_settings_become_posix_rules() {
        let c = |month, week, hour| [0, month, week, 0, hour, 0, 0];
        let none = c(0, 0, 0);
        assert_eq!(
            posix(300, (0, c(11, 1, 2)), (-60, c(3, 2, 2))).as_deref(),
            Some("<STD>5:00<DST>4:00,M3.2.0/2:00:00,M11.1.0/2:00:00")
        );
        assert_eq!(
            posix(-330, (0, none), (-60, none)).as_deref(),
            Some("<STD>-5:30")
        );
        assert_eq!(
            posix(-600, (0, c(4, 1, 3)), (-60, c(10, 1, 2))).as_deref(),
            Some("<STD>-10:00<DST>-11:00,M10.1.0/2:00:00,M4.1.0/3:00:00")
        );
        assert_eq!(
            posix(300, (0, c(11, 1, 2)), (-60, [2026, 3, 8, 0, 2, 0, 0])),
            None
        );
    }
}
