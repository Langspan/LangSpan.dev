//! The GitHub figures (issue #670) from the pages `gh api` answers: main's
//! completed CI runs, issues and closed pull requests. GitHub text is data:
//! of each item only numbers, times, states and label names are kept, a
//! title is matched against fixed patterns and dropped, and an item whose
//! fields are not of the expected types is left out and counted.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::history::kind as change_kind;
use super::windows::{HOUR_MS, Span, median, min_opt, minute, minutes, percent};
use crate::{Error, person::today};

/// The backlog's kinds, in the order the page shows them.
const KINDS: [&str; 5] = [
    "Planned work",
    "Product bug",
    "CI and process breakage",
    "Review rework",
    "Automation noise",
];
/// The issue types a `type: NAME` label gives, in the order the page shows
/// them; any other label, or none, is untyped (issue #743).
pub(super) const TYPES: [&str; 5] = ["story", "bug", "enabler", "epic", "untyped"];
/// Words in a title that mark CI or process breakage, matched without case.
const BREAKAGE: [&str; 8] = [
    "flak",
    "fails on main",
    "merge queue",
    "release pr",
    "coverage fails",
    "fuzz",
    "dry run",
    "breaks the merge",
];

#[derive(Deserialize)]
struct Run {
    status: String,
    conclusion: Option<String>,
    updated_at: String,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
struct WireIssue {
    number: u64,
    title: String,
    labels: Vec<Label>,
    created_at: String,
    closed_at: Option<String>,
    pull_request: Option<Value>,
}

#[derive(Deserialize)]
struct WirePull {
    title: String,
    created_at: String,
    updated_at: String,
    merged_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Issue {
    created: u64,
    closed: Option<u64>,
    /// An index into `KINDS`.
    kind: usize,
    /// One of `TYPES`.
    type_: &'static str,
    bug: bool,
    follow_up: bool,
    /// The first `area: NAME` label, at most `AREA_CHARS` characters.
    area: Option<String>,
}

/// The most characters of an area label kept.
const AREA_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Pull {
    created: u64,
    merged: u64,
    kind: Option<&'static str>,
}

/// What the pages held, without their text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Github {
    /// Each completed run's finish time and whether it failed, a success
    /// otherwise; runs with another conclusion are left out.
    runs: Vec<(u64, bool)>,
    issues: BTreeMap<u64, Issue>,
    pulls: Vec<Pull>,
    /// Items left out because a field was missing or of another type.
    pub(super) dropped: u64,
}

fn ms(text: &str) -> Option<u64> {
    today::parse_rfc3339(text).ok()
}

/// `\bci\b` in a lowercased title: `ci` with no letter, digit or `_` beside it.
fn names_ci(lower: &str) -> bool {
    let word =
        |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80);
    let bytes = lower.as_bytes();
    lower.match_indices("ci").any(|(at, _)| {
        !word(at.checked_sub(1).and_then(|i| bytes.get(i))) && !word(bytes.get(at + 2))
    })
}

/// An issue's type: the first `type: NAME` label naming one of `TYPES`,
/// then the `bug` label, and otherwise untyped.
fn type_of(labels: &[&str]) -> &'static str {
    let typed = labels
        .iter()
        .filter_map(|label| label.strip_prefix("type: "))
        .find_map(|name| TYPES.into_iter().find(|t| *t == name));
    typed
        .or_else(|| labels.contains(&"bug").then_some("bug"))
        .unwrap_or("untyped")
}

/// The backlog's kind of an issue, from its labels and title.
fn kind(labels: &[&str], title: &str) -> usize {
    let has = |name: &str| labels.contains(&name);
    let lower = title.to_lowercase();
    if has("agentic-workflows") {
        4
    } else if has("review follow-up") {
        3
    } else if has("main-red") || names_ci(&lower) || BREAKAGE.iter().any(|w| lower.contains(w)) {
        2
    } else if has("bug") {
        1
    } else {
        0
    }
}

impl Github {
    /// Parse one page of items, counting malformed entries in `dropped`.
    fn page_items<T: serde::de::DeserializeOwned>(
        &mut self,
        page: &[u8],
        runs: bool,
    ) -> Result<(usize, Vec<T>), Error> {
        #[derive(Deserialize)]
        struct Runs {
            workflow_runs: Vec<Value>,
        }
        let raw: Vec<Value> = if runs {
            serde_json::from_slice::<Runs>(page).map(|r| r.workflow_runs)
        } else {
            serde_json::from_slice(page)
        }
        .map_err(|e| format!("GitHub's answer is not the JSON expected: {e}"))?;
        let count = raw.len();
        let mut out = Vec::with_capacity(count);
        for item in raw {
            match serde_json::from_value(item) {
                Ok(v) => out.push(v),
                Err(_) => self.dropped += 1,
            }
        }
        Ok((count, out))
    }

    /// One page of `actions/runs`; the number of runs it held.
    pub(super) fn add_runs(&mut self, page: &[u8]) -> Result<usize, Error> {
        let (count, runs) = self.page_items::<Run>(page, true)?;
        for run in runs.into_iter().filter(|r| r.status == "completed") {
            match (run.conclusion.as_deref(), ms(&run.updated_at)) {
                (Some("success"), Some(at)) => self.runs.push((at, false)),
                (Some("failure"), Some(at)) => self.runs.push((at, true)),
                (_, None) => self.dropped += 1,
                _ => {}
            }
        }
        Ok(count)
    }

    /// One page of `issues`, which also lists pull requests; those are left
    /// out. The number of items it held.
    pub(super) fn add_issues(&mut self, page: &[u8]) -> Result<usize, Error> {
        let (count, issues) = self.page_items::<WireIssue>(page, false)?;
        for issue in issues {
            if issue.pull_request.is_some() {
                continue;
            }
            let closed = issue.closed_at.as_deref().map(ms);
            let (Some(created), None | Some(Some(_))) = (ms(&issue.created_at), closed) else {
                self.dropped += 1;
                continue;
            };
            let labels: Vec<&str> = issue.labels.iter().map(|l| l.name.as_str()).collect();
            self.issues.insert(
                issue.number,
                Issue {
                    created,
                    closed: closed.flatten(),
                    kind: kind(&labels, &issue.title),
                    type_: type_of(&labels),
                    bug: labels.contains(&"bug"),
                    follow_up: labels.contains(&"review follow-up"),
                    area: labels
                        .iter()
                        .find(|l| l.starts_with("area: "))
                        .map(|l| l.chars().take(AREA_CHARS).collect()),
                },
            );
        }
        Ok(count)
    }

    /// One page of closed pull requests, newest update first: the number it
    /// held and its oldest update time, which ends the reading.
    pub(super) fn add_pulls(&mut self, page: &[u8]) -> Result<(usize, Option<u64>), Error> {
        let (count, pulls) = self.page_items::<WirePull>(page, false)?;
        let mut oldest = None::<u64>;
        for pull in pulls {
            let updated = ms(&pull.updated_at);
            oldest = min_opt(oldest, updated);
            let merged = pull.merged_at.as_deref().map(ms);
            match (ms(&pull.created_at), merged, updated) {
                (_, None, Some(_)) => {}
                (Some(created), Some(Some(merged)), Some(_)) => self.pulls.push(Pull {
                    created,
                    merged,
                    kind: change_kind(&pull.title),
                }),
                _ => self.dropped += 1,
            }
        }
        Ok((count, oldest))
    }

    fn count_issues(&self, f: impl Fn(&Issue) -> bool) -> usize {
        self.issues.values().filter(|i| f(i)).count()
    }

    fn open_at(&self, at: u64, follow_up: bool) -> usize {
        self.count_issues(|i| {
            i.created <= at && i.closed.is_none_or(|c| c > at) && (!follow_up || i.follow_up)
        })
    }

    fn closed_in(&self, span: Span) -> usize {
        self.count_issues(|i| i.closed.is_some_and(|at| span.holds(at)))
    }

    /// From the first failed run of a red streak finishing to the next green
    /// run finishing: each recovery's end and its minutes.
    fn recoveries(&self) -> Vec<(u64, u64)> {
        let mut runs = self.runs.clone();
        runs.sort_unstable();
        let (mut red_since, mut found) = (None, Vec::new());
        for (at, failed) in runs {
            match (failed, red_since) {
                (true, None) => red_since = Some(at),
                (false, Some(since)) => {
                    found.push((at, minutes(at - since)));
                    red_since = None;
                }
                _ => {}
            }
        }
        found
    }

    /// A span's delivery and flow figures, and its backlog at its end.
    pub(super) fn figures(&self, span: Span) -> Value {
        let (runs, failed) = (self.runs.iter())
            .filter(|(at, _)| span.holds(*at))
            .fold((0u64, 0u64), |(n, f), &(_, fail)| {
                (n + 1, f + u64::from(fail))
            });
        let recoveries = (self.recoveries().into_iter())
            .filter_map(|(at, mins)| span.holds(at).then_some(mins))
            .collect();
        let merged: Vec<&Pull> = self.pulls.iter().filter(|p| span.holds(p.merged)).collect();
        let of = |kind| merged.iter().filter(|p| p.kind == Some(kind)).count();
        let end = span.to.saturating_sub(1);
        json!({
            "main_runs": runs,
            "main_fail": failed,
            // Failed main runs over completed ones, in percent.
            "cfr": percent(failed, runs),
            "recover_min": median(recoveries),
            "prs": merged.len(),
            "pr_feat": of("feat"),
            "pr_fix": of("fix"),
            "cycle_min": median(merged.iter().map(|p| minutes(p.merged.saturating_sub(p.created))).collect()),
            "filed": self.count_issues(|i| span.holds(i.created)),
            "bugs": self.count_issues(|i| span.holds(i.created) && i.bug),
            "closed": self.closed_in(span),
            "open": self.open_at(end, false),
            "debt": self.open_at(end, true),
        })
    }

    /// The burn-up from `from` to `now_ms`: issues filed and closed since
    /// `from`, and open, at the end of each hour; every 6 hours, those filed
    /// by kind and those closed; and the open issues and the last 24 hours'
    /// filed ones by kind.
    pub(super) fn backlog(&self, from: u64, now_ms: u64, day: Span) -> Value {
        let starts = |step: u64| (from - from % step..now_ms).step_by(step as usize);
        let burn: Vec<Value> = starts(HOUR_MS)
            .map(|t| {
                let span = Span {
                    from,
                    to: (t + HOUR_MS).min(now_ms),
                };
                json!({
                    "t": minute(t),
                    "filed": self.count_issues(|i| span.holds(i.created)),
                    "closed": self.closed_in(span),
                    "open": self.open_at(span.to - 1, false),
                })
            })
            .collect();
        let count_by = |names: &[&str], hit: &dyn Fn(&Issue, usize, &str) -> bool| -> Value {
            Value::Object(
                (names.iter().enumerate())
                    .map(|(n, &name)| (name.into(), self.count_issues(|i| hit(i, n, name)).into()))
                    .collect(),
            )
        };
        let by_kind =
            |pick: &dyn Fn(&Issue) -> bool| count_by(&KINDS, &|i, n, _| i.kind == n && pick(i));
        let six: Vec<Value> = starts(6 * HOUR_MS)
            .map(|t| {
                let span = Span { from: t, to: (t + 6 * HOUR_MS).min(now_ms) };
                super::with(
                    by_kind(&|i| span.holds(i.created)),
                    json!({"t": minute(t), "partial": span.to < t + 6 * HOUR_MS, "closed": self.closed_in(span)}),
                )
            })
            .collect();
        json!({
            "kinds": KINDS,
            "burn": burn,
            "six": six,
            "open_by_kind": by_kind(&|i| i.closed.is_none()),
            "filed_by_kind_24h": by_kind(&|i| day.holds(i.created)),
            "open_by_type": count_by(&TYPES, &|i, _, t| i.closed.is_none() && i.type_ == t),
        })
    }

    /// The type of issue `number` while it is open; `None` once it is
    /// closed, or when GitHub did not list it.
    pub(super) fn open_type(&self, number: u64) -> Option<&'static str> {
        let issue = self.issues.get(&number)?;
        issue.closed.is_none().then_some(issue.type_)
    }

    /// Each issue's area label, for the issues that have one.
    pub(super) fn areas(&self) -> BTreeMap<u64, String> {
        (self.issues.iter())
            .filter_map(|(number, issue)| Some((*number, issue.area.clone()?)))
            .collect()
    }

    /// The type and area of issue `number`, when it was read, open or closed.
    pub(super) fn type_and_area(&self, number: u64) -> Option<(&'static str, Option<&str>)> {
        let issue = self.issues.get(&number)?;
        Some((issue.type_, issue.area.as_deref()))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const H: u64 = HOUR_MS;
    /// 2026-11-25T20:30Z, as in the page's golden test.
    const NOW: u64 = 1_795_638_600_000;

    /// The pages `gh api` answers, as `gh.rs` reads them, in GitHub's REST
    /// shape: the runs, the issues changed since the windows, every open
    /// issue, and the closed pull requests.
    pub(in crate::person::value) fn fixtures() -> Github {
        let page = |name: &str| {
            let dir = env!("CARGO_MANIFEST_DIR");
            std::fs::read(format!("{dir}/tests/fixtures/github/{name}.json")).unwrap()
        };
        let mut github = Github::default();
        assert_eq!(github.add_runs(&page("runs")).unwrap(), 7);
        assert_eq!(github.add_issues(&page("issues")).unwrap(), 6);
        assert_eq!(github.add_issues(&page("open-issues")).unwrap(), 5);
        let (pulls, oldest) = github.add_pulls(&page("pulls")).unwrap();
        assert_eq!((pulls, oldest), (4, ms("2026-11-24T10:01:00Z")));
        github
    }

    #[test]
    fn the_pages_give_failure_rate_recovery_flow_and_backlog() {
        let github = fixtures();
        // A run without a time and an issue whose labels are text.
        assert_eq!(github.dropped, 2);
        let day = Span {
            from: NOW - 20 * H - 30 * 60_000,
            to: NOW,
        };
        assert_eq!(
            github.figures(day),
            json!({"main_runs": 4, "main_fail": 2, "cfr": 50, "recover_min": 60,
                "prs": 2, "pr_feat": 1, "pr_fix": 1, "cycle_min": 10,
                "filed": 4, "bugs": 1, "closed": 1, "open": 5, "debt": 1})
        );
        let before = Span {
            from: day.from - 24 * H,
            to: day.from,
        };
        assert_eq!(
            github.figures(before),
            json!({"main_runs": 0, "main_fail": 0, "cfr": null, "recover_min": null,
                "prs": 1, "pr_feat": 0, "pr_fix": 0, "cycle_min": 60,
                "filed": 1, "bugs": 0, "closed": 0, "open": 2, "debt": 0})
        );
        let backlog = github.backlog(NOW - 7 * 24 * H, NOW, day);
        let open = json!({"Planned work": 2, "Product bug": 0, "CI and process breakage": 1,
            "Review rework": 1, "Automation noise": 1});
        assert_eq!(backlog["open_by_kind"], open);
        let filed = json!({"Planned work": 1, "Product bug": 1, "CI and process breakage": 1,
            "Review rework": 1, "Automation noise": 0});
        assert_eq!(backlog["filed_by_kind_24h"], filed);
        let burn = backlog["burn"].as_array().unwrap();
        assert_eq!(burn.len(), 7 * 24 + 1, "the hour now holds included");
        assert_eq!(
            burn.last().unwrap(),
            &json!({"t": "2026-11-25T20:00Z", "filed": 5, "closed": 1, "open": 5})
        );
        let six = backlog["six"].as_array().unwrap();
        let noon = six.iter().find(|row| row["t"] == "2026-11-25T12:00Z");
        let noon = noon.unwrap();
        let counts = ["Review rework", "Planned work", "Product bug", "closed"].map(|k| &noon[k]);
        assert_eq!(counts, [&json!(1), &json!(1), &json!(0), &json!(1)]);
        assert_eq!(six.last().unwrap()["partial"], true);
    }

    #[test]
    fn kinds_come_from_fixed_labels_and_title_words() {
        for (names, title, expected) in [
            (&["agentic-workflows", "bug"][..], "x", 4),
            (&["review follow-up", "bug"], "CI", 3),
            (&["main-red"], "x", 2),
            (&[], "The CI job is red", 2),
            (&[], "ci: pin the runner", 2),
            (&[], "A flaky test", 2),
            (&["bug"], "Fuzz target crashes", 2),
            (&["bug"], "The cinema decides", 1),
            (&[], "Specific circles", 0),
            (&[], "ci_cache", 0),
            (&["Bug"], "x", 0),
        ] {
            assert_eq!(kind(names, title), expected, "{names:?} {title}");
        }
        for (names, expected) in [
            (&["P1", "type: story"][..], "story"),
            (&["type: spike", "type: enabler"], "enabler"),
            (&["bug", "type: epic"], "epic"),
            (&["bug"], "bug"),
            (&["type: Story"], "untyped"),
            (&["type: <b>x</b>"], "untyped"),
            (&[], "untyped"),
        ] {
            assert_eq!(type_of(names), expected, "{names:?}");
        }
    }

    /// An open issue has its type; a closed or unlisted one has none, and
    /// the open ones are counted by type.
    #[test]
    fn open_issues_are_counted_by_type_and_a_closed_one_has_none() {
        let mut github = Github::default();
        let issue = |n: u64, label: &str, closed: &str| {
            json!({"number": n, "title": "t", "labels": [{"name": label}],
                "created_at": "2026-11-25T10:00:00Z", "closed_at": serde_json::from_str::<Value>(closed).unwrap()})
        };
        let page = json!([
            issue(1, "type: story", "null"),
            issue(2, "type: story", "null"),
            issue(3, "bug", "null"),
            issue(4, "type: story", "\"2026-11-25T12:00:00Z\""),
        ]);
        github.add_issues(page.to_string().as_bytes()).unwrap();
        assert_eq!(
            (
                github.open_type(1),
                github.open_type(3),
                github.open_type(4),
                github.open_type(9)
            ),
            (Some("story"), Some("bug"), None, None)
        );
        let day = Span {
            from: NOW - 24 * H,
            to: NOW,
        };
        let backlog = github.backlog(NOW - 48 * H, NOW, day);
        let want = json!({"story": 2, "bug": 1, "enabler": 0, "epic": 0, "untyped": 0});
        assert_eq!(backlog["open_by_type"], want);
    }

    #[test]
    fn a_page_that_is_not_the_expected_json_fails_and_empty_pages_are_empty() {
        let mut github = Github::default();
        assert!(github.add_runs(b"[]").is_err());
        assert!(github.add_issues(b"{\"message\": \"Not Found\"}").is_err());
        assert!(github.add_pulls(b"not json").is_err());
        assert_eq!(github.add_runs(b"{\"workflow_runs\": []}").unwrap(), 0);
        assert_eq!(github.add_pulls(b"[]").unwrap(), (0, None));
        assert_eq!(github, Github::default());
    }
}
