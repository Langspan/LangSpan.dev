//! `langspan promote` (issue #727): one rolling pull request from the
//! integration branch `.langspan/land.json` names to the remote's default
//! branch, opened or brought up to date, and with `--merge` merged once
//! every check GitHub reports on its head commit has passed.
//!
//! It lists what the integration branch has that neither the default branch
//! nor the head of the last merged promotion has. A squash merge leaves the
//! branch's older commits off the default branch for ever, so counting from
//! the default branch alone would list them again on every promotion.
//!
//! Nothing is pushed. The default branch changes only when GitHub merges
//! the pull request under the branch's own rules, and only at the head
//! commit whose checks passed (`gh pr merge --match-head-commit`), so a
//! landing that arrives meanwhile is never merged unchecked. GitHub is
//! reached through the person's own `gh`, which keeps every credential.

use super::gate;
use crate::{git, integrate, value::gh};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

/// Fetches, the default branch and every `gh` call together.
const BUDGET: Duration = Duration::from_secs(120);
/// One `gh` call.
const CALL: Duration = Duration::from_secs(20);
/// Commits read for the issues they fix, and listed in the body.
const MAX_READ: usize = 5000;
const MAX_LISTED: usize = 200;
const MAX_SUBJECT: usize = 150;
const MAX_FIXES: usize = 100;
/// The most recent pull requests merged into the default branch read for
/// the heads they took.
const MERGED_READ: &str = "100";

/// What `promote` found and did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Promotion {
    /// The integration branch and the default branch it is promoted into.
    pub onto: String,
    pub into: String,
    /// The integration branch's commit the listing is of.
    pub head: String,
    /// The head of the last merged promotion, when one is known here.
    pub since: Option<String>,
    /// Commits since then, merges left out, and the issues they fix.
    pub changes: usize,
    pub fixes: Vec<u64>,
    #[serde(flatten)]
    pub result: Promoted,
    /// The verdict recorded for `land` when the pull request is at `head`
    /// and a check on it failed or every one passed (issue #739); absent
    /// otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Line>,
}

/// What every check on the integration branch's head says, as recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Line {
    /// A check failed: `land` holds all but the commits with `fix_line`.
    Red { fix_line: String },
    /// Every check passed: a stopped line starts again.
    Green,
    /// The coordinator could not record it, so `land` doesn't know it.
    NotRecorded { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Promoted {
    /// The default branch has every change; no pull request is opened.
    NothingToPromote,
    /// `--dry-run`: what the pull request would say.
    DryRun {
        title: String,
        body: String,
    },
    Opened {
        url: String,
    },
    /// `changed` is false when its title and body already said this.
    Updated {
        url: String,
        changed: bool,
    },
    /// GitHub was asked to merge it at `head`; its rules decide when.
    MergeRequested {
        url: String,
        checks: usize,
    },
    /// `--merge`: not merged, because these checks have not passed.
    ChecksPending {
        url: String,
        checks: Vec<String>,
    },
    ChecksFailed {
        url: String,
        checks: Vec<String>,
    },
    /// `--merge`: GitHub's head for it is not `head` yet.
    HeadNotCurrent {
        url: String,
        pull_request_head: String,
    },
}

impl Promotion {
    pub fn exit_code(&self) -> u8 {
        match self.result {
            Promoted::ChecksFailed { .. } => 1,
            Promoted::ChecksPending { .. } | Promoted::HeadNotCurrent { .. } => 7,
            _ => 0,
        }
    }
}

/// One entry of GitHub's status check rollup: a check run or a status.
#[derive(Debug, Deserialize)]
struct Check {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    number: u64,
    url: String,
    title: String,
    body: String,
    head_ref_oid: String,
    #[serde(default)]
    status_check_rollup: Vec<Check>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Merged {
    head_ref_oid: String,
    merged_at: Option<String>,
}

/// Every check's verdict: the names not passed, and whether one failed.
/// A check passes only when it completed with success, skipped or neutral.
/// No check at all is not a pass.
fn not_passed(checks: &[Check]) -> (Vec<String>, bool) {
    let mut waiting = Vec::new();
    let mut failed = false;
    for check in checks {
        let name = check.name.clone().or(check.context.clone());
        let verdict = match (&check.state, &check.status, &check.conclusion) {
            (Some(state), _, _) => match state.as_str() {
                "SUCCESS" => None,
                "PENDING" | "EXPECTED" => Some(false),
                _ => Some(true),
            },
            (None, Some(status), _) if status != "COMPLETED" => Some(false),
            (None, _, Some(c)) if ["SUCCESS", "SKIPPED", "NEUTRAL"].contains(&c.as_str()) => None,
            _ => Some(true),
        };
        if let Some(failure) = verdict {
            failed |= failure;
            waiting.push(shown(&name.unwrap_or_else(|| "unnamed check".into())));
        }
    }
    if checks.is_empty() {
        waiting.push("no check has reported on it yet".into());
    }
    (waiting, failed)
}

/// Repository text made fit for one line: control characters replaced and
/// at most `MAX_SUBJECT` characters.
fn shown(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_SUBJECT)
        .collect();
    line.trim().to_owned()
}

/// The title and body for `changes` commits (`(short ID, message)`), of
/// `total`. Commit subjects are repository text: they are indented as a
/// code block, so none renders as markdown or mentions anyone.
fn text(
    onto: &str,
    into: &str,
    since: Option<&str>,
    changes: &[(String, String)],
    total: usize,
    fixes: &[u64],
) -> (String, String) {
    let title = format!("Landed on {onto}: {total} change(s)");
    let from = match since {
        Some(head) => format!(
            "the last promotion merged {}",
            head.get(..12).unwrap_or(head)
        ),
        None => format!("`{into}`"),
    };
    let mut body = format!(
        "What landed on `{onto}` since {from}, to merge into `{into}` ({total} commit(s)):\n\n"
    );
    for (commit, message) in changes.iter().take(MAX_LISTED) {
        body.push_str(&format!(
            "    {commit} {}\n",
            shown(message.lines().next().unwrap_or_default())
        ));
    }
    if total > MAX_LISTED {
        body.push_str(&format!("    and {} more\n", total - MAX_LISTED));
    }
    if !fixes.is_empty() {
        body.push('\n');
    }
    for issue in fixes {
        body.push_str(&format!("Fixes #{issue}\n"));
    }
    body.push_str("\nKept current by `langspan promote`; `promote --merge` merges it only once every check on its head commit has passed.\n");
    (title, body)
}

/// `gh` with `args`, its standard output, or what failed and what to do.
fn call(gh: &Path, args: &[&str], deadline: Instant) -> Result<Vec<u8>, crate::Error> {
    let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    match gh::run(gh, args, deadline.min(Instant::now() + CALL), true)? {
        (Some(0), out) => Ok(out),
        (code, _) => Err(format!(
            "gh {what} failed (exit {}); check that `gh auth status` passes and that this sign-in can write pull requests to the repository",
            code.map_or("none".into(), |c| c.to_string())
        )
        .into()),
    }
}

/// The heads of the merged pull requests that are in `head`'s history,
/// newest merge first: whatever branch carried one (the integration branch,
/// or a snapshot of it), its commits reached the default branch, even when
/// a squash merge left them off its history.
fn promoted(root: &Path, head: &str, mut merged: Vec<Merged>, deadline: Instant) -> Vec<String> {
    let oid = |text: &str| text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit());
    merged.sort_by(|a, b| b.merged_at.cmp(&a.merged_at));
    let ancestor = |commit: &str| {
        let args = ["merge-base", "--is-ancestor", commit, head];
        git::run_with_env(root, &args, &[], deadline, 64).is_ok_and(|(status, _)| status.success())
    };
    merged
        .into_iter()
        .map(|pr| pr.head_ref_oid)
        .filter(|commit| oid(commit) && ancestor(commit))
        .collect()
}

/// What `head` has that `main` and the `promoted` heads lack, merges left
/// out: how many commits, the newest `MAX_READ` as (short ID, message), and
/// the issues those messages fix.
#[allow(clippy::type_complexity)]
fn landed(
    root: &Path,
    head: &str,
    main: &str,
    promoted: &[String],
    deadline: Instant,
) -> Result<(usize, Vec<(String, String)>, Vec<u64>), crate::Error> {
    let mut range = vec![head.to_owned(), format!("^{main}")];
    range.extend(promoted.iter().map(|oid| format!("^{oid}")));
    let range: Vec<&str> = range.iter().map(String::as_str).collect();
    let count = ["rev-list", "--count", "--no-merges"];
    let count = [count.as_slice(), &range, &["--"]].concat();
    let total = String::from_utf8_lossy(&git::output(root, &count, deadline, 64)?)
        .trim()
        .parse()
        .map_err(|e| format!("git rev-list --count gave no count: {e}"))?;
    let limit = format!("-n{MAX_READ}");
    let format = ["log", "--no-merges", "-z", "--format=%h%x1f%B", &limit];
    let log = git::output(
        root,
        &[format.as_slice(), &range, &["--"]].concat(),
        deadline,
        16 << 20,
    )?;
    let changes: Vec<(String, String)> = String::from_utf8_lossy(&log)
        .split('\0')
        .filter_map(|entry| entry.trim_start_matches('\n').split_once('\x1f'))
        .map(|(commit, message)| (commit.to_owned(), message.to_owned()))
        .collect();
    let mut fixes = BTreeSet::new();
    for (_, message) in &changes {
        gate::fixed_issues(message, &mut fixes);
    }
    Ok((total, changes, fixes.into_iter().take(MAX_FIXES).collect()))
}

/// Open, update and with `merge` merge the promotion pull request of the
/// checkout at `root`; with `dry_run`, only say what it would contain. When
/// a check on its head failed, or every one passed, that verdict is recorded
/// with the coordinator at `state_dir` for `land`.
pub fn promote(
    state_dir: &Path,
    root: &Path,
    merge: bool,
    dry_run: bool,
) -> Result<Promotion, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    let config = gate::read(root, "HEAD", deadline)?;
    let (remote, onto) = (config.remote.as_str(), config.onto.as_str());
    let into = integrate::ship::default_branch(root, remote, deadline)?;
    if into == onto {
        return Err(format!(".langspan/land.json names {onto:?}, the default branch of {remote}, as the integration branch: there is nothing to promote").into());
    }
    let url_key = format!("remote.{remote}.url");
    let url = git::output(root, &["config", "--get", &url_key], deadline, 4096).unwrap_or_default();
    let repository = gh::repository(String::from_utf8_lossy(&url).trim()).ok_or_else(|| {
        format!("{remote} is not a github.com remote; promote opens its pull request on GitHub through gh")
    })?;
    let gh = gh::find(std::env::var_os("PATH").as_deref())
        .ok_or("promote needs the GitHub CLI, gh, on PATH and signed in (`gh auth login`); nothing was opened or merged")?;
    let head = integrate::remote_tip(root, remote, onto, deadline)?;
    let main = integrate::remote_tip(root, remote, &into, deadline)?;
    // Merged: every recent one into the default branch, from any branch.
    // Open: only the one from the integration branch.
    let list = |state: &str, fields: &str| {
        let mut args = vec!["pr", "list", "-R", &repository, "--base", &into];
        args.extend(["--state", state, "--json", fields]);
        match state {
            "merged" => args.extend(["-L", MERGED_READ]),
            _ => args.extend(["--head", onto, "-L", "1"]),
        }
        call(&gh, &args, deadline)
    };
    let merged: Vec<Merged> = serde_json::from_slice(&list("merged", "headRefOid,mergedAt")?)
        .map_err(|e| {
            format!("gh pr list gave an answer that is not a list of pull requests: {e}")
        })?;
    let promoted = promoted(root, &head, merged, deadline);
    let since = promoted.first().cloned();
    let (total, changes, fixes) = landed(root, &head, &main, &promoted, deadline)?;
    let done = |result| Promotion {
        onto: onto.to_owned(),
        into: into.clone(),
        head: head.clone(),
        since: since.clone(),
        changes: total,
        fixes: fixes.clone(),
        result,
        line: None,
    };
    if total == 0 {
        return Ok(done(Promoted::NothingToPromote));
    }
    let (title, body) = text(onto, &into, since.as_deref(), &changes, total, &fixes);
    if dry_run {
        return Ok(done(Promoted::DryRun { title, body }));
    }
    let open: Vec<Open> = serde_json::from_slice(&list(
        "open",
        "number,url,title,body,headRefOid,statusCheckRollup",
    )?)
    .map_err(|e| format!("gh pr list gave an answer that is not a list of pull requests: {e}"))?;
    let Some(open) = open.into_iter().next() else {
        let args = [
            "pr",
            "create",
            "-R",
            &repository,
            "--head",
            onto,
            "--base",
            &into,
            "--title",
            &title,
            "--body",
            &body,
        ];
        let url = String::from_utf8_lossy(&call(&gh, &args, deadline)?)
            .trim()
            .to_owned();
        return Ok(done(Promoted::Opened { url: shown(&url) }));
    };
    let url = shown(&open.url);
    let number = open.number.to_string();
    let changed = open.title != title || open.body.trim_end() != body.trim_end();
    if changed {
        let args = [
            "pr",
            "edit",
            &number,
            "-R",
            &repository,
            "--title",
            &title,
            "--body",
            &body,
        ];
        call(&gh, &args, deadline)?;
    }
    let verdict = not_passed(&open.status_check_rollup);
    let failed = verdict.1;
    let decided = open.head_ref_oid == head && (failed || verdict.0.is_empty());
    let line =
        decided.then(
            || match super::line::record(state_dir, root, &head, !failed, deadline) {
                Ok(()) if failed => Line::Red {
                    fix_line: super::line::fix_line(&head),
                },
                Ok(()) => Line::Green,
                Err(e) => Line::NotRecorded {
                    error: e.to_string(),
                },
            },
        );
    let done = |result| Promotion {
        line: line.clone(),
        ..done(result)
    };
    if !merge {
        return Ok(done(Promoted::Updated { url, changed }));
    }
    if open.head_ref_oid != head {
        let pull_request_head = shown(&open.head_ref_oid);
        return Ok(done(Promoted::HeadNotCurrent {
            url,
            pull_request_head,
        }));
    }
    let checks = open.status_check_rollup.len();
    match verdict {
        (names, true) => Ok(done(Promoted::ChecksFailed { url, checks: names })),
        (names, false) if !names.is_empty() => {
            Ok(done(Promoted::ChecksPending { url, checks: names }))
        }
        _ => {
            let args = [
                "pr",
                "merge",
                &number,
                "-R",
                &repository,
                "--squash",
                "--match-head-commit",
                &head,
            ];
            call(&gh, &args, deadline)?;
            Ok(done(Promoted::MergeRequested { url, checks }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checks(json: &str) -> Vec<Check> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn only_completed_passing_checks_pass_and_none_at_all_does_not() {
        let passed = r#"[{"name":"Linux","status":"COMPLETED","conclusion":"SUCCESS"},
            {"name":"Docs","status":"COMPLETED","conclusion":"SKIPPED"},
            {"context":"ci/legacy","state":"SUCCESS"}]"#;
        assert_eq!(not_passed(&checks(passed)), (Vec::new(), false));
        let running = r#"[{"name":"Linux","status":"IN_PROGRESS","conclusion":null},
            {"context":"ci/legacy","state":"PENDING"}]"#;
        assert_eq!(
            not_passed(&checks(running)),
            (vec!["Linux".into(), "ci/legacy".into()], false)
        );
        let failed = r#"[{"name":"Linux","status":"IN_PROGRESS"},{"name":"macOS","status":"COMPLETED","conclusion":"FAILURE"}]"#;
        assert_eq!(
            not_passed(&checks(failed)),
            (vec!["Linux".into(), "macOS".into()], true)
        );
        let errored = r#"[{"context":"ci/legacy","state":"ERROR"}]"#;
        assert!(not_passed(&checks(errored)).1);
        let (names, failed) = not_passed(&[]);
        assert_eq!(
            (names.len(), failed),
            (1, false),
            "no check is still waiting, never a pass"
        );
    }

    #[test]
    fn the_body_lists_subjects_as_code_and_each_fixed_issue_once() {
        let changes = vec![
            (
                "abc1234".into(),
                "feat: a @mention\u{7} and **bold**\n\nFixes #12".into(),
            ),
            ("def5678".into(), "fix: b\n\nPart of #9".into()),
        ];
        let (title, body) = text(
            "trunk",
            "main",
            Some("0123456789abcdef0123"),
            &changes,
            2,
            &[12],
        );
        assert_eq!(title, "Landed on trunk: 2 change(s)");
        assert!(
            body.contains("since the last promotion merged 0123456789ab"),
            "{body}"
        );
        let listed: Vec<&str> = body.lines().filter(|l| l.starts_with("    ")).collect();
        assert_eq!(
            listed,
            [
                "    abc1234 feat: a @mention  and **bold**",
                "    def5678 fix: b"
            ]
        );
        assert_eq!(body.matches("Fixes #").count(), 1);
        assert!(!body.contains("#9"), "Part of names no issue to close");
        let many: Vec<(String, String)> = (0..MAX_LISTED + 5)
            .map(|n| (format!("c{n}"), "s".into()))
            .collect();
        let (_, body) = text("trunk", "main", None, &many, many.len(), &[]);
        assert_eq!(
            body.lines().filter(|l| l.starts_with("    ")).count(),
            MAX_LISTED + 1
        );
        assert!(
            body.contains("    and 5 more") && body.contains("since `main`"),
            "{body}"
        );
    }
}
