use super::commit::workspace_at;
use super::commit_mine::MineReport;
use super::liveness::live_in;
use crate::ids::is_own;
use crate::protocol::Request;
use crate::shell::sender::{Sender, message};
use langspan_core::Outcome;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

pub(super) fn notify_writers(
    state_dir: &Path,
    root: &Path,
    head: &str,
    entries: &[crate::ownership::journal::Entry],
    report: &mut MineReport,
    sender: &Sender,
    deadline: Instant,
) {
    let writers: BTreeSet<_> = report
        .refused
        .iter()
        .flat_map(|r| r.sessions.iter().cloned())
        .collect();
    if writers.is_empty() {
        return;
    }
    let recipients = workspace_at(state_dir, root, deadline).and_then(|id| {
        let workspace = id.ok_or("checkout has no registered workspace")?;
        let asked = writers.iter().map(String::as_str);
        let live = live_in(state_dir, &workspace, asked, deadline)?;
        Ok((workspace, live))
    });
    for writer in &writers {
        let affected: Vec<_> = report
            .refused
            .iter_mut()
            .filter(|r| r.sessions.contains(writer))
            .collect();
        let outcome = match &recipients {
            Err(error) => format!("Could not queue a notice for {writer}: {error}."),
            Ok((workspace, live)) => {
                if let Some(to) = live.nearest(writer) {
                    let locations: Vec<_> = affected
                        .iter()
                        .map(|r| format!("{:?} ({})", r.path, r.lines))
                        .collect();
                    let paths: BTreeSet<_> = affected.iter().map(|r| r.path.as_str()).collect();
                    let latest = entries
                        .iter()
                        .filter(|e| paths.contains(e.path.as_str()))
                        .map(|e| e.at_ms)
                        .max()
                        .unwrap_or_default();
                    match queue_notice(
                        state_dir,
                        workspace,
                        &format!("{head}:{latest}"),
                        sender,
                        to,
                        &locations,
                        deadline,
                    ) {
                        Ok(()) => format!("LangSpan recorded a notice for {to}."),
                        Err(error) => format!("Could not queue a notice for {to}: {error}."),
                    }
                } else {
                    format!("{writer} has no live session here.")
                }
            }
        };
        for refusal in affected {
            refusal.reason.push_str(&format!(". {outcome} If you continue the work after that session ends, run `langspan adopt -- {writer}` and retry the commit."));
        }
    }
}

fn queue_notice(
    state_dir: &Path,
    workspace: &str,
    revision: &str,
    sender: &Sender,
    to: &str,
    locations: &[String],
    deadline: Instant,
) -> Result<(), crate::Error> {
    let (from, sender_source) = sender.named()?;
    let locations = locations.join(", ");
    let id = crate::ids::wire_id(
        "commit-overlap",
        &[workspace, revision, from, sender_source, to, &locations],
    );
    let recovery = format!(
        "If you continue the work after the writer ends, run `langspan adopt -- {from}` and retry the commit."
    );
    let prefix = format!("commit --mine left changes uncommitted in {locations}.");
    let available = langspan_core::MESSAGE_BYTES
        .checked_sub(recovery.len() + 1)
        .ok_or("session ID is too long for a commit notice")?;
    let prefix = crate::text::clean(&prefix, available);
    let text = format!("{prefix} {recovery}");
    let command = message(workspace, sender, to, text, Vec::new());
    let reply = crate::ipc::client::call_until(state_dir, &Request::new(id, command), deadline)?;
    match reply.outcome {
        Outcome::MessageSent { .. } => Ok(()),
        Outcome::Error { message, .. } => Err(message.into()),
        _ => Err("coordinator did not confirm the message".into()),
    }
}

/// Why a commit took nothing: the reason given for the most files.
struct Cause<'a> {
    reason: String,
    paths: BTreeSet<&'a str>,
}

impl<'a> Cause<'a> {
    fn of(report: &'a MineReport) -> Option<Self> {
        let mut by_reason: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
        for refusal in &report.refused {
            let reason = refusal.reason.split(". ").next().unwrap_or_default();
            let paths = by_reason.entry(reason.to_owned()).or_default();
            paths.insert(&refusal.path);
        }
        for revert in &report.reverts {
            let writer = &revert.session_id;
            let reason = format!("it removes lines {writer} added recently (re-read first)");
            let paths = by_reason.entry(reason).or_default();
            paths.insert(&revert.path);
        }
        if by_reason.is_empty() {
            let unowned = report.left.iter().filter(|left| left.sessions.is_empty());
            let paths: BTreeSet<&str> = unowned.map(|left| left.path.as_str()).collect();
            if !paths.is_empty() {
                let reason = "the lines are no session's, such as a command's output";
                by_reason.insert(reason.into(), paths);
            }
        }
        let largest = by_reason.into_iter().max_by_key(|(_, paths)| paths.len());
        largest.map(|(reason, paths)| Self { reason, paths })
    }

    fn text(&self, leftovers: &BTreeSet<&str>) -> String {
        const PATHS: usize = 100;
        const REASON: usize = 130;
        let quoted: Vec<String> = leftovers
            .iter()
            .map(|p| crate::hosts::vendor::quote(p))
            .collect();
        let mut paths = quoted.join(" ");
        if crate::text::clean(&paths, PATHS) != paths {
            paths = "PATH...".into();
        }
        format!(
            " {} file(s) left uncommitted, {} because {}. `langspan commit --shared -m MESSAGE {paths}` commits them.",
            leftovers.len(),
            self.paths.len(),
            crate::text::clean(&self.reason, REASON)
        )
    }
}

/// `commit --mine --handoff LEAD`: tell `to` what this session's commit
/// left uncommitted of its own work, and how to take it over once this
/// session ends, in one message. Returns the line to print.
pub fn hand_off(
    state_dir: &Path,
    root: &Path,
    report: &MineReport,
    (sender, to): (&Sender, &str),
    report_path: Option<&str>,
    deadline: Instant,
) -> Result<String, crate::Error> {
    let (me, _) = sender.named()?;
    let mine = super::status_mine::status_mine(state_dir, root, me)?;
    let mut leftovers: BTreeSet<&str> = report.refused.iter().map(|r| r.path.as_str()).collect();
    leftovers.extend(
        report
            .left
            .iter()
            .filter(|left| left.sessions.iter().any(|s| is_own(s, me) || is_own(me, s)))
            .map(|left| left.path.as_str()),
    );
    leftovers.extend(mine.files.iter().map(|file| file.path.as_str()));
    let done = match &report.commit {
        Some(commit) => format!("Done; committed {commit}."),
        None => "Done; this commit took nothing.".to_owned(),
    };
    let cause = match report.commit {
        None => Cause::of(report),
        Some(_) => None,
    };
    if let Some(cause) = &cause {
        leftovers.extend(&cause.paths);
    }
    let rest = if let Some(cause) = &cause {
        cause.text(&leftovers)
    } else if leftovers.is_empty() {
        " Nothing of mine is left uncommitted.".to_owned()
    } else {
        format!(
            " {}{} file(s) of mine left uncommitted: adopt them with `langspan adopt -- {me}` once this session ends.",
            if mine.truncated { "At least " } else { "" },
            leftovers.len()
        )
    };
    let report_part = report_path.map_or(String::new(), |path| format!(" Report: {path}"));
    let text = format!("{done}{rest}{report_part}");
    if text.len() > langspan_core::MESSAGE_BYTES {
        return Err(format!(
            "the handoff is {} bytes, over the {}-byte message limit; give a shorter --report path",
            text.len(),
            langspan_core::MESSAGE_BYTES
        )
        .into());
    }
    let workspace =
        workspace_at(state_dir, root, deadline)?.ok_or("checkout has no registered workspace")?;
    let paths: Vec<String> = leftovers.iter().take(8).map(|p| (*p).to_owned()).collect();
    let id = crate::ids::wire_id(
        "commit-handoff",
        &[
            &workspace,
            me,
            to,
            report.commit.as_deref().unwrap_or(""),
            &text,
        ],
    );
    let command = message(&workspace, sender, to, text, paths);
    let reply = crate::ipc::client::call_until(state_dir, &Request::new(id, command), deadline)?;
    match reply.outcome {
        Outcome::MessageSent { .. } => Ok(format!("Handed off to {to}.")),
        Outcome::Error { message, .. } => Err(message.into()),
        _ => Err("coordinator did not confirm the handoff".into()),
    }
}
