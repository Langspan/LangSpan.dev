//! `langspan git-trouble` (issue #83,
//! [ADR 0019](../docs/adr/0019-person-facing-surfaces-and-usage-accounting.md)):
//! a before-and-after baseline of Git trouble, computed on this machine.
//!
//! The history counts come from `git --no-optional-locks log` of the
//! checkout's `HEAD`, one ISO week (Monday to Sunday, UTC, by committer
//! date) at a time, newest first: per week, the commits, the commits whose
//! subject starts with `Revert `, and the merge commits whose subject says
//! "conflict". The runs share one deadline (`LOG_TIMEOUT`) and one budget of
//! `MAX_COMMITS`, so a slow or huge history gives the newest weeks with
//! `timed_out` or `truncated` set, never a wait without a bound. Git reads
//! only the local repository: no remote is contacted. The live counts are
//! the coordinator's `git_trouble_observed` events. Nothing is sent
//! anywhere, and no subject is kept past its week's count.

use langspan_core::{Command, LiveTrouble, Outcome};
use serde::Serialize;
use std::{
    path::Path,
    time::{Duration, Instant},
};

use crate::git::GitError;
use crate::protocol::Request;

pub const DEFAULT_WEEKS: u32 = 26;
pub const MAX_WEEKS: u32 = 104;
/// The most commits read; past it, `truncated`.
pub const MAX_COMMITS: usize = 20_000;
/// How long all the weeks' `git log` runs may take together.
pub const LOG_TIMEOUT: Duration = Duration::from_secs(10);
/// One week's log output, at most.
const WEEK_LOG_BYTES: usize = 32 * 1024 * 1024;
const DAY_S: i64 = 86_400;
const WEEK_S: i64 = 7 * DAY_S;

/// One ISO week's counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Week {
    /// `2027-W10`.
    pub week: String,
    pub commits: u64,
    pub reverts: u64,
    pub conflict_merges: u64,
}

/// What the history counts may leave out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Coverage {
    /// More than `MAX_COMMITS` commits: the oldest weeks are partial or
    /// missing.
    pub truncated: bool,
    /// `git log` did not finish within `LOG_TIMEOUT`: the oldest weeks are
    /// missing.
    pub timed_out: bool,
}

/// `langspan git-trouble`'s answer, as `--json` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Baseline {
    /// Oldest first.
    pub weeks: Vec<Week>,
    pub live: LiveTrouble,
    pub coverage: Coverage,
}

/// The Unix second at which the ISO week holding `at_s` starts: its Monday,
/// 00:00 UTC.
pub fn week_start(at_s: i64) -> i64 {
    let days = at_s.div_euclid(DAY_S);
    // 1970-01-01 was a Thursday: Monday is 3 days before it.
    (days - (days + 3).rem_euclid(7)) * DAY_S
}

/// The ISO week starting at `monday_s`, as `YYYY-Www`: the year of its
/// Thursday, and that Thursday's week of that year.
pub fn week_label(monday_s: i64) -> String {
    let thursday = monday_s.div_euclid(DAY_S) + 3;
    let year = civil_year(thursday);
    let week = (thursday - days_from_civil(year, 1, 1)) / 7 + 1;
    format!("{year}-W{week:02}")
}

/// The days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year of the day `days` since 1970-01-01 (`civil_from_days`).
fn civil_year(days: i64) -> i64 {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    year_of_era + era * 400 + i64::from(month_index >= 10)
}

/// Count one week's log lines, each `PARENTS<TAB>SUBJECT`.
fn count_week(week: String, lines: &[&str]) -> Week {
    let mut counted = Week {
        week,
        ..Week::default()
    };
    for line in lines {
        let (parents, subject) = line.split_once('\t').unwrap_or((line, ""));
        counted.commits += 1;
        if subject.starts_with("Revert ") {
            counted.reverts += 1;
        }
        if parents.split_whitespace().count() >= 2 && subject.to_lowercase().contains("conflict") {
            counted.conflict_merges += 1;
        }
    }
    counted
}

/// The `weeks` ISO weeks up to the one holding `now_s`, read from `root`'s
/// history by `deadline`, oldest first.
pub fn history(
    root: &Path,
    weeks: u32,
    now_s: i64,
    deadline: Instant,
) -> Result<(Vec<Week>, Coverage), crate::Error> {
    let mut found = Vec::new();
    let mut coverage = Coverage::default();
    let mut left = MAX_COMMITS;
    let this_week = week_start(now_s);
    for back in 0..i64::from(weeks) {
        let start = this_week - back * WEEK_S;
        let since = format!("--since=@{start}");
        let until = format!("--until=@{}", start + WEEK_S - 1);
        let most = format!("-n{}", left + 1);
        let args = [
            "-c",
            "log.showSignature=false",
            "log",
            "--no-color",
            "--format=%P%x09%s",
            &since,
            &until,
            &most,
        ];
        let bytes = match crate::git::output(root, &args, deadline, WEEK_LOG_BYTES) {
            Ok(bytes) => bytes,
            Err(GitError::TimedOut) => {
                coverage.timed_out = true;
                break;
            }
            Err(error) => {
                return Err(format!(
                    "`git log` in {} failed: {error}; run it in a checkout with at least one commit",
                    root.display()
                )
                .into());
            }
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<&str> = text.lines().collect();
        if lines.len() > left {
            lines.truncate(left);
            coverage.truncated = true;
        }
        left -= lines.len();
        found.push(count_week(week_label(start), &lines));
        if coverage.truncated {
            break;
        }
    }
    found.reverse();
    Ok((found, coverage))
}

/// The coordinator's live counts for `workspace`. An unreachable
/// coordinator is an error: no figure is made up instead.
pub fn ask_live(state_dir: &Path, workspace: &str) -> Result<LiveTrouble, crate::Error> {
    let request = Request::new(
        "read",
        Command::GitTrouble {
            workspace_id: workspace.into(),
        },
    );
    match crate::client::call(state_dir, &request)?.outcome {
        Outcome::GitTrouble { live } => Ok(live),
        Outcome::Error { code, message } => Err(format!("{code}: {message}").into()),
        _ => Err(
            "the coordinator answered with something other than Git trouble; restart the daemon after upgrading LangSpan"
                .into(),
        ),
    }
}

/// The line of live counts: `Seen in agents' shells since 2027-03-01: 3
/// conflicts, 1 rejected push, 1 revert`.
pub fn live_line(live: &LiveTrouble) -> String {
    let plural = |count: u64, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    let since = live
        .since_ms
        .and_then(|ms| i64::try_from(ms / 1000).ok())
        .map(|s| format!(" since {}", day(s)))
        .unwrap_or_default();
    let older = if live.older_unread {
        " (the newest 100,000 only)"
    } else {
        ""
    };
    format!(
        "Seen in agents' shells{since}: {}, {}, {}{older}",
        plural(live.conflicts, "conflict", "conflicts"),
        plural(live.rejected_pushes, "rejected push", "rejected pushes"),
        plural(live.reverts, "revert", "reverts"),
    )
}

/// `2027-03-01`, the UTC day of `at_s`.
fn day(at_s: i64) -> String {
    let days = at_s.div_euclid(DAY_S);
    let year = civil_year(days);
    let mut month = 1;
    while month < 12 && days_from_civil(year, month + 1, 1) <= days {
        month += 1;
    }
    let date = days - days_from_civil(year, month, 1) + 1;
    format!("{year}-{month:02}-{date:02}")
}

/// The text `langspan git-trouble` prints.
pub fn text(baseline: &Baseline) -> String {
    let mut out = String::from("week      commits  reverts  conflict_merges\n");
    for week in &baseline.weeks {
        out += &format!(
            "{:<9} {:<8} {:<8} {}\n",
            week.week, week.commits, week.reverts, week.conflict_merges
        );
    }
    if baseline.coverage.truncated {
        out += &format!(
            "Only the newest {MAX_COMMITS} commits were read: the oldest week shown is partial.\n"
        );
    }
    if baseline.coverage.timed_out {
        out += &format!(
            "`git log` did not finish within {} s: older weeks are missing.\n",
            LOG_TIMEOUT.as_secs()
        );
    }
    out += &live_line(&baseline.live);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2027-03-01 00:00 UTC, a Monday.
    const MONDAY_2027_03_01: i64 = 1_803_859_200;

    #[test]
    fn weeks_are_iso_weeks_of_the_utc_day() {
        assert_eq!(
            week_start(MONDAY_2027_03_01 + 3 * DAY_S + 5),
            MONDAY_2027_03_01
        );
        assert_eq!(
            week_start(MONDAY_2027_03_01 - 1),
            MONDAY_2027_03_01 - WEEK_S
        );
        assert_eq!(week_label(MONDAY_2027_03_01), "2027-W09");
        // 2021-01-03 is a Sunday of 2020's week 53; 2024-12-30 starts 2025-W01.
        assert_eq!(week_label(week_start(1_609_632_000)), "2020-W53");
        assert_eq!(week_label(week_start(1_735_516_800)), "2025-W01");
        assert_eq!(week_label(week_start(0)), "1970-W01");
        assert_eq!(day(MONDAY_2027_03_01), "2027-03-01");
        assert_eq!(day(1_735_516_800), "2024-12-30");
        assert_eq!(day(951_782_400), "2000-02-29");
    }

    #[test]
    fn a_week_counts_commits_reverts_and_merges_that_name_a_conflict() {
        let lines = [
            "aaa\tAdd the parser",
            "bbb\tRevert \"Add the parser\"",
            "ccc ddd\tMerge branch 'topic' (resolve conflicts)",
            "ccc ddd\tMerge branch 'other'",
            "eee\tFix the conflict check",
            "\tInitial commit",
        ];
        let week = count_week("2027-W09".into(), &lines);
        assert_eq!(
            week,
            Week {
                week: "2027-W09".into(),
                commits: 6,
                reverts: 1,
                conflict_merges: 1,
            }
        );
    }

    #[test]
    fn the_live_line_counts_each_kind_and_names_its_first_day() {
        let live = LiveTrouble {
            conflicts: 3,
            rejected_pushes: 1,
            reverts: 0,
            since_ms: Some(MONDAY_2027_03_01 as u64 * 1000),
            older_unread: false,
        };
        assert_eq!(
            live_line(&live),
            "Seen in agents' shells since 2027-03-01: 3 conflicts, 1 rejected push, 0 reverts"
        );
        assert_eq!(
            live_line(&LiveTrouble::default()),
            "Seen in agents' shells: 0 conflicts, 0 rejected pushes, 0 reverts"
        );
    }
}
