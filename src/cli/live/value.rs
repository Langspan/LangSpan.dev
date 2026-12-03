//! Live's Value section: the figures of the dashboard's Value view
//! (ADR 0045), from the same answer as `/api/value`, drawn as text. The
//! order is the view's: value delivered, delivery performance, work mix,
//! backlog, what LangSpan did between agents and how it is measured, each
//! with its charts and tables (`detail`). Each section that could not be
//! read says why, and the others still show. Arrows compare with the 24
//! hours before by the view's fixed rule; nothing here judges a figure.

use super::Tones;
use super::value_detail as detail;
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use serde_json::Value;

/// The width of a figure's label, so the numbers line up in a column.
const LABEL: usize = 28;
/// The widest bar, in cells.
const BAR: usize = 24;
/// Releases listed before the rest are counted in one line.
const RELEASES: usize = 6;
const DAY_MIN: i64 = 24 * 60;

static NULL: Value = Value::Null;

/// The value at `keys` under `v`, or null when any is missing.
pub(super) fn at<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter()
        .try_fold(v, |v, key| v.get(*key))
        .unwrap_or(&NULL)
}

/// Every line of the Value section for `answer`, with prose wrapped by word
/// to `width` and the tables shown when `open`, and the line each section's
/// heading is on.
pub(super) fn lines(
    answer: &Value,
    t: &Tones,
    width: u16,
    open: bool,
) -> (Vec<Line<'static>>, Vec<usize>) {
    let width = usize::from(width).max(20);
    let mut doc = detail::Doc {
        out: Vec::new(),
        t,
        width,
        open,
    };
    let mut marks = Vec::new();
    let mut section = |doc: &mut detail::Doc<'_>, draw: &dyn Fn(&mut detail::Doc<'_>)| {
        let before = doc.out.len();
        draw(doc);
        if doc.out.len() > before {
            marks.push(before + usize::from(before > 0));
        }
    };
    let asof = text(at(answer, &["asof"]));
    let now = minutes(&asof);
    let delivery = at(answer, &["delivery"]);
    let delivery_ok = text(at(delivery, &["state"])) == "ok";
    section(&mut doc, &|doc| {
        delivered(&mut doc.out, delivery, now, t);
        if delivery_ok {
            detail::releases(doc, delivery);
        }
    });
    section(&mut doc, &|doc| {
        performance(&mut doc.out, answer, t);
        detail::performance(doc, answer);
    });
    section(&mut doc, &|doc| {
        mix(&mut doc.out, delivery, t);
        if delivery_ok {
            detail::mix(doc, answer);
        }
    });
    section(&mut doc, &|doc| {
        detail::backlog(doc, at(answer, &["github"]))
    });
    section(&mut doc, &|doc| {
        coordination(&mut doc.out, answer, t, width);
        detail::coordination(doc, answer);
    });
    section(&mut doc, &|doc| {
        github(&mut doc.out, at(answer, &["github"]), t, width)
    });
    section(&mut doc, &|doc| detail::method(doc, answer));
    let mut out = doc.out;
    out.push(Line::raw(""));
    let asof = asof.replace('T', " ");
    let note = format!(
        "As of {} UTC. Arrows compare with the 24 hours before.",
        asof.trim_end_matches('Z')
    );
    prose(&mut out, &note, t.muted, 0, width);
    (out, marks)
}

/// The array at `v`, or none.
pub(super) fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// `text` wrapped by word to `width`, every line indented by `indent`.
pub(super) fn prose(
    out: &mut Vec<Line<'static>>,
    text: &str,
    style: Style,
    indent: usize,
    width: usize,
) {
    let room = width.saturating_sub(indent).max(10);
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > room {
            out.push(Line::styled(format!("{:indent$}{line}", ""), style));
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push(Line::styled(format!("{:indent$}{line}", ""), style));
    }
}

pub(super) fn heading(out: &mut Vec<Line<'static>>, title: &str, sub: &str, t: &Tones) {
    if !out.is_empty() {
        out.push(Line::raw(""));
    }
    out.push(Line::from(vec![
        Span::styled(title.to_owned(), t.accent.bold()),
        Span::styled(format!("  {sub}"), t.muted),
    ]));
}

/// A section's figures, or the line that says why it has none.
fn readable<'a>(section: &'a Value, out: &mut Vec<Line<'static>>, t: &Tones) -> Option<&'a Value> {
    if text(at(section, &["state"])) == "ok" {
        return Some(section);
    }
    let why = match text(at(section, &["error"])) {
        why if why.is_empty() => "it gave no answer".to_owned(),
        why => why,
    };
    out.push(Line::styled(format!("  ✗ Not read: {why}"), t.bad));
    None
}

fn figure(label: &str, value: String, rest: Vec<Span<'static>>) -> Line<'static> {
    let mut spans = vec![
        Span::raw(format!("  {label:<LABEL$}")),
        Span::styled(format!("{value:<10}"), Style::new().bold()),
    ];
    spans.extend(rest);
    Line::from(spans)
}

/// Section 1: The features and fixes the last 24 hours' releases were the first to
/// contain, the work no release holds yet, and each release since.
fn delivered(out: &mut Vec<Line<'static>>, d: &Value, now: Option<i64>, t: &Tones) {
    heading(out, "Value delivered", "what releases gave customers", t);
    let Some(d) = readable(d, out, t) else {
        return;
    };
    let releases = at(d, &["releases"])
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let waiting = at(d, &["waiting"]);
    if releases.is_empty() && whole(at(waiting, &["total"])) == 0 {
        out.push(Line::styled(
            "  No value yet: no release and no landed change in the last 7 days.",
            t.muted,
        ));
        return;
    }
    // The releases whose time falls in the 24 hours ending `end`.
    let released = |end: Option<i64>, key: &str| -> f64 {
        releases
            .iter()
            .filter(|r| {
                let at = minutes(&text(at(r, &["t"])));
                matches!((at, end), (Some(at), Some(end)) if at > end - DAY_MIN && at <= end)
            })
            .map(|r| number(at(r, &[key])).unwrap_or(0.0))
            .sum()
    };
    let before = now.map(|n| n - DAY_MIN);
    for (label, key, better) in [
        ("Features released, 24 h", "feature", Some(true)),
        ("Fixes released, 24 h", "bug", None),
    ] {
        let (day, earlier) = (released(now, key), released(before, key));
        out.push(figure(
            label,
            format!("{day}"),
            vec![arrow(Some(day), Some(earlier), better, t)],
        ));
    }
    let (feature, bug) = (
        whole(at(waiting, &["feature"])),
        whole(at(waiting, &["bug"])),
    );
    let oldest = match (at(waiting, &["oldest"]).as_str().and_then(minutes), now) {
        (Some(at), Some(now)) => format!("oldest landed {} ago", age(now - at)),
        _ => "nothing waits".to_owned(),
    };
    out.push(figure(
        "Waiting for a release",
        format!("{}", feature + bug),
        vec![Span::styled(
            format!("{feature} features, {bug} fixes · {oldest}"),
            t.muted,
        )],
    ));
    out.push(Line::raw(""));
    out.push(Line::from(vec![
        Span::raw("  Per release, last 7 days   "),
        Span::styled("█", t.accent),
        Span::styled(" features  ", t.muted),
        Span::styled("▓", t.warn),
        Span::styled(" fixes", t.muted),
    ]));
    let most = releases
        .iter()
        .chain([waiting])
        .map(|r| whole(at(r, &["feature"])) + whole(at(r, &["bug"])))
        .max()
        .unwrap_or(0)
        .max(1);
    let row = |name: String, when: String, r: &Value| {
        let (f, b) = (whole(at(r, &["feature"])), whole(at(r, &["bug"])));
        let cells = |n: u64| ((n as usize * BAR).div_ceil(most as usize)).min(BAR);
        let (fw, bw) = (cells(f), cells(b));
        Line::from(vec![
            Span::raw(format!("  {name:<10}")),
            Span::styled(format!("{when:<14}"), t.muted),
            Span::styled("█".repeat(fw), t.accent),
            Span::styled("▓".repeat(bw), t.warn),
            Span::raw(" ".repeat(BAR + 2 - (fw + bw).min(BAR))),
            Span::raw(format!("{f} · {b}")),
            Span::styled(
                format!(" · {} enablers", whole(at(r, &["enabler"]))),
                t.muted,
            ),
        ])
    };
    out.push(row("Waiting".into(), "not released".into(), waiting));
    for r in releases.iter().take(RELEASES) {
        out.push(row(
            text(at(r, &["tag"])).to_owned(),
            day_time(&text(at(r, &["t"]))),
            r,
        ));
    }
    if releases.len() > RELEASES {
        out.push(Line::styled(
            format!("  and {} more releases", releases.len() - RELEASES),
            t.muted,
        ));
    }
}

/// Section 2: DORA's four keys over the last 7 days, each with its band and its
/// days as a sparkline. The two GitHub keys say how to turn GitHub on.
fn performance(out: &mut Vec<Line<'static>>, answer: &Value, t: &Tones) {
    heading(
        out,
        "Delivery performance",
        "DORA's four keys, last 7 days",
        t,
    );
    let git = at(answer, &["delivery"]);
    let gh = at(answer, &["github"]);
    let github_on = text(at(gh, &["state"])) == "on";
    for (key, label, from, target) in [
        ("deploys", "Deployment frequency", git, ""),
        ("lead_h", "Lead time for changes", git, "target 24 h"),
        ("cfr", "Change failure rate", gh, "target 5%"),
        ("recover_min", "Time to restore", gh, "target 60 min"),
    ] {
        let from_github = key == "cfr" || key == "recover_min";
        if from_github && !github_on {
            let why = if text(at(gh, &["state"])) == "error" {
                format!("Not read: {}", text(at(gh, &["error"])))
            } else {
                "Needs GitHub data (below)".to_owned()
            };
            out.push(figure(label, "–".into(), vec![Span::styled(why, t.muted)]));
            continue;
        }
        if text(at(from, &["state"])) != "ok" && !from_github {
            let why = text(at(from, &["error"])).to_owned();
            out.push(figure(
                label,
                "–".into(),
                vec![Span::styled(format!("Not read: {why}"), t.bad)],
            ));
            continue;
        }
        let dora = at(from, &["dora"]);
        let Some(week) = number(at(dora, &["last_7d", key])) else {
            out.push(figure(
                label,
                "–".into(),
                vec![Span::styled("No value in the last 7 days", t.muted)],
            ));
            continue;
        };
        let value = match key {
            "deploys" => format!("{:.1}/day", week / 7.0),
            "lead_h" => hours(week),
            "cfr" => format!("{week:.0}%"),
            _ => hours(week / 60.0),
        };
        let band = text(at(dora, &["bands", key]));
        let (mark, tone) = match band.as_str() {
            "Elite" | "High" => ("✓", t.good),
            "Medium" => ("!", t.warn),
            "Low" => ("✗", t.bad),
            _ => (" ", t.muted),
        };
        let days: Vec<Option<f64>> = (at(dora, &["days"])
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]))
        .iter()
        .map(|day| number(at(day, &[key])))
        .collect();
        out.push(figure(
            label,
            value,
            vec![
                Span::styled(format!("{mark} {band:<8}"), tone),
                Span::styled(spark(&days), t.accent),
                Span::styled(format!("  {target}"), t.muted),
            ],
        ));
    }
}

/// Section 3: Landed changes by class against the repository's target.
fn mix(out: &mut Vec<Line<'static>>, d: &Value, t: &Tones) {
    let target = at(d, &["policy", "mix"]);
    let sub = match [
        at(target, &["feature"]),
        at(target, &["bug"]),
        at(target, &["enabler"]),
    ]
    .map(number)
    {
        [Some(f), Some(b), Some(e)] => {
            let named = if text(at(d, &["policy", "state"])) == "ok" {
                "target"
            } else {
                "default target"
            };
            format!("landed changes against the {f} / {b} / {e} {named}")
        }
        _ => "landed changes by kind".to_owned(),
    };
    heading(out, "Work mix", &sub, t);
    let Some(d) = readable(d, out, t) else {
        return;
    };
    const KINDS: [(&str, &str, &str); 4] = [
        ("feature", "Features", "█"),
        ("bug", "Bugs", "▓"),
        ("enabler", "Enablers", "▒"),
        ("unclassified", "No type", "░"),
    ];
    let tone = |key: &str| match key {
        "feature" => t.accent,
        "bug" => t.warn,
        "enabler" => Style::new(),
        _ => t.muted,
    };
    if whole(at(d, &["mix", "last_7d", "total"])) == 0 {
        out.push(Line::styled(
            "  No value yet: no change landed in the last 7 days.",
            t.muted,
        ));
        return;
    }
    for (label, window) in [("Last 24 hours", "last_24h"), ("Last 7 days", "last_7d")] {
        let w = at(d, &["mix", window]);
        let total = whole(at(w, &["total"]));
        let mut spans = vec![Span::raw(format!("  {label:<16}"))];
        let mut drawn = 0;
        for (key, _, glyph) in KINDS {
            let count = whole(at(w, &["classes", key, "count"]));
            let cells = if total == 0 {
                0
            } else {
                ((count as usize * BAR) + total as usize / 2) / total as usize
            };
            let cells = cells.min(BAR - drawn);
            drawn += cells;
            spans.push(Span::styled(glyph.repeat(cells), tone(key)));
        }
        spans.push(Span::raw(" ".repeat(BAR + 2 - drawn)));
        spans.push(Span::styled(format!("{total} changes"), t.muted));
        out.push(Line::from(spans));
    }
    let week = at(d, &["mix", "last_7d", "classes"]);
    let mut key = vec![Span::raw("  ")];
    for (k, name, glyph) in KINDS {
        let share = number(at(week, &[k, "share"])).unwrap_or(0.0);
        key.push(Span::styled(glyph, tone(k)));
        key.push(Span::raw(format!(" {name} {share}%   ")));
    }
    key.push(Span::styled("7-day shares", t.muted));
    out.push(Line::from(key));
}

/// Section 5: What LangSpan did between agents, in the last 24 hours against the
/// 24 before.
fn coordination(out: &mut Vec<Line<'static>>, answer: &Value, t: &Tones, width: usize) {
    heading(
        out,
        "Coordination",
        "what LangSpan did between agents, last 24 h",
        t,
    );
    let Some(c) = readable(at(answer, &["coordination"]), out, t) else {
        return;
    };
    if whole(at(c, &["events"])) == 0 {
        out.push(Line::styled(
            "  No value yet: the coordinator has recorded no events.",
            t.muted,
        ));
        return;
    }
    let merged = |window: &str| number(at(answer, &["delivery", window, "merged"]));
    let derived = |window: &str| {
        let f = at(c, &[window]);
        let refused = number(at(f, &["refused"])).filter(|n| *n > 0.0);
        let settled_pct =
            refused.map(|r| (100.0 * number(at(f, &["settled"])).unwrap_or(0.0) / r).round());
        let conc = number(at(f, &["conc"])).filter(|n| *n > 0.0);
        let per_agent = conc
            .zip(merged(window))
            .map(|(c, m)| (m / c * 10.0).round() / 10.0);
        [
            settled_pct,
            number(at(f, &["iface"])),
            number(at(f, &["conc"])),
            per_agent,
        ]
    };
    let (day, before) = (derived("last_24h"), derived("previous_24h"));
    let specs = [
        ("Overlaps settled by agents", Some(true), "%"),
        ("Interface notices delivered", Some(true), ""),
        ("Agents working at once", None, ""),
        ("Landed per agent", Some(true), ""),
    ];
    for (((label, better, unit), now), earlier) in specs.into_iter().zip(day).zip(before) {
        let shown = now.map_or("–".to_owned(), |v| format!("{}{unit}", trim(v)));
        let rest = match now {
            Some(_) => vec![arrow(now, earlier, better, t)],
            None => vec![Span::styled("No value in the last 24 hours", t.muted)],
        };
        out.push(figure(label, shown, rest));
    }
    let sum = |key: &str| -> f64 {
        (at(c, &["windows"])
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]))
        .iter()
        .filter_map(|w| number(at(w, &[key])))
        .sum()
    };
    let partial = if at(c, &["complete"]).as_bool() == Some(false) {
        " The log is still being read; these are the figures so far."
    } else {
        ""
    };
    let said = format!(
        "{} of {} refused writes in the last 7 days were completed by the same agent.{partial}",
        sum("settled"),
        sum("refused")
    );
    prose(out, &said, t.muted, 2, width);
}

/// GitHub's state, and the command that turns it on while it is off.
fn github(out: &mut Vec<Line<'static>>, gh: &Value, t: &Tones, width: usize) {
    let (title, why) = match text(at(gh, &["state"])).as_str() {
        "on" => return,
        "error" => ("GitHub could not be read", text(at(gh, &["error"])).to_owned()),
        "no_cli" => ("GitHub data needs gh", text(at(gh, &["detail"])).to_owned()),
        "signed_out" => ("gh is signed out", text(at(gh, &["detail"])).to_owned()),
        _ => (
            "GitHub data is off",
            "Change failure rate, time to restore and the backlog come from GitHub, read through your own gh sign-in. To turn it on, run:".to_owned(),
        ),
    };
    heading(out, title, "", t);
    prose(out, &why, t.muted, 2, width);
    if text(at(gh, &["state"])) == "off" {
        prose(out, &text(at(gh, &["command"])), Style::new(), 2, width);
    }
}

/// The measured arrow: the change from the 24 hours before, green when
/// better, red when worse and plain when the figure has no better
/// direction. The sign carries the meaning without color.
fn arrow(
    now: Option<f64>,
    before: Option<f64>,
    better_up: Option<bool>,
    t: &Tones,
) -> Span<'static> {
    let (Some(now), Some(before)) = (now, before) else {
        return Span::styled("no earlier value", t.muted);
    };
    let change = now - before;
    if change.abs() < 0.05 {
        return Span::styled("no change", t.muted);
    }
    let up = change > 0.0;
    let (sign, mark) = if up { ("+", "↑") } else { ("−", "↓") };
    let tone = match better_up {
        Some(better) if better == up => t.good,
        Some(_) => t.bad,
        None => t.muted,
    };
    Span::styled(format!("{mark} {sign}{}", trim(change.abs())), tone)
}

/// A sparkline of the days that have a value, scaled to the largest; a day
/// without one is a gap.
fn spark(values: &[Option<f64>]) -> String {
    let top = values.iter().flatten().fold(0.0_f64, |a, b| a.max(*b));
    values
        .iter()
        .map(|v| {
            // ▁ (U+2581) for the lowest of the eight heights up to █ (U+2588).
            let level = v.map(|v| {
                if top > 0.0 {
                    ((v / top) * 7.0).round().clamp(0.0, 7.0) as u32
                } else {
                    0
                }
            });
            level
                .and_then(|l| char::from_u32(0x2581 + l))
                .unwrap_or(' ')
        })
        .collect()
}

pub(super) fn hours(h: f64) -> String {
    if h < 1.0 {
        format!("{:.0} min", h * 60.0)
    } else if h < 48.0 {
        format!("{h:.1} h")
    } else {
        format!("{:.1} days", h / 24.0)
    }
}

fn age(minutes: i64) -> String {
    hours(minutes.max(0) as f64 / 60.0)
}

/// A whole number without a decimal point, otherwise one decimal.
pub(super) fn trim(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

/// A string of the answer as terminal text: control characters dropped, so
/// an error from Git or `gh` cannot move the cursor or restyle the screen,
/// and at most 2,000 characters.
pub(super) fn text(v: &Value) -> String {
    (v.as_str().unwrap_or("").chars())
        .filter(|c| !c.is_control())
        .take(2000)
        .collect()
}

pub(super) fn number(v: &Value) -> Option<f64> {
    v.as_f64()
}

pub(super) fn whole(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// `2026-12-03T07:24Z` as `3 Dec 07:24`.
pub(super) fn day_time(at: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = at.get(5..7).and_then(|m| m.parse::<usize>().ok());
    match (
        at.get(8..10),
        month.and_then(|m| MONTHS.get(m.wrapping_sub(1))),
        at.get(11..16),
    ) {
        (Some(day), Some(month), Some(time)) => {
            format!("{} {month} {time}", day.trim_start_matches('0'))
        }
        _ => at.to_owned(),
    }
}

/// Minutes since 1970 for the answer's UTC minute, `YYYY-MM-DDTHH:MMZ`.
pub(super) fn minutes(at: &str) -> Option<i64> {
    let field = |range: std::ops::Range<usize>| at.get(range).and_then(|s| s.parse::<i64>().ok());
    let (y, m, d) = (field(0..4)?, field(5..7)?, field(8..10)?);
    let (hour, minute) = (field(11..13)?, field(14..16)?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * DAY_MIN + hour * 60 + minute)
}

#[cfg(test)]
pub(in crate::cli::live) mod tests {
    use super::*;
    use serde_json::json;

    fn tones() -> Tones {
        Tones {
            accent: Style::new(),
            muted: Style::new(),
            good: Style::new(),
            warn: Style::new(),
            bad: Style::new(),
        }
    }

    pub(in crate::cli::live) fn answer() -> Value {
        let dora = json!({
            "days": [{"deploys": 9, "lead_h": 1.2}, {"deploys": 7, "lead_h": null}, {"deploys": 5, "lead_h": 0.1}],
            "bands": {"deploys": "Elite", "lead_h": "Elite"},
            "last_7d": {"deploys": 56, "lead_h": 1.5},
        });
        let classes = |f: u64, b: u64, e: u64| {
            json!({
                "feature": {"count": f, "share": 100 * f / (f + b + e)},
                "bug": {"count": b, "share": 100 * b / (f + b + e)},
                "enabler": {"count": e, "share": 100 * e / (f + b + e)},
                "unclassified": {"count": 0, "share": 0},
            })
        };
        json!({
            "asof": "2026-12-03T10:08Z",
            "delivery": {
                "state": "ok",
                "last_24h": {"merged": 11}, "previous_24h": {"merged": 19},
                "releases": [
                    {"tag": "v0.41.0", "t": "2026-12-03T07:24Z", "feature": 1, "bug": 0, "enabler": 2},
                    {"tag": "v0.39.0", "t": "2026-11-30T21:13Z", "feature": 1, "bug": 1, "enabler": 1},
                ],
                "waiting": {"feature": 2, "bug": 1, "total": 4, "oldest": "2026-12-03T08:08Z"},
                "dora": dora,
                "mix": {"last_24h": {"total": 13, "classes": classes(6, 1, 6)},
                        "last_7d": {"total": 372, "classes": classes(86, 50, 236)}},
                "policy": {"state": "ok", "mix": {"feature": 70, "bug": 20, "enabler": 10}},
            },
            "coordination": {
                "state": "ok", "events": 40, "complete": true,
                "last_24h": {"refused": 4, "settled": 3, "iface": 2, "conc": 2.0},
                "previous_24h": {"refused": 2, "settled": 2, "iface": 2, "conc": 1.0},
                "windows": [{"refused": 4, "settled": 3}, {"refused": 2, "settled": 2}],
            },
            "github": {"state": "off", "command": "git -C /repo config langspan.dashboardGithub true"},
        })
    }

    fn shown(answer: &Value) -> String {
        lines(answer, &tones(), 200, true)
            .0
            .iter()
            .map(Line::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn every_section_shows_in_the_views_order_with_its_figures() {
        let screen = shown(&answer());
        let order = [
            "Value delivered",
            "Delivery performance",
            "Work mix",
            "Coordination",
            "GitHub data is off",
        ];
        let at: Vec<usize> = order.iter().map(|s| screen.find(s).expect(s)).collect();
        assert!(at.windows(2).all(|p| p[0] < p[1]), "{screen}");
        for text in [
            "v0.41.0",
            "3 Dec 07:24",
            "1 · 0",
            "2 features, 1 fixes · oldest landed 2.0 h ago",
            "8.0/day",
            "✓ Elite",
            "1.5 h",
            "target 24 h",
            "Needs GitHub data",
            "against the 70 / 20 / 10 target",
            "372 changes",
            "Overlaps settled by agents",
            "75%",
            "↓ −25",
            "Landed per agent",
            "5 of 6 refused writes",
            "langspan.dashboardGithub true",
            "As of 2026-12-03 10:08 UTC",
        ] {
            assert!(screen.contains(text), "missing {text:?} in\n{screen}");
        }
        // Features released in the last 24 h: v0.41.0's one, up from none.
        assert!(
            screen.contains("Features released, 24 h     1         ↑ +1"),
            "{screen}"
        );
    }

    #[test]
    fn a_source_that_could_not_be_read_says_why_and_the_others_still_show() {
        let mut a = answer();
        a["delivery"] = json!({"state": "failed", "error": "no origin/HEAD\u{1b}[2J"});
        a["github"] = json!({"state": "error", "error": "gh timed out"});
        let screen = shown(&a);
        assert!(screen.contains("✗ Not read: no origin/HEAD"));
        assert!(!screen.contains('\u{1b}'), "an escape reached the screen");
        assert!(screen.contains("Not read: gh timed out"));
        assert!(screen.contains("Overlaps settled by agents"));
        assert!(!screen.contains("langspan.dashboardGithub"));
    }

    #[test]
    fn times_sparklines_and_ages_read_plainly() {
        assert_eq!(minutes("1970-01-02T00:01Z"), Some(DAY_MIN + 1));
        assert_eq!(minutes("2000-03-01T00:00Z"), Some(11_017 * DAY_MIN));
        assert_eq!(minutes("garbage"), None);
        assert_eq!(spark(&[Some(0.0), None, Some(4.0), Some(2.0)]), "▁ █▅");
        assert_eq!(spark(&[Some(0.0)]), "▁");
        assert_eq!(
            (hours(0.5), hours(3.0), hours(72.0)),
            ("30 min".into(), "3.0 h".into(), "3.0 days".into())
        );
        assert_eq!(day_time("2026-12-03T07:24Z"), "3 Dec 07:24");
    }
}
