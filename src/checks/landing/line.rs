//! Stop the line (issue #739, ADR 0054): while the integration branch is
//! red, `langspan land` holds every commit that doesn't declare it fixes
//! the failure.
//!
//! Red and green are what `langspan promote` last read from GitHub on the
//! integration branch's head: every check failed or passed there. It
//! records that verdict with the coordinator as the check
//! [`PROMOTION_CHECK`] on that commit, so the line is kept by the single
//! writer and shown wherever checks are. A landing reads the newest verdict
//! on the history of the branch it lands on, from any workspace of this
//! coordinator; one about another branch or repository is not on that
//! history. Red holds until a newer verdict passes. A commit lets itself
//! through by naming the red commit in a `Fixes-promotion:` line of its
//! message. Messages are repository text: only that line's hexadecimal
//! digits are read, and only to compare with the red commit's ID.

use super::{Landed, ask, fresh_id};
use langspan_core::{CheckResult, Command, PROMOTION_CHECK, RefusalKind, State};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The line a fix carries, with at least `MIN_PREFIX` digits of the red
/// commit's ID.
const TRAILER: &str = "Fixes-promotion";
const MIN_PREFIX: usize = 7;

/// The line that lets a commit fixing `red` land while the line is stopped.
pub(super) fn fix_line(red: &str) -> String {
    format!("{TRAILER}: {red}")
}
/// The largest commit message, or list of a commit's files, read.
const MESSAGE_LIMIT: usize = 64 * 1024;
/// Reading a held landing's files and reporting it; and the most files
/// reported, the coordinator's own bound.
const REPORT_BUDGET: Duration = Duration::from_secs(10);
const MAX_PATHS: usize = 64;

/// Record what `promote` read on the integration branch's `head`: every
/// check passed, or one failed.
pub(super) fn record(
    state_dir: &Path,
    root: &Path,
    head: &str,
    passed: bool,
    deadline: Instant,
) -> Result<(), crate::Error> {
    let (state, _) = crate::ipc::client::status_from(state_dir, &["workspaces"])?;
    let (_, workspace_id) = super::gate::registered(&state, root, deadline)?;
    let tree = crate::git::output(
        root,
        &["rev-parse", &format!("{head}^{{tree}}")],
        deadline,
        128,
    )?;
    let tree_oid = String::from_utf8_lossy(&tree).trim().to_owned();
    let result = match passed {
        true => CheckResult::Passed {},
        false => CheckResult::Failed { exit_code: 1 },
    };
    let command = Command::RecordCheck {
        workspace_id,
        name: PROMOTION_CHECK.into(),
        command: "langspan promote: every check GitHub reports on the head".into(),
        tree_oid,
        head_oid: Some(head.to_owned()),
        inputs: vec![head.to_owned()],
        result,
        duration_ms: 0,
        report: None,
        tests: None,
        rerun: None,
        writes_before: None,
        command_id: None,
        symbol_findings: None,
    };
    ask(
        state_dir,
        fresh_id("promote", "promotion", &[head]),
        command,
    )?;
    Ok(())
}

/// The commit at which the newest promotion verdict on `base`'s history
/// failed, if it did. Git failing to answer is an error, so a landing is
/// never let through because the question went unanswered.
pub(super) fn red(
    state: &State,
    root: &Path,
    base: &str,
    deadline: Instant,
) -> Result<Option<String>, crate::Error> {
    let mut newest = None;
    for record in state
        .checks()
        .values()
        .filter_map(|records| records.iter().find(|r| r.name == PROMOTION_CHECK))
    {
        let Some(head) = &record.head_oid else {
            continue;
        };
        let args = ["merge-base", "--is-ancestor", head, base];
        let (status, _) = crate::git::run_with_env(root, &args, &[], deadline, 64)?;
        let order = (record.generation, record.recorded_ms);
        if status.success() && newest.as_ref().is_none_or(|(at, _)| order > *at) {
            newest = Some((order, record));
        }
    }
    Ok(newest
        .filter(|(_, record)| matches!(record.result, CheckResult::Failed { .. }))
        .and_then(|(_, record)| record.head_oid.clone()))
}

/// Whether `message` has a `Fixes-promotion: COMMIT` line whose COMMIT is
/// at least `MIN_PREFIX` hexadecimal digits of `red`.
pub(super) fn declares_fix(message: &str, red: &str) -> bool {
    message.lines().any(|line| {
        let Some((key, value)) = line.split_once(':') else {
            return false;
        };
        let value = value.trim().to_ascii_lowercase();
        key.trim().eq_ignore_ascii_case(TRAILER)
            && (MIN_PREFIX..=40).contains(&value.len())
            && value.bytes().all(|b| b.is_ascii_hexdigit())
            && red.starts_with(&value)
    })
}

/// The hold on landing `commits` onto `base`, when the line is stopped and
/// one of them doesn't declare it fixes the failure.
pub(super) fn held(
    state: &State,
    root: &Path,
    base: &str,
    commits: &[String],
    deadline: Instant,
) -> Result<Option<Landed>, crate::Error> {
    let Some(red) = red(state, root, base, deadline)? else {
        return Ok(None);
    };
    let mut undeclared = Vec::new();
    for commit in commits {
        let args = ["log", "-1", "--format=%B", commit, "--"];
        let message = crate::git::output(root, &args, deadline, MESSAGE_LIMIT)?;
        if !declares_fix(&String::from_utf8_lossy(&message), &red) {
            undeclared.push(commit.clone());
        }
    }
    Ok((!undeclared.is_empty()).then(|| Landed::LineStopped {
        target_oid: base.to_owned(),
        fix_line: fix_line(&red),
        queued: false,
        red,
        undeclared,
    }))
}

/// The hold on landing `commits` now, read again from the coordinator on
/// the newest tip of `remote`'s `onto` that a landing here fetched (`base`
/// when none has), without fetching: a landing asks before each request for
/// the push turn, and the turn holder before each batch.
pub(super) fn held_now(
    state_dir: &Path,
    root: &Path,
    remote: &str,
    onto: &str,
    base: &str,
    commits: &[String],
) -> Result<Option<Landed>, crate::Error> {
    let deadline = Instant::now() + REPORT_BUDGET;
    let (state, _) = crate::ipc::client::status_from(state_dir, &["checks"])?;
    let fetched = format!("refs/langspan/land/{remote}/{onto}");
    let args = ["rev-parse", "--verify", "--quiet", &fetched];
    let tip = crate::git::output(root, &args, deadline, 128)
        .map(|tip| String::from_utf8_lossy(&tip).trim().to_owned())
        .ok()
        .filter(|tip| !tip.is_empty())
        .unwrap_or_else(|| base.to_owned());
    held(&state, root, &tip, commits, deadline)
}

/// Tell the coordinator `session`'s landing of `commits` was held, with the
/// files they change, so its lane in the Live view shows the hold. The hold
/// stands whatever this does; a failure is only logged.
pub(super) fn report(state_dir: &Path, root: &Path, session: &str, commits: &[String]) {
    let deadline = Instant::now() + REPORT_BUDGET;
    let mut paths = std::collections::BTreeSet::new();
    for commit in commits {
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "--name-only",
            "--no-commit-id",
            commit,
        ];
        if let Ok(names) = crate::git::output(root, &args, deadline, MESSAGE_LIMIT) {
            let names = String::from_utf8_lossy(&names);
            paths.extend(
                names
                    .split('\0')
                    .filter(|n| !n.is_empty())
                    .map(str::to_owned),
            );
        }
    }
    let command = Command::RecordRefusal {
        session_id: session.to_owned(),
        kind: RefusalKind::LandingHeld,
        paths: paths.into_iter().take(MAX_PATHS).collect(),
        peer_session_id: None,
        renamed: Vec::new(),
    };
    if let Err(error) = ask(
        state_dir,
        fresh_id("land", "line-stopped", &[session]),
        command,
    ) {
        let message = format!("could not record the held landing with the coordinator: {error}");
        eprintln!(
            "{}",
            serde_json::json!({"level": "warn", "message": message})
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fixes_promotion_line_naming_the_red_commit_declares_a_fix() {
        let red = "0123456789abcdef0123456789abcdef01234567";
        for message in [
            "fix: x\n\nFixes-promotion: 0123456",
            "fix: x\n\nfixes-promotion:0123456789ABCDEF\nFixes #3",
            &format!("fix: x\n\n  Fixes-promotion: {red}  "),
        ] {
            assert!(declares_fix(message, red), "{message}");
        }
        for message in [
            "fix: x",
            "fix: x\n\nFixes-promotion: 012345",
            "fix: x\n\nFixes-promotion: 1123456",
            "fix: x\n\nFixes-promotion: 0123456 and more",
            "fix: x\n\nRefs-promotion: 0123456",
            "fix: x Fixes-promotion 0123456",
            "fix: x\n\nFixes-promotion: g123456",
        ] {
            assert!(!declares_fix(message, red), "{message}");
        }
    }
}
