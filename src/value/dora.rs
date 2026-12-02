//! DORA's four keys over the last 7 days (issue #743): each day's figures,
//! for the trend, the week's, and the week's band. The days are the last
//! 24 hours and the six 24-hour spans before them, so they line up with the
//! four-hour windows. The bands are the levels of the approved reference:
//! deployment frequency elite at a release a day and high at one a week;
//! lead time elite under a day, high under a week, medium under 30 days;
//! change failure rate elite to 5%, high to 10%, medium to 15%; time to
//! restore elite under an hour, high under a day, medium under a week.

use serde_json::{Map, Value, json};

use super::windows::{self, DAY_MS, Span};

/// The seven days before `now_ms`, oldest first; the last ends at now.
fn days(now_ms: u64) -> [Span; 7] {
    let [day, _] = windows::days(now_ms);
    std::array::from_fn(|i| {
        let back = 6 - i as u64;
        Span {
            from: day.from.saturating_sub(back * DAY_MS),
            to: if back == 0 {
                now_ms
            } else {
                day.from.saturating_sub((back - 1) * DAY_MS)
            },
        }
    })
}

/// The figures of each of the seven days, with its start, and of the week,
/// with each key's band.
pub(super) fn section(now_ms: u64, mut figures: impl FnMut(Span) -> Value) -> Value {
    let days = days(now_ms);
    let [first, ..] = days;
    let rows: Vec<Value> = days
        .into_iter()
        .map(|day| super::with(json!({"t": windows::minute(day.from)}), figures(day)))
        .collect();
    let week = figures(Span {
        from: first.from,
        to: now_ms,
    });
    json!({"days": rows, "bands": bands(&week), "last_7d": week})
}

/// The band of each key the week's figures hold: `deploys` (releases in
/// the 7 days), `lead_h` (median hours), `cfr` (percent) and `recover_min`
/// (median minutes). A key without a value has no band.
fn bands(week: &Value) -> Value {
    let mut out = Map::new();
    if let Some(d) = week.get("deploys").and_then(Value::as_f64) {
        let band = if d >= 7.0 {
            "Elite"
        } else if d >= 1.0 {
            "High"
        } else {
            "Low"
        };
        out.insert("deploys".into(), band.into());
    }
    for (key, limits, under) in [
        ("lead_h", [24.0, 168.0, 720.0], true),
        ("cfr", [5.0, 10.0, 15.0], false),
        ("recover_min", [60.0, 1440.0, 10_080.0], true),
    ] {
        if let Some(found) = week.get(key) {
            let band = found.as_f64().map(|v| {
                ["Elite", "High", "Medium"]
                    .into_iter()
                    .zip(limits)
                    .find_map(|(name, l)| (if under { v < l } else { v <= l }).then_some(name))
                    .unwrap_or("Low")
            });
            out.insert(key.into(), json!(band));
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-25T20:30Z.
    const NOW: u64 = 1_795_638_600_000;

    #[test]
    fn seven_days_end_at_now_and_line_up_with_the_last_24_hours() {
        let found = days(NOW);
        assert_eq!(found.len(), 7);
        let [day, before] = windows::days(NOW);
        assert_eq!(found[6], day);
        assert_eq!(found[5], before);
        assert!(found.windows(2).all(|p| p[0].to == p[1].from));
        assert_eq!(
            found[0].from,
            windows::first(NOW),
            "the history is read from there"
        );
    }

    #[test]
    fn each_day_and_the_week_have_their_figures_and_bands() {
        let mut asked = Vec::new();
        let out = section(NOW, |span| {
            asked.push(span);
            json!({"deploys": u64::from(span.to - span.from > DAY_MS) * 8})
        });
        assert_eq!(asked.len(), 8, "seven days, then the week");
        assert_eq!(out["days"].as_array().unwrap().len(), 7);
        assert_eq!(out["days"][6]["t"], windows::minute(days(NOW)[6].from));
        assert_eq!(out["last_7d"]["deploys"], 8);
        assert_eq!(out["bands"]["deploys"], "Elite");
    }

    #[test]
    fn bands_follow_the_reference_levels_at_their_edges() {
        let band = |key: &str, value: Value| bands(&json!({ key: value }))[key].clone();
        for (deploys, want) in [(7, "Elite"), (6, "High"), (1, "High"), (0, "Low")] {
            assert_eq!(band("deploys", json!(deploys)), want, "{deploys} releases");
        }
        for (lead, want) in [
            (23.9, "Elite"),
            (24.0, "High"),
            (167.9, "High"),
            (168.0, "Medium"),
            (720.0, "Low"),
        ] {
            assert_eq!(band("lead_h", json!(lead)), want, "{lead} h");
        }
        for (cfr, want) in [
            (5, "Elite"),
            (6, "High"),
            (10, "High"),
            (15, "Medium"),
            (16, "Low"),
        ] {
            assert_eq!(band("cfr", json!(cfr)), want, "{cfr}%");
        }
        for (min, want) in [
            (59, "Elite"),
            (60, "High"),
            (1440, "Medium"),
            (10_080, "Low"),
        ] {
            assert_eq!(band("recover_min", json!(min)), want, "{min} min");
        }
        assert_eq!(band("cfr", Value::Null), Value::Null, "no runs, no band");
        assert_eq!(
            bands(&json!({"merged": 3})),
            json!({}),
            "only the four keys"
        );
    }
}
