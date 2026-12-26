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
    let rest = if leftovers.is_empty() {
        " Nothing of mine is left uncommitted.".to_owned()
    } else {
        format!(
            " {}{} file(s) of mine left uncommitted: adopt them with `langspan adopt -- {me}` once this session ends.",
            if mine.truncated { "At least " } else { "" },
            leftovers.len()
        )
    };
    let report_part = report_path.map_or(String::new(), |path| format!(" Report: {path}"));
    let mut handoff = std::borrow::Cow::Borrowed(report);
    if report.commit.is_none() {
        for file in &mine.files {
            if !report
                .refused
                .iter()
                .any(|r| r.path == file.path && r.sessions.is_empty())
            {
                continue;
            }
            let writers: BTreeSet<_> = file.hunks.iter().flat_map(|h| &h.sessions).collect();
            if !writers.is_empty()
                && !report
                    .left
                    .iter()
                    .any(|l| l.path == file.path && !l.sessions.is_empty())
            {
                handoff.to_mut().left.push(super::commit_mine::Left {
                    path: file.path.clone(),
                    sessions: writers.into_iter().cloned().collect(),
                });
            }
        }
    }
    let text = handoff_text(&handoff, to, &format!("{rest}{report_part}"))?;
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

fn handoff_text(report: &MineReport, to: &str, rest: &str) -> Result<String, crate::Error> {
    let limit = langspan_core::MESSAGE_BYTES;
    let text = match &report.commit {
        Some(commit) => format!("Done; committed {commit}.{rest}"),
        None => {
            let nothing = |why: &str| format!("Done; this commit took nothing{why}.{rest}");
            let whys = why_nothing(report, to);
            let mut texts = whys.iter().map(|why| nothing(why));
            texts
                .find(|text| text.len() <= limit)
                .unwrap_or_else(|| nothing(""))
        }
    };
    if text.len() > limit {
        return Err(format!(
            "the handoff is {} bytes, over the {limit}-byte message limit; give a shorter --report path",
            text.len()
        )
        .into());
    }
    Ok(text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    NotApart,
    Running,
    Others,
    Unclear,
    Own,
    Nobodys,
}

fn other(me: &str, session: &str) -> bool {
    !is_own(session, me) && !is_own(me, session)
}

fn largest_group(report: &MineReport) -> Option<(Why, BTreeSet<&str>)> {
    let refused = report.refused.iter().map(|refusal| {
        let why = match refusal.sessions.is_empty() {
            true => Why::Unclear,
            false => Why::NotApart,
        };
        (refusal.path.as_str(), why)
    });
    let running = report.running.keys();
    let running = running.map(|path| (path.as_str(), Why::Running));
    let left = report.left.iter().map(|left| {
        let why = match left.sessions.as_slice() {
            [] => Why::Nobodys,
            sessions if sessions.iter().any(|s| other(&report.session_id, s)) => Why::Others,
            _ => Why::Own,
        };
        (left.path.as_str(), why)
    });
    let mut files: BTreeMap<&str, Why> = BTreeMap::new();
    for (path, why) in refused.chain(running).chain(left) {
        let first = files.entry(path).or_insert(why);
        *first = why.min(*first);
    }
    let mut groups: BTreeMap<Why, BTreeSet<&str>> = BTreeMap::new();
    for (path, why) in files {
        groups.entry(why).or_default().insert(path);
    }
    let groups = groups.into_iter().rev();
    groups.max_by_key(|(_, paths)| paths.len())
}

fn why_nothing(report: &MineReport, to: &str) -> Vec<String> {
    if !report.reverts.is_empty() {
        let held: BTreeSet<_> = report.reverts.iter().map(|r| &r.path).collect();
        let why = format!(
            ": it was held once, as it removes lines another live session added to {} file(s)",
            held.len()
        );
        let help = "If that is meant, this session can run the same `langspan commit --mine` again";
        return vec![format!("{why}. {help}"), why];
    }
    let Some((why, paths)) = largest_group(report) else {
        return vec![": no file here has an uncommitted change".into()];
    };
    let count = paths.len();
    let (reason, helps) = match why {
        Why::NotApart => (
            format!(
                "{count} file(s) hold another session's changes that LangSpan could not set apart"
            ),
            naming("--shared", &paths, "takes them whole"),
        ),
        Why::Unclear => (
            format!("LangSpan could not tell whose changes {count} file(s) hold"),
            naming("--shared", &paths, "takes them whole"),
        ),
        Why::Running => (
            format!("a subagent that may still run changed {count} file(s)"),
            vec!["Once it ends, this session can run `langspan commit --mine` again".into()],
        ),
        Why::Others => (
            format!("{count} file(s) hold other sessions' changes"),
            vec![take_over(report, to, &paths)],
        ),
        Why::Own => (
            format!("{count} file(s) hold this session's changes"),
            vec![],
        ),
        Why::Nobodys => (
            format!("no session is known to have written {count} file(s)"),
            naming("--mine", &paths, "takes them"),
        ),
    };
    let mut whys: Vec<_> = helps
        .iter()
        .map(|help| format!(": {reason}. {help}"))
        .collect();
    whys.push(format!(": {reason}"));
    whys
}

fn naming(how: &str, paths: &BTreeSet<&str>, then: &str) -> Vec<String> {
    let is_plain = |path: &&str| {
        let safe = |b: u8| b.is_ascii_alphanumeric() || b"._-/".contains(&b);
        !path.starts_with('-') && path.bytes().all(safe)
    };
    let exact = paths.iter().all(is_plain);
    let exact = exact.then(|| Vec::from_iter(paths.iter().copied()).join(" "));
    let files = exact.into_iter().chain(["PATH...".to_owned()]);
    let when = if how == "--shared" {
        "Once no other session is working on these files, "
    } else {
        ""
    };
    files
        .map(|files| format!("{when}`langspan commit {how} -m MESSAGE {files}` {then}"))
        .collect()
}

fn take_over(report: &MineReport, to: &str, paths: &BTreeSet<&str>) -> String {
    let mut writers: BTreeMap<&str, usize> = BTreeMap::new();
    let theirs = report
        .left
        .iter()
        .filter(|left| paths.contains(left.path.as_str()));
    for session in theirs
        .flat_map(|left| &left.sessions)
        .filter(|s| other(&report.session_id, s))
    {
        *writers.entry(session).or_default() += 1;
    }
    let most = writers.into_iter().max_by_key(|(_, files)| *files);
    let (writer, files) = most.unwrap_or_default();
    if is_own(to, writer) {
        return format!("`langspan commit --mine -m MESSAGE` takes yours, in {files} of them");
    }
    format!(
        "Once that session ends, `langspan adopt -- {writer}` takes over its lines in {files} of them"
    )
}

#[cfg(test)]
#[path = "commit_notice/tests.rs"]
mod tests;
