use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub(crate) const MAX_DAYS_AHEAD: i64 = 14;
const FILE_BYTES_LIMIT: usize = 64 * 1024;
const MAX_TESTS: usize = 64;
const GIT_BUDGET: Duration = Duration::from_secs(30);
const ISSUE_STATE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    tests: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub(crate) test: String,
    pub(crate) issue: u64,
    pub(crate) expires: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Quarantine {
    pub(crate) excused: BTreeMap<String, Entry>,
    pub(crate) problems: Vec<String>,
    pub(crate) left_out: Vec<String>,
}

fn parse(path: &str, revision: &str, bytes: &[u8]) -> Result<Vec<Entry>, crate::Error> {
    let file: File = serde_json::from_slice(bytes).map_err(|e| {
        crate::text::or_newer_at(
            revision,
            &e,
            format!("{path} is not a valid quarantine file: {e}"),
        )
    })?;
    if file.version != 1 {
        let message = format!(
            "{path} at {revision} has version {}; this LangSpan reads version 1",
            file.version
        );
        return Err(if file.version > 1 {
            format!("{message}; if a newer LangSpan wrote it, upgrade, or change it at {revision}")
        } else {
            message
        }
        .into());
    }
    if file.tests.len() > MAX_TESTS {
        return Err(format!("{path} lists more than {MAX_TESTS} tests").into());
    }
    Ok(file.tests)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

fn day_number(text: &str) -> Option<i64> {
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return None;
    }
    let (year, month, day): (i64, i64, i64) =
        (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    let first = days_from_civil(year, month, 1);
    let next_month = if month == 12 {
        days_from_civil(year + 1, 1, 1)
    } else {
        days_from_civil(year, month + 1, 1)
    };
    ((1..=12).contains(&month) && day >= 1 && day <= next_month - first).then(|| first + day - 1)
}

pub(crate) fn judge(
    path: &str,
    base: &[Entry],
    still_listed_by_landing: &BTreeSet<String>,
    today: i64,
    issue_is_open: &mut dyn FnMut(u64) -> Option<bool>,
) -> Quarantine {
    let mut quarantine = Quarantine::default();
    for entry in base {
        let Entry {
            test,
            issue,
            expires,
        } = entry;
        if !still_listed_by_landing.contains(test) {
            quarantine
                .left_out
                .push(format!("{test} leaves the quarantine with this landing"));
            continue;
        }
        let problem = match day_number(expires) {
            None => Some(format!(
                "{path}: {test} has expires {expires:?}; give a date as YYYY-MM-DD, at most {MAX_DAYS_AHEAD} days from today (UTC)"
            )),
            Some(last) if last < today => Some(format!(
                "{path}: the quarantine of {test} expired on {expires}. Fix the test (issue #{issue}) and remove its entry; a landing that removes it lands"
            )),
            Some(last) if last > today + MAX_DAYS_AHEAD => Some(format!(
                "{path}: {test} expires on {expires}, more than {MAX_DAYS_AHEAD} days from today (UTC); set an earlier date"
            )),
            Some(_) => match issue_is_open(*issue) {
                Some(true) => None,
                Some(false) => Some(format!(
                    "{path}: issue #{issue}, which quarantines {test}, is not open. Remove the entry, or reopen the issue if the test still fails"
                )),
                None => {
                    quarantine.left_out.push(format!(
                        "could not read whether issue #{issue} is open, so {test} is not quarantined in this run"
                    ));
                    continue;
                }
            },
        };
        match problem {
            Some(problem) => {
                quarantine.problems.push(problem);
            }
            None => {
                quarantine.excused.insert(test.clone(), entry.clone());
            }
        }
    }
    quarantine
}

fn file_at(root: &Path, revision: &str, path: &str) -> Result<Option<Vec<u8>>, crate::Error> {
    let spec = format!("{revision}:{path}");
    let (status, bytes) = crate::git::run_with_env(
        root,
        &["cat-file", "blob", &spec],
        &[],
        Instant::now() + GIT_BUDGET,
        FILE_BYTES_LIMIT,
    )?;
    Ok(status.success().then_some(bytes))
}

fn github_issue_is_open(root: &Path, issue: u64) -> Option<bool> {
    use crate::process::bounded::{self, BoundedOutput, Capture};
    let mut gh = std::process::Command::new("gh");
    gh.current_dir(root).args([
        "issue",
        "view",
        &issue.to_string(),
        "--json",
        "state",
        "--jq",
        ".state",
    ]);
    let BoundedOutput::Exited { status, stdout, .. } = bounded::run(
        &mut gh,
        Instant::now() + ISSUE_STATE_LIMIT,
        Capture::Complete(32),
        Capture::Prefix(0),
    )
    .ok()?
    else {
        return None;
    };
    match (status.success(), stdout.trim_ascii()) {
        (true, b"OPEN") => Some(true),
        (true, b"CLOSED") => Some(false),
        _ => None,
    }
}

fn today_utc() -> i64 {
    let seconds = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    i64::try_from(seconds / 86_400).unwrap_or(i64::MAX)
}

pub(crate) fn read(root: &Path, base: &str, candidate: &str) -> Result<Quarantine, crate::Error> {
    let config = super::gate::read(root, base, Instant::now() + GIT_BUDGET)?;
    let Some(path) = config.quarantine else {
        return Ok(Quarantine::default());
    };
    let Some(bytes) = file_at(root, base, &path)? else {
        return Ok(Quarantine::default());
    };
    let landings_copy = file_at(root, candidate, &path)?;
    let entries = match parse(&path, base, &bytes) {
        Ok(entries) => entries,
        Err(problem) if landings_copy.as_deref() == Some(bytes.as_slice()) => {
            return Ok(Quarantine {
                problems: vec![problem.to_string()],
                ..Quarantine::default()
            });
        }
        Err(_) => return Ok(Quarantine::default()),
    };
    let still_listed: BTreeSet<String> = landings_copy
        .and_then(|bytes| parse(&path, candidate, &bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.test)
        .collect();
    let mut asked = BTreeMap::new();
    let mut issue_is_open = |issue| {
        *asked
            .entry(issue)
            .or_insert_with(|| github_issue_is_open(root, issue))
    };
    Ok(judge(
        &path,
        &entries,
        &still_listed,
        today_utc(),
        &mut issue_is_open,
    ))
}

pub(crate) fn for_landing(
    root: &Path,
    merged: &crate::checks::integrate::Merged,
    failures: &Option<PathBuf>,
) -> Result<Quarantine, crate::Error> {
    match (failures, merged.inputs.first()) {
        (Some(_), Some(base)) => read(root, base, &merged.commit),
        _ => Ok(Quarantine::default()),
    }
}

pub(crate) fn refuse_before_the_gate(
    log_path: &Path,
    quarantine: &Quarantine,
) -> Result<(crate::checks::integrate::Ran, u64), crate::Error> {
    let mut log = crate::fs::local::private_file(log_path, true)?;
    log.set_len(0)?;
    writeln!(
        log,
        "langspan: the quarantine on the integration branch needs attention, so the gate did not run:"
    )?;
    for problem in &quarantine.problems {
        writeln!(log, "  {problem}")?;
    }
    Ok((crate::checks::integrate::Ran::Exited(1), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(test: &str, issue: u64, expires: &str) -> Entry {
        Entry {
            test: test.into(),
            issue,
            expires: expires.into(),
        }
    }

    #[test]
    fn dates_are_read_only_as_real_calendar_days() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(
            day_number("2028-02-29"),
            Some(day_number("2028-03-01").unwrap() - 1)
        );
        assert_eq!(
            day_number("2026-12-31"),
            Some(day_number("2027-01-01").unwrap() - 1)
        );
        for bad in [
            "2026-02-29",
            "2026-02-30",
            "2026-13-01",
            "2026-00-10",
            "2026-12-00",
            "26-12-18",
            "2026-12-18-1",
            "",
            "2026/12/18",
        ] {
            assert_eq!(day_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_an_unexpired_entry_with_an_open_issue_excuses_its_test() {
        let today = day_number("2026-12-04").unwrap();
        let base = [
            entry("t ok", 1, "2026-12-18"),
            entry("t today", 1, "2026-12-04"),
            entry("t expired", 1, "2026-12-03"),
            entry("t far", 1, "2026-12-19"),
            entry("t closed", 2, "2026-12-10"),
            entry("t unknown", 3, "2026-12-10"),
            entry("t bad date", 1, "next week"),
        ];
        let listed: BTreeSet<String> = base.iter().map(|e| e.test.clone()).collect();
        let mut open = |issue| match issue {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        };
        let q = judge("q.json", &base, &listed, today, &mut open);
        assert_eq!(
            q.excused.keys().collect::<Vec<_>>(),
            ["t ok", "t today"],
            "{q:?}"
        );
        assert_eq!(q.problems.len(), 4, "{q:?}");
        for (problem, says) in q.problems.iter().zip([
            "expired on 2026-12-03. Fix the test (issue #1)",
            "more than 14 days from today (UTC); set an earlier date",
            "issue #2, which quarantines t closed, is not open",
            "give a date as YYYY-MM-DD",
        ]) {
            assert!(problem.contains(says), "{problem}");
        }
        assert_eq!(q.left_out.len(), 1, "{q:?}");
        assert!(q.left_out[0].contains("issue #3"), "{q:?}");
    }

    #[test]
    fn removing_a_current_entry_stops_excusing_its_failure() {
        let today = day_number("2026-12-04").unwrap();
        let base = [entry("t removed", 7, "2026-12-18")];
        let q = judge("q", &base, &BTreeSet::new(), today, &mut |_| Some(true));
        assert!(q.excused.is_empty() && q.problems.is_empty(), "{q:?}");
    }

    #[test]
    fn a_landing_that_removes_a_stale_entry_is_not_failed_by_it() {
        let today = day_number("2026-12-04").unwrap();
        let base = [entry("t expired", 1, "2026-11-01")];
        let q = judge("q.json", &base, &BTreeSet::new(), today, &mut |_| {
            Some(true)
        });
        assert!(q.problems.is_empty() && q.excused.is_empty(), "{q:?}");
        assert!(q.left_out[0].contains("leaves the quarantine"), "{q:?}");
    }

    #[test]
    fn a_file_of_another_version_unknown_keys_or_too_many_tests_is_refused() {
        assert!(parse("q", "main", br#"{"version": 2, "tests": []}"#).is_err());
        assert!(parse("q", "main", br#"{"version": 1, "tests": [{"test": "t", "issue": 1, "expires": "2026-12-18", "why": "x"}]}"#).is_err());
        let many: Vec<String> = (0..=MAX_TESTS)
            .map(|n| format!(r#"{{"test": "t{n}", "issue": 1, "expires": "2026-12-18"}}"#))
            .collect();
        let text = format!(r#"{{"version": 1, "tests": [{}]}}"#, many.join(","));
        assert!(parse("q", "main", text.as_bytes()).is_err());
        assert_eq!(
            parse(
                "q",
                "main",
                br#"{"version": 1, "tests": [{"test": "t", "issue": 1, "expires": "2026-12-18"}]}"#
            )
            .unwrap(),
            [entry("t", 1, "2026-12-18")]
        );
    }

    #[test]
    fn a_quarantine_file_for_a_newer_build_says_so() {
        let path = ".langspan/quarantine.json";
        let error = parse(
            path,
            "main",
            br#"{"version": 1, "tests": [], "from_the_future": 1}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.starts_with(
                ".langspan/quarantine.json is not a valid quarantine file: unknown field `from_the_future`"
            ) && error.ends_with(
                "; if a newer LangSpan wrote it, upgrade, or change it at main"
            ),
            "{error}"
        );
        assert_eq!(
            parse(path, "main", br#"{"version": 2, "tests": []}"#)
                .unwrap_err()
                .to_string(),
            ".langspan/quarantine.json at main has version 2; this LangSpan reads version 1; if a newer LangSpan wrote it, upgrade, or change it at main"
        );
    }
}
