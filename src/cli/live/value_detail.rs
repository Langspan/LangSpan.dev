//! What the Value view keeps under its charts and disclosures: each
//! section's charts by day or by window, its tables, the backlog, work in
//! progress by area, the landing queue and how the figures are measured.
//! Tables and the coordination charts fold away unless `open`, as the web
//! view's disclosures do.

use super::Tones;
use super::chart::{self, Chart};
use super::value::{at, day_time, hours, list, minutes, number, prose, text, trim, whole};
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use serde_json::Value;

/// Where one context's lines go, and how wide and how open they are.
pub(in crate::cli::live) struct Doc<'a> {
    pub out: Vec<Line<'static>>,
    pub t: &'a Tones,
    pub width: usize,
    /// Tables and folded charts shown (`t`).
    pub open: bool,
}

impl Doc<'_> {
    fn push(&mut self, line: Line<'static>) {
        self.out.push(line);
    }

    fn blank(&mut self) {
        self.out.push(Line::raw(""));
    }

    fn note(&mut self, text: &str) {
        let (muted, width) = (self.t.muted, self.width);
        prose(&mut self.out, text, muted, 2, width);
    }

    /// A folded block: its lines when open, otherwise one line naming it.
    fn fold(&mut self, title: &str, lines: impl FnOnce(&Tones) -> Vec<Line<'static>>) {
        self.blank();
        if self.open {
            self.push(Line::styled(format!("  ▾ {title}"), Style::new().bold()));
            let lines = lines(self.t);
            self.out.extend(lines);
        } else {
            self.push(Line::from(vec![
                Span::raw(format!("  ▸ {title}")),
                Span::styled("  t shows", self.t.muted),
            ]));
        }
    }

    /// Charts two to a row when they fit, otherwise one under another.
    fn charts(&mut self, charts: Vec<Vec<Line<'static>>>) {
        let widest = (charts.iter().flatten())
            .map(Line::width)
            .max()
            .unwrap_or(0)
            + 4;
        let mut charts = charts.into_iter();
        while let Some(left) = charts.next() {
            self.blank();
            let indent = |lines: Vec<Line<'static>>| -> Vec<Line<'static>> {
                lines
                    .into_iter()
                    .map(|mut l| {
                        l.spans.insert(0, Span::raw("  "));
                        l
                    })
                    .collect()
            };
            if 2 + 2 * widest <= self.width {
                if let Some(right) = charts.next() {
                    self.out
                        .extend(chart::beside(indent(left), right, 2 + widest));
                    continue;
                }
            } else if let Some(right) = charts.next() {
                self.out.extend(indent(left));
                self.blank();
                self.out.extend(indent(right));
                continue;
            }
            self.out.extend(indent(left));
        }
    }
}

/// Monday to Sunday from the answer's minute: 1970-01-01 was a Thursday.
fn weekday(at: &str) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    minutes(at)
        .and_then(|m| DAYS.get(m.div_euclid(24 * 60).rem_euclid(7) as usize))
        .map_or_else(|| at.to_owned(), |d| (*d).to_owned())
}

/// `Wed 16:00` for a window's start.
fn window_label(at: &str) -> String {
    format!("{} {}", weekday(at), at.get(11..16).unwrap_or(""))
}

fn ends<F: Fn(&str) -> String>(rows: &[Value], label: F) -> (String, String) {
    let first = rows
        .first()
        .map(|r| label(&text(at(r, &["t"]))))
        .unwrap_or_default();
    let last = rows
        .last()
        .map(|r| label(&text(at(r, &["t"]))))
        .unwrap_or_default();
    (first, last)
}

/// "Every release": each release of the 7 days and what it delivered.
pub(super) fn releases(doc: &mut Doc<'_>, delivery: &Value) {
    let rows: Vec<Vec<String>> = (list(at(delivery, &["releases"])).iter())
        .map(|r| {
            let n = |k: &str| whole(at(r, &[k])).to_string();
            vec![
                text(at(r, &["tag"])),
                day_time(&text(at(r, &["t"]))),
                n("feature"),
                n("bug"),
                n("enabler"),
                n("unclassified"),
            ]
        })
        .collect();
    doc.fold("Every release", |t| {
        chart::table(
            &[
                "Release",
                "Published (UTC)",
                "Features",
                "Fixes",
                "Enablers",
                "No type",
            ],
            &rows,
            t,
        )
    });
}

/// The DORA charts by day, batch size, what is not measured and every day.
pub(super) fn performance(doc: &mut Doc<'_>, answer: &Value) {
    let git = at(answer, &["delivery"]);
    let gh = at(answer, &["github"]);
    let git_days = list(at(git, &["dora", "days"]));
    let github_on = text(at(gh, &["state"])) == "on";
    let gh_days = if github_on {
        list(at(gh, &["dora", "days"]))
    } else {
        &[]
    };
    let (first, last) = ends(git_days, weekday);
    let series = |days: &[Value], key: &str| days.iter().map(|d| number(at(d, &[key]))).collect();
    let chart = |title, note, days: &[Value], key, unit, target| Chart {
        title,
        note,
        values: series(days, key),
        inner: None,
        first: first.clone(),
        last: last.clone(),
        cell: 3,
        target,
        unit,
        step: "a day",
        partial: true,
    };
    let mut charts = Vec::new();
    if text(at(git, &["state"])) == "ok" {
        charts.push(chart::draw(
            &chart("Releases", "per day", git_days, "deploys", "", None),
            doc.t,
        ));
        let lead = chart(
            "Lead time",
            "hours, landed to released",
            git_days,
            "lead_h",
            " h",
            Some((24.0, "Elite: 1 day")),
        );
        charts.push(chart::draw(&lead, doc.t));
    }
    if github_on {
        let cfr = chart(
            "Change failure rate",
            "main CI runs failed",
            gh_days,
            "cfr",
            "%",
            Some((5.0, "Elite: 5%")),
        );
        charts.push(chart::draw(&cfr, doc.t));
        let restore = chart(
            "Time to restore",
            "minutes, red to green",
            gh_days,
            "recover_min",
            " min",
            Some((60.0, "Elite: 60 min")),
        );
        charts.push(chart::draw(&restore, doc.t));
    }
    doc.charts(charts);
    if text(at(git, &["state"])) != "ok" {
        return;
    }
    doc.blank();
    let batch = match at(git, &["promotions"]).as_array() {
        Some(promotions) => format!(
            "Batch size: a median of {} landings per promotion over {} promotions to the release branch in the last 7 days.",
            number(at(git, &["dora", "batch"])).map_or("no".to_owned(), trim),
            promotions.len()
        ),
        None => "Batch size: not measured. Changes land on the release branch itself; name the branch they land on first with git config langspan.dashboardLanded BRANCH.".to_owned(),
    };
    doc.note(&batch);
    doc.note("Not measured yet: released changes that later needed a fix. That needs a fix to name the change it repairs.");
    let by_t = |days: &[Value], t: &str, key: &str| {
        (days.iter().find(|d| text(at(d, &["t"])) == t))
            .and_then(|d| number(at(d, &[key])))
            .map_or("–".to_owned(), trim)
    };
    let rows: Vec<Vec<String>> = git_days
        .iter()
        .map(|d| {
            let t = text(at(d, &["t"]));
            let mut row = vec![
                format!("{} {}", weekday(&t), day_time(&t)),
                by_t(git_days, &t, "deploys"),
                by_t(git_days, &t, "lead_h"),
            ];
            if github_on {
                row.extend(
                    ["main_runs", "main_fail", "cfr", "recover_min"].map(|k| by_t(gh_days, &t, k)),
                );
            }
            row
        })
        .collect();
    let mut head = vec!["Day from (UTC)", "Releases", "Lead (h)"];
    if github_on {
        head.extend(["Runs", "Failed", "Failed (%)", "Restore (min)"]);
    }
    doc.fold("Every day", |t| chart::table(&head, &rows, t));
}

const MIX_NAMES: [(&str, &str); 4] = [
    ("feature", "Features"),
    ("bug", "Bugs"),
    ("enabler", "Enablers"),
    ("unclassified", "No type"),
];
const TYPES: [(&str, &str); 8] = [
    ("feat", "Features"),
    ("fix", "Fixes"),
    ("test", "Tests"),
    ("docs", "Docs"),
    ("refactor", "Refactors"),
    ("chore", "Chores"),
    ("ci", "CI"),
    ("other", "Other"),
];

/// The mix's numbers by kind and by commit type, why the target is the
/// default, and work in progress by area.
pub(super) fn mix(doc: &mut Doc<'_>, answer: &Value) {
    let d = at(answer, &["delivery"]);
    let policy = at(d, &["policy"]);
    if text(at(policy, &["state"])) != "ok" {
        let why = [text(at(policy, &["detail"])), text(at(policy, &["error"]))].concat();
        if !why.is_empty() {
            doc.note(&why);
        }
    }
    let cell = |window: &str, group: &str, k: &str| {
        let e = at(d, &["mix", window, group, k]);
        let count = whole(at(e, &["count"]));
        match number(at(e, &["share"])) {
            Some(share) => format!("{count} ({}%)", trim(share)),
            None => count.to_string(),
        }
    };
    let kinds: Vec<Vec<String>> = MIX_NAMES
        .iter()
        .map(|(k, name)| {
            let target = number(at(policy, &["mix", k]))
                .map_or("–".to_owned(), |v| format!("{}%", trim(v)));
            vec![
                (*name).to_owned(),
                target,
                cell("last_24h", "classes", k),
                cell("last_7d", "classes", k),
            ]
        })
        .collect();
    doc.fold("Numbers", |t| {
        chart::table(&["Kind", "Target", "Last 24 h", "Last 7 days"], &kinds, t)
    });
    let mut types: Vec<Vec<String>> = TYPES
        .iter()
        .map(|(k, name)| {
            vec![
                (*name).to_owned(),
                cell("last_24h", "types", k),
                cell("last_7d", "types", k),
            ]
        })
        .collect();
    let total = |w: &str| whole(at(d, &["mix", w, "total"])).to_string();
    types.push(vec![
        "All landed".into(),
        total("last_24h"),
        total("last_7d"),
    ]);
    doc.fold("By commit type", |t| {
        chart::table(&["Type", "Last 24 h", "Last 7 days"], &types, t)
    });
    wip(doc, at(answer, &["wip"]));
}

/// Work in progress by area (issue #741): the sessions working now on each
/// area's issues against the policy's limit per area.
fn wip(doc: &mut Doc<'_>, w: &Value) {
    match text(at(w, &["state"])).as_str() {
        "ok" => {}
        "no_github" | "failed" => {
            let why = [text(at(w, &["detail"])), text(at(w, &["error"]))].concat();
            doc.blank();
            doc.note(&format!("Work in progress by area: {why}"));
            return;
        }
        _ => return,
    }
    let plural = |n: u64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let areas = list(at(w, &["areas"]));
    let over = areas
        .iter()
        .filter(|a| at(a, &["over"]).as_bool() == Some(true))
        .count() as u64;
    let against = number(at(w, &["per_area"])).map_or("with no limit per area".to_owned(), |l| {
        format!("against a limit of {} per area", trim(l))
    });
    let mut lead = format!(
        "{} working now, {against}. ",
        plural(whole(at(w, &["working"])), "session", "sessions")
    );
    lead += &if over > 0 {
        format!("{} over it.", plural(over, "area is", "areas are"))
    } else {
        "No area is over it.".to_owned()
    };
    let no_issue = whole(at(w, &["no_issue"]));
    if no_issue > 0 {
        lead += &format!(
            " {} no issue.",
            plural(no_issue, "session names", "sessions name")
        );
    }
    doc.blank();
    doc.note(&lead);
    let issues = |v: &Value| {
        let named: Vec<String> = list(at(v, &["issues"]))
            .iter()
            .filter_map(Value::as_u64)
            .map(|n| format!("#{n}"))
            .collect();
        if named.is_empty() {
            "–".to_owned()
        } else {
            named.join(", ")
        }
    };
    let mut rows: Vec<Vec<String>> = areas
        .iter()
        .map(|a| {
            let over = if at(a, &["over"]).as_bool() == Some(true) {
                " (over the limit)"
            } else {
                ""
            };
            vec![
                text(at(a, &["area"])),
                format!("{}{over}", whole(at(a, &["sessions"]))),
                issues(a),
            ]
        })
        .collect();
    let none = at(w, &["no_area"]);
    if whole(at(none, &["sessions"])) > 0 {
        rows.push(vec![
            "No area".into(),
            whole(at(none, &["sessions"])).to_string(),
            issues(none),
        ]);
    }
    if rows.is_empty() {
        return;
    }
    doc.fold("Work in progress by area", |t| {
        chart::table(&["Area", "Sessions", "Issues"], &rows, t)
    });
}

/// Section 4: open issues by type, and the open issues the repository ranks
/// highest by WSJF, by number.
pub(super) fn backlog(doc: &mut Doc<'_>, gh: &Value) {
    let t = doc.t;
    super::value::heading(
        &mut doc.out,
        "Backlog",
        "open issues by type, and the highest WSJF",
        t,
    );
    match text(at(gh, &["state"])).as_str() {
        "on" => {}
        "error" => {
            let why = text(at(gh, &["error"]));
            doc.push(Line::styled(format!("  ✗ Not read: {why}"), t.bad));
            return;
        }
        _ => {
            doc.note(
                "Needs GitHub data: open issues and their types come from GitHub issues (below).",
            );
            return;
        }
    }
    let types = at(gh, &["open_by_type"]);
    let open: u64 = ["story", "bug", "enabler", "epic", "untyped"]
        .iter()
        .map(|k| whole(at(types, &[k])))
        .sum();
    let mut cards = vec![Span::raw("  ")];
    for (k, name) in [
        ("story", "Open stories"),
        ("bug", "Open bugs"),
        ("enabler", "Open enablers"),
        ("epic", "Open epics"),
        ("untyped", "Open, no type"),
    ] {
        let n = whole(at(types, &[k]));
        if n > 0 || k == "story" || k == "bug" {
            cards.push(Span::raw(format!("{name} ")));
            cards.push(Span::styled(format!("{n}"), Style::new().bold()));
            cards.push(Span::styled("   ", t.muted));
        }
    }
    doc.push(Line::from(cards));
    let r = at(gh, &["ranking"]);
    if text(at(r, &["state"])) != "ok" {
        let why = [text(at(r, &["detail"])), text(at(r, &["error"]))].concat();
        doc.note(if why.is_empty() {
            "The answer has no ranking."
        } else {
            &why
        });
        return;
    }
    let top: Vec<&Value> = list(at(r, &["top"]))
        .iter()
        .filter(|i| at(i, &["issue"]).is_u64())
        .collect();
    let rows: Vec<Vec<String>> = top
        .iter()
        .map(|i| {
            let n = |k: &str| whole(at(i, &[k])).to_string();
            let wsjf = number(at(i, &["wsjf"])).map_or(String::new(), |w| format!("{w:.1}"));
            vec![
                format!("#{}", whole(at(i, &["issue"]))),
                text(at(i, &["type"])),
                wsjf,
                n("value"),
                n("time"),
                n("risk"),
                n("size"),
            ]
        })
        .collect();
    if !rows.is_empty() {
        doc.blank();
        doc.out.extend(chart::table(
            &["Issue", "Type", "WSJF", "Value", "Time", "Risk", "Size"],
            &rows,
            t,
        ));
    }
    let listed = if rows.is_empty() {
        ".".to_owned()
    } else {
        match rows.len() {
            1 => "; the one with the highest WSJF is listed.".to_owned(),
            n => format!("; the {n} with the highest WSJF are listed."),
        }
    };
    doc.note(&format!(
        "{open} open issues. {} of the {} issues scored in {} are open{listed}",
        whole(at(r, &["ranked_open"])),
        whole(at(r, &["ranked"])),
        text(at(r, &["source"])),
    ));
}

/// The coordination charts by four-hour window, under their fold, then the
/// landing queue.
pub(super) fn coordination(doc: &mut Doc<'_>, answer: &Value) {
    let c = at(answer, &["coordination"]);
    if text(at(c, &["state"])) == "ok" && whole(at(c, &["events"])) > 0 {
        let windows = list(at(c, &["windows"]));
        let merged = list(at(answer, &["delivery", "windows"]));
        let (first, last) = ends(windows, window_label);
        let partial = windows
            .last()
            .and_then(|w| at(w, &["partial"]).as_bool())
            .unwrap_or(false);
        let series = |key: &str| -> Vec<Option<f64>> {
            windows.iter().map(|w| number(at(w, &[key]))).collect()
        };
        let per_agent = windows
            .iter()
            .map(|w| {
                let conc = number(at(w, &["conc"])).filter(|c| *c > 0.0)?;
                let t = text(at(w, &["t"]));
                let landed = merged
                    .iter()
                    .find(|m| text(at(m, &["t"])) == t)
                    .and_then(|m| number(at(m, &["merged"])))?;
                Some((landed / conc * 10.0).round() / 10.0)
            })
            .collect();
        let chart = |title, note, values, inner| Chart {
            title,
            note,
            values,
            inner,
            first: first.clone(),
            last: last.clone(),
            cell: 1,
            target: None,
            unit: "",
            step: "a window",
            partial,
        };
        let drawn = [
            chart(
                "Refused writes",
                "green: completed by the same agent",
                series("refused"),
                Some(series("settled")),
            ),
            chart(
                "Interface notices to dependents",
                "per 4 hours",
                series("iface"),
                None,
            ),
            chart(
                "Agents working at once",
                "mean per 4 hours",
                series("conc"),
                None,
            ),
            chart("Landed per agent", "per 4 hours", per_agent, None),
        ]
        .map(|c| chart::draw(&c, doc.t));
        if doc.open {
            doc.blank();
            doc.push(Line::styled("  ▾ Charts by window", Style::new().bold()));
            doc.charts(drawn.into());
        } else {
            doc.fold("Charts by window", |_| Vec::new());
        }
    }
    queue(doc, at(answer, &["queue"]));
}

/// The landing queue (issue #814): what waits for the integration branch to
/// turn green and for how long, and how the queued landings that ran ended.
fn queue(doc: &mut Doc<'_>, q: &Value) {
    if text(at(q, &["state"])) != "ok" {
        return;
    }
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let took = |ms: f64| hours(ms / 3_600_000.0);
    let waiting = list(at(q, &["waiting"]));
    let day = at(q, &["last_24h"]);
    let mut lead = format!(
        "Landing queue: {} for the integration branch to turn green",
        plural(waiting.len(), "landing waits", "landings wait")
    );
    lead += &number(at(q, &["longest_waiting_ms"])).map_or(". ".to_owned(), |l| {
        format!(", the longest for {}. ", took(l))
    });
    let ran = whole(at(day, &["ran"])) as usize;
    lead += &format!(
        "In the last 24 hours {} and {} landed",
        plural(ran, "queued landing ran", "queued landings ran"),
        whole(at(day, &["landed"]))
    );
    lead += &match (
        number(at(day, &["wait_median_ms"])),
        number(at(day, &["wait_max_ms"])),
    ) {
        (Some(median), Some(max)) => format!(
            ", after a median wait of {} (longest {}).",
            took(median),
            took(max)
        ),
        _ => ".".to_owned(),
    };
    doc.blank();
    doc.note(&lead);
    let when = |v: &Value| number(v).map_or("–".to_owned(), |ms| epoch_label(ms as i64));
    let mut rows: Vec<Vec<String>> = waiting
        .iter()
        .map(|w| {
            let waited = number(at(w, &["waited_ms"])).map_or("–".to_owned(), took);
            vec![
                when(at(w, &["queued_ms"])),
                "Waiting".into(),
                format!("{waited} so far"),
                whole(at(w, &["commits"])).to_string(),
                "–".into(),
            ]
        })
        .collect();
    rows.extend(list(at(q, &["ran"])).iter().map(|r| {
        let waited = number(at(r, &["waited_ms"])).map_or("–".to_owned(), took);
        vec![
            when(at(r, &["queued_ms"])),
            when(at(r, &["ran_ms"])),
            waited,
            whole(at(r, &["commits"])).to_string(),
            text(at(r, &["result"])),
        ]
    }));
    if !rows.is_empty() {
        doc.fold("Queued landings", |t| {
            chart::table(
                &["Queued (UTC)", "Ran", "Waited", "Commits", "Result"],
                &rows,
                t,
            )
        });
    }
}

/// `3 Dec 07:24` for a wall time in milliseconds, in UTC.
fn epoch_label(ms: i64) -> String {
    let minutes = ms.div_euclid(60_000);
    let (days, minute) = (minutes.div_euclid(24 * 60), minutes.rem_euclid(24 * 60));
    // Civil date from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    day_time(&format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}Z",
        minute / 60,
        minute % 60
    ))
}

/// What each term means, as the web view's "How these are measured" says it.
const FACTS: [(&str, &str); 11] = [
    (
        "Released",
        "A change is released by the first tag on the release branch that contains it. Lead time runs from its landing to then.",
    ),
    (
        "Landed",
        "The commit time on the branch changes land on: the landing branch where one is set, otherwise the release branch.",
    ),
    (
        "Kinds",
        "From the Conventional Commits type: feat is a feature, fix a bug, test, docs, refactor, chore and ci enablers, anything else no type.",
    ),
    (
        "Promotion",
        "The first release-branch commit that carries a landing's tree. Its batch is the landings it was the first to carry.",
    ),
    (
        "Change failure rate",
        "Failed main CI runs over completed ones; main's CI stands in for production.",
    ),
    (
        "Time to restore",
        "From the first failed main run of a red streak finishing to the next green run finishing.",
    ),
    (
        "Days",
        "Seven 24-hour spans ending now, lined up with the 4-hour windows.",
    ),
    (
        "Bands",
        "Deployment frequency elite at a release a day, high at one a week. Lead time elite under a day, high under a week, medium under 30 days. Change failure rate elite to 5%, high to 10%, medium to 15%. Time to restore elite under an hour, high under a day, medium under a week.",
    ),
    (
        "WSJF",
        "Weighted shortest job first: value, time criticality and risk reduction added up, over the job size, as the repository scores them.",
    ),
    (
        "Arrows",
        "Change from the 24 hours before. Green is better, red is worse, plain has no better direction.",
    ),
    (
        "Trend",
        "Least-squares slope over the closed days or windows, said when at least 3 have a value.",
    ),
];

/// Section 6: how the figures are measured, each source, and what they
/// leave out or mix in, folded.
pub(super) fn method(doc: &mut Doc<'_>, answer: &Value) {
    let t = doc.t;
    super::value::heading(
        &mut doc.out,
        "How these are measured",
        "the rules, the sources and the confounders",
        t,
    );
    if !doc.open {
        doc.push(Line::from(vec![
            Span::raw("  ▸ Rules, sources and confounders"),
            Span::styled("  t shows", t.muted),
        ]));
        return;
    }
    let source = |s: &Value| match text(at(s, &["state"])).as_str() {
        "ok" | "on" => text(at(s, &["source"])),
        "off" | "no_cli" | "signed_out" => "Not connected".to_owned(),
        _ => format!("Not read: {}", text(at(s, &["error"]))),
    };
    let sources = [
        ("Coordinator", source(at(answer, &["coordination"]))),
        ("Git", source(at(answer, &["delivery"]))),
        ("GitHub", source(at(answer, &["github"]))),
    ];
    let width = doc.width;
    for (term, said) in FACTS
        .iter()
        .map(|(a, b)| (*a, (*b).to_owned()))
        .chain(sources)
    {
        doc.push(Line::styled(format!("  {term}"), Style::new().bold()));
        prose(&mut doc.out, &said, Style::new(), 4, width);
    }
    doc.blank();
    for said in list(at(answer, &["confounders"])) {
        let said = text(said);
        let mut lines = Vec::new();
        prose(&mut lines, &said, t.muted, 4, width);
        if let Some(first) = lines.first_mut() {
            first.spans.insert(0, Span::styled("  •", t.muted));
            if let Some(span) = first.spans.get_mut(1) {
                span.content = span.content.trim_start_matches(' ').to_owned().into();
                span.content = format!(" {}", span.content).into();
            }
        }
        doc.out.extend(lines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_epochs_read_as_weekdays_and_utc_times() {
        assert_eq!(weekday("2026-12-03T00:00Z"), "Thu");
        assert_eq!(weekday("2026-11-30T23:59Z"), "Mon");
        assert_eq!(window_label("2026-12-02T16:00Z"), "Wed 16:00");
        assert_eq!(epoch_label(0), "1 Jan 00:00");
        assert_eq!(epoch_label(1_795_638_600_000), "25 Nov 20:30");
    }

    fn tones() -> Tones {
        Tones {
            accent: Style::new(),
            muted: Style::new(),
            good: Style::new(),
            warn: Style::new(),
            bad: Style::new(),
        }
    }

    fn shown(answer: &Value, open: bool) -> String {
        let (lines, _) = super::super::value::lines(answer, &tones(), 100, open);
        lines
            .iter()
            .map(Line::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The test answer with GitHub on, a ranking, a queue, work in
    /// progress and confounders.
    fn full() -> Value {
        let mut a = super::super::value::tests::answer();
        let gh = serde_json::json!({
            "state": "on", "source": "GitHub, read through gh", "repository": "o/r",
            "dora": {"days": [{"t": "2026-11-30T12:00Z", "cfr": 9, "main_runs": 11, "main_fail": 1},
                              {"t": "2026-12-01T12:00Z", "cfr": 0, "main_runs": 4, "main_fail": 0}],
                     "bands": {"cfr": "High"}, "last_7d": {"cfr": 6, "recover_min": 30}},
            "open_by_type": {"story": 5, "bug": 1, "enabler": 2},
            "ranking": {"state": "ok", "source": ".langspan/wsjf.json on main", "ranked": 41, "ranked_open": 2,
                        "top": [{"issue": 383, "type": "enabler", "wsjf": 5.0, "value": 2, "time": 3, "risk": 5, "size": 2}]},
        });
        if let Some(fields) = a.as_object_mut() {
            fields.insert("github".into(), gh);
            fields.insert("queue".into(), serde_json::json!({"state": "ok", "waiting": [{"commits": 2, "queued_ms": 0, "waited_ms": 5_400_000}],
                "longest_waiting_ms": 5_400_000, "last_24h": {"ran": 1, "landed": 1, "wait_median_ms": 60_000, "wait_max_ms": 60_000},
                "ran": [{"commits": 1, "queued_ms": 0, "ran_ms": 60_000, "waited_ms": 60_000, "result": "landed"}]}));
            fields.insert("wip".into(), serde_json::json!({"state": "ok", "working": 3, "per_area": 1, "no_issue": 0,
                "areas": [{"area": "area: H", "sessions": 2, "issues": [7, 9], "over": true}], "no_area": {"sessions": 0, "issues": []}}));
            fields.insert(
                "confounders".into(),
                serde_json::json!(["A long confounder.\u{1b}[2J"]),
            );
        }
        a
    }

    #[test]
    fn folds_name_each_table_until_t_opens_them() {
        let closed = shown(&full(), false);
        for name in [
            "▸ Every release",
            "▸ Every day",
            "▸ Numbers",
            "▸ By commit type",
            "▸ Work in progress by area",
            "▸ Charts by window",
            "▸ Queued landings",
            "▸ Rules, sources and confounders",
        ] {
            assert!(closed.contains(name), "missing {name:?} in\n{closed}");
        }
        assert!(!closed.contains("Failed (%)") && !closed.contains("Refused writes\n"));
        let open = shown(&full(), true);
        for text in [
            "Release  Published (UTC)",
            "Day from (UTC)",
            "Failed (%)",
            "Kind      Target",
            "All landed",
            "area: H",
            "2 (over the limit)",
            "#7, #9",
            "Refused writes",
            "Interface notices to dependents",
            "Queued (UTC)",
            "Waiting",
            "1.5 h so far",
            "landed",
            "Released",
            "Bands",
            "• A long confounder.",
            "GitHub, read through gh",
        ] {
            assert!(open.contains(text), "missing {text:?} in\n{open}");
        }
        assert!(!open.contains('\u{1b}'), "an escape reached the screen");
    }

    #[test]
    fn with_github_on_the_backlog_ranks_and_the_dora_charts_have_its_keys() {
        let open = shown(&full(), true);
        for text in [
            "Open stories 5",
            "Open bugs 1",
            "Open enablers 2",
            "#383",
            "5.0",
            "highest WSJF is listed",
            "Change failure rate",
            "main CI runs failed",
            "Time to restore",
            "┄ Elite: 60 min",
            "5 of 6 refused writes",
        ] {
            assert!(open.contains(text), "missing {text:?} in\n{open}");
        }
        assert!(!open.contains("GitHub data is off"));
        let off = shown(&super::super::value::tests::answer(), true);
        assert!(off.contains("Needs GitHub data: open issues"));
        assert!(off.contains("GitHub data is off"));
    }

    #[test]
    fn each_section_heading_is_marked_for_the_bracket_keys() {
        let (lines, marks) = super::super::value::lines(&full(), &tones(), 100, false);
        let heads: Vec<String> = marks
            .iter()
            .filter_map(|m| lines.get(*m))
            .map(|l| {
                l.spans
                    .first()
                    .map(|s| s.content.to_string())
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            heads,
            [
                "Value delivered",
                "Delivery performance",
                "Work mix",
                "Backlog",
                "Coordination",
                "How these are measured"
            ]
        );
    }
}
