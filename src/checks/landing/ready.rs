//! `land --ready` (issue #1936): the commits other sessions handed off to
//! this one with `commit --mine --handoff`, landed together in one batch.
//!
//! A handoff is a message (`commit-handoff`) from the producing session to
//! the lead that names the commit it made. The coordinator keeps the latest
//! messages of each workspace with their recipients; a handoff there whose
//! commit the integration branch, as last fetched, has no copy of, and that
//! no landing already waits to land, is ready. Its text is the sender's
//! claim, not authentication: a ready commit still lands only through the
//! gate, like any named commit.
//!
//! Each producing session's ready commits are one landing, so a batch that
//! fails the gate is bisected between sessions. Every landing is recorded
//! for the batch, oldest first, before any of them waits for the push turn,
//! so the turn's holder gates them all in one run.

use super::gate::{self, GatedLanding};
use crate::shell::sender::Sender;
use std::{
    path::Path,
    time::{Duration, Instant},
};

const BUDGET: Duration = Duration::from_secs(120);
/// The `commit-handoff` message ID prefix `commit_notice::hand_off` gives.
const HANDOFF_ID: &str = "lsh1-commit-handoff-";
const DONE: &str = "Done; committed ";

/// A ready handoff: the commit's full ID, its short ID and the session that
/// made it.
type Handoff = (String, String, String);
/// One landing of the batch: its commits and how it ended.
type Ended = (Vec<String>, Result<GatedLanding, crate::Error>);

/// The commits handed off to `lead` in the workspace at `root` that are
/// ready to land, oldest first: `(full ID, short ID, producing session)`.
pub fn handed_off(state_dir: &Path, root: &Path, lead: &str) -> Result<Vec<Handoff>, crate::Error> {
    let deadline = Instant::now() + BUDGET;
    let state = crate::ipc::client::full_state(state_dir)?;
    let (root, workspace) = gate::registered(&state, root, deadline)?;
    let local = gate::read(&root, "HEAD", deadline)?;
    let tracking = format!("refs/remotes/{}/{}", local.remote, local.onto);
    let git = |args: &[&str]| -> Option<String> {
        let out = crate::git::output(&root, args, deadline, 1 << 20).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    };
    let Some(base) = git(&["rev-parse", "--verify", &tracking]) else {
        return Ok(Vec::new());
    };
    let queued: Vec<String> = gate::queued_to_land(state_dir, &root, deadline)
        .iter()
        .filter_map(|commit| git(&["rev-parse", "--verify", &format!("{commit}^{{commit}}")]))
        .collect();
    let history = state.message_history().get(&workspace);
    let mut ready: Vec<(u64, String, String, String)> = Vec::new();
    for message in history.into_iter().flatten().rev() {
        let to_lead = matches!(&message.to, langspan_core::Recipient::Session { session_id } if session_id == lead);
        let (Some(from), Some(named)) = (&message.from, handed_commit(&message.text)) else {
            continue;
        };
        if !to_lead || message.retracted || !message.message_id.starts_with(HANDOFF_ID) {
            continue;
        }
        let Some(full) = git(&["rev-parse", "--verify", &format!("{named}^{{commit}}")]) else {
            continue;
        };
        let unlanded = git(&["cherry", &base, &full])
            .is_some_and(|listed| listed.lines().any(|line| line == format!("+ {full}")));
        if !unlanded || queued.contains(&full) || ready.iter().any(|r| r.1 == full) {
            continue;
        }
        let Some(shown) = git(&["show", "-s", "--format=%ct %h", &full]) else {
            continue;
        };
        let (time, short) = shown.split_once(' ').unwrap_or(("0", &shown));
        let time = time.parse().unwrap_or(0);
        ready.push((time, full, short.to_owned(), from.clone()));
    }
    ready.sort_by_key(|r| r.0);
    Ok(ready
        .into_iter()
        .map(|(_, f, s, from)| (f, s, from))
        .collect())
}

/// The commit a handoff's text says its sender made.
fn handed_commit(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(DONE)?;
    let commit = rest.split('.').next()?;
    (!commit.is_empty() && commit.bytes().all(|b| b.is_ascii_hexdigit())).then_some(commit)
}

/// Land `ready` (from [`handed_off`]), then `own` by `lead` when it names
/// commits, in one batch: one landing per producing session, oldest first.
/// Returns each landing's commits and how it ended, in that order.
pub fn land_ready(
    state_dir: &Path,
    root: &Path,
    request_id: &str,
    (ready, own, lead): (&[Handoff], &[String], Option<&str>),
    wait_s: u64,
) -> Result<Vec<Ended>, crate::Error> {
    let mut landings: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for (commit, _, session) in ready {
        match landings
            .iter_mut()
            .find(|(s, _)| s.as_deref() == Some(session))
        {
            Some((_, commits)) => commits.push(commit.clone()),
            None => landings.push((Some(session.clone()), vec![commit.clone()])),
        }
    }
    if !own.is_empty() {
        landings.push((lead.map(str::to_owned), own.to_vec()));
    }
    let deadline = Instant::now() + BUDGET;
    let (state, _) = crate::ipc::client::status_from(state_dir, &["workspaces"])?;
    let (_, workspace) = gate::registered(&state, root, deadline)?;
    let mut keys = Vec::new();
    let mut after = 0;
    for (session, commits) in &landings {
        let key =
            super::batch::enqueue_after(state_dir, &workspace, session.as_deref(), commits, after)?;
        after = super::batch::queued_ms(state_dir, &workspace, &key).unwrap_or(after);
        keys.push(key);
    }
    let results = std::thread::scope(|scope| {
        let running: Vec<_> = landings
            .iter()
            .zip(&keys)
            .enumerate()
            .map(|(n, ((session, commits), key))| {
                let id = super::step_id(request_id, "ready", &[&n.to_string()]);
                let workspace = &workspace;
                scope.spawn(move || {
                    let landed = gate::land_commits(
                        state_dir,
                        root,
                        &id,
                        commits,
                        &Sender::recorded(session.clone(), "given"),
                        wait_s,
                    );
                    super::batch::leave(state_dir, workspace, key);
                    landed
                })
            })
            .collect();
        running
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("a landing of the batch stopped unexpectedly".into()))
            })
            .collect::<Vec<_>>()
    });
    Ok(landings
        .into_iter()
        .map(|(_, commits)| commits)
        .zip(results)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handoff_names_the_commit_its_sender_made() {
        assert_eq!(
            handed_commit("Done; committed 1a2b3c4. Nothing of mine is left uncommitted."),
            Some("1a2b3c4")
        );
        assert_eq!(handed_commit("Done; this commit took nothing."), None);
        assert_eq!(handed_commit("Done; committed --all. x"), None);
        assert_eq!(handed_commit("please land 1a2b3c4"), None);
    }
}
