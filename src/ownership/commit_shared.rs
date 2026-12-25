//! `commit --shared PATH...`: the named files committed whole, as they are
//! on disk, other sessions' uncommitted lines in them included. Each of
//! those sessions is credited in a trailer and told; the repository's
//! declared gate runs on exactly the commit before the branch moves to it.

use super::attribution::{Owner, Reading, file_owners, lines_of};
use super::commit::workspace_at;
use super::commit_diff::FileDiff;
use super::commit_mine::{
    Attempt, Choice, changed_files, checkout_paths, commit_on, named_paths, no_operation_under_way,
    step_budget,
};
use super::liveness::live_in;
use super::status_mine::current_head;
use crate::ids::is_own;
use crate::ownership::journal::{self, Entry};
use crate::protocol::Request;
use langspan_core::{Command, Outcome};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// How the repository's declared gate ended on the commit, with its log.
pub enum GateRun {
    NotDeclared,
    NotAgreed,
    Passed(PathBuf),
    Failed(PathBuf),
    /// It ran out of time, or could not be waited for.
    Unfinished(PathBuf),
}

/// Runs the gate the workspace declares at `base` on `commit`, whose tree
/// is `tree`: `[checkout, base, commit, tree]`, the checkout's
/// top directory first.
type Gate<'a> = &'a mut dyn FnMut([&str; 4]) -> Result<GateRun, crate::Error>;
type Agrees<'a> = &'a dyn Fn(&Path, &str) -> bool;

/// The trailer naming each other session whose lines a shared commit took.
pub const TRAILER: &str = "LangSpan-Co-author";

/// Another session's uncommitted lines the commit took.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CoAuthor {
    pub session_id: String,
    /// `path (lines)` for each of its hunks.
    pub hunks: Vec<String>,
}

/// A named file another session is writing right now.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Held {
    pub path: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharedReport {
    /// `committed`, `held` (a named file is being written) or `gate_failed`.
    pub result: &'static str,
    pub session_id: String,
    pub commit: Option<String>,
    pub paths: Vec<String>,
    pub co_authors: Vec<CoAuthor>,
    pub held: Vec<Held>,
    /// `passed`, `not_declared`, `not_agreed`, `failed` or `unfinished`, when it ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_log: Option<String>,
    /// What became of the notice to each co-author.
    pub notices: Vec<String>,
}

impl SharedReport {
    pub fn exit_code(&self) -> u8 {
        if self.result == "committed" { 0 } else { 1 }
    }

    pub fn text(&self) -> String {
        let mut lines = Vec::new();
        match self.result {
            "committed" => lines.push(format!(
                "Committed {} as {}: {}.",
                plural(self.paths.len()),
                self.commit.as_deref().unwrap_or("?"),
                self.paths.join(", ")
            )),
            "held" => {
                lines.push("Nothing was committed: another session is writing a named file now. Run it again once the write ends, or add --wait-s SECONDS.".into());
                lines.extend(
                    self.held
                        .iter()
                        .map(|held| format!("  {} ({})", held.path, held.session_id)),
                );
            }
            _ => lines.push(format!(
                "Nothing was committed: the gate {} on exactly this commit. Its log: {}",
                if self.gate == Some("failed") {
                    "failed"
                } else {
                    "did not finish"
                },
                self.gate_log.as_deref().unwrap_or("unavailable")
            )),
        }
        if !self.co_authors.is_empty() {
            lines.push(if self.result == "committed" {
                "It took other sessions' uncommitted lines, credited in its trailers:".into()
            } else {
                "It would have taken other sessions' uncommitted lines:".into()
            });
            for author in &self.co_authors {
                lines.push(format!(
                    "  {}: {}",
                    author.session_id,
                    author.hunks.join(", ")
                ));
            }
        }
        match self.gate {
            Some("passed") => lines.push(format!(
                "The declared gate passed on exactly this commit (log: {}).",
                self.gate_log.as_deref().unwrap_or("unavailable")
            )),
            Some("not_declared") => lines.push(
                "No gate is declared (.langspan/land.json); only the repository's commit hooks ran."
                    .into(),
            ),
            Some("not_agreed") => lines.push(
                "The check in .langspan/land.json did not run: the person has not agreed to it. `langspan line on`, in a terminal of their own, asks them. It cannot in a repository without a remote; there, run the check in a Git pre-commit hook."
                    .into(),
            ),
            _ => {}
        }
        lines.extend(self.notices.iter().cloned());
        lines.join("\n")
    }
}

fn plural(count: usize) -> String {
    if count == 1 {
        "1 file".into()
    } else {
        format!("{count} files")
    }
}

/// Commit the files `names` whole as they are on disk, for `sender`,
/// once no other session is writing one of them (waiting up to `wait`), and
/// only if `gate` passes on exactly the commit.
pub fn commit_shared(
    state_dir: &Path,
    root: &Path,
    sender: &crate::shell::sender::Sender,
    (message, names): (&str, &[String]),
    wait: Duration,
    (agrees, run_gate): (Agrees<'_>, Gate<'_>),
) -> Result<SharedReport, crate::Error> {
    let (session_id, _) = sender.named()?;
    if message.trim().is_empty() {
        return Err("a commit message is required (-m MESSAGE)".into());
    }
    if names.is_empty() {
        return Err("name the files to commit: langspan commit --shared -m MESSAGE PATH...".into());
    }
    let fresh = || Instant::now() + step_budget();
    let deadline = fresh();
    let (top, git_dir) = checkout_paths(root, deadline)?;
    super::own_folder::not_in_the_persons(state_dir, &top, session_id)?;
    let named = named_paths(root, &top, names)?;
    no_operation_under_way(&git_dir)?;
    let workspace = workspace_at(state_dir, &top, deadline)?
        .ok_or("this checkout has no registered LangSpan workspace")?;
    let mut report = SharedReport {
        result: "held",
        session_id: session_id.into(),
        commit: None,
        paths: named.iter().cloned().collect(),
        co_authors: Vec::new(),
        held: Vec::new(),
        gate: None,
        gate_log: None,
        notices: Vec::new(),
    };
    let until = Instant::now() + wait;
    loop {
        report.held = writing(state_dir, session_id, &named, fresh())?;
        if report.held.is_empty() {
            break;
        }
        let now = Instant::now();
        if now >= until {
            return Ok(report);
        }
        crate::process::bounded::wait_for_deadline((now + Duration::from_millis(500)).min(until));
    }
    let mut head = current_head(&top, fresh())
        .map_err(|_| "this repository has no commit yet; make the first commit directly")?;
    let mut moved = false;
    let mut rewritten = false;
    loop {
        let deadline = fresh();
        let entries = journal::entries_and_unread(state_dir, &top).0;
        let mut files = changed_files(&top, &head, &named, deadline)?;
        report.co_authors = credit(session_id, &top, &mut files, &entries, &head, deadline);
        let message = with_trailers(message, &report.co_authors);
        let staged: Vec<_> = files
            .into_iter()
            .map(|mut file| {
                file.whole = true;
                (file, Choice::Whole)
            })
            .collect();
        let base = head.clone();
        let checkout = top.to_string_lossy();
        let gated = agrees(&top, &head);
        let mut gate = |commit: &str, tree: &str| -> Result<(), crate::Error> {
            let verdict = run_gate([&checkout, &base, commit, tree])
                .map_err(|e| format!("the declared gate could not run: {e}"))?;
            let (name, log) = match verdict {
                GateRun::NotDeclared => ("not_declared", None),
                GateRun::NotAgreed => ("not_agreed", None),
                GateRun::Passed(log) => ("passed", Some(log)),
                GateRun::Failed(log) => ("failed", Some(log)),
                GateRun::Unfinished(log) => ("unfinished", Some(log)),
            };
            if gated && matches!(name, "not_declared" | "not_agreed") {
                return Err("the commit hooks were told that the declared check runs, and meanwhile the person's yes to it ended; nothing was committed. Commit again".into());
            }
            report.gate = Some(name);
            report.gate_log = log.map(|log| log.display().to_string());
            match name {
                "failed" | "unfinished" => Err(GATE_REFUSED.into()),
                _ => Ok(()),
            }
        };
        let made = commit_on(
            &top,
            &git_dir,
            &head,
            &staged,
            (
                &message,
                &super::commit_mine::shared_reflog(session_id),
                gated,
            ),
            deadline,
            &mut gate,
        );
        match made {
            Ok(commit) => {
                finish(state_dir, &top, &mut report, &commit, &entries, fresh());
                tell(state_dir, &workspace, &mut report, sender, fresh());
                return Ok(report);
            }
            Err(Attempt::Failed(why)) if why == GATE_REFUSED => {
                report.result = "gate_failed";
                return Ok(report);
            }
            Err(Attempt::Moved) if !moved => {
                moved = true;
                head = current_head(&top, fresh())?;
                report.held = writing(state_dir, session_id, &named, fresh())?;
                if !report.held.is_empty() {
                    return Ok(report);
                }
            }
            Err(Attempt::Moved) => {
                return Err("HEAD moved twice while the commit was being made; nothing was committed. Run the command again.".into());
            }
            Err(Attempt::WrittenAfterItWasJudged(_)) if !rewritten => rewritten = true,
            Err(Attempt::WrittenAfterItWasJudged(path)) => {
                return Err(super::commit_mine::written_again(&path).into());
            }
            Err(Attempt::Failed(why)) => {
                return Err(
                    format!("{why}; nothing was committed, and the index is as it was").into(),
                );
            }
            Err(Attempt::Uncertain(why)) => {
                return Err(format!("{why}. Inspect `git reflog` before committing again.").into());
            }
        }
    }
}

const GATE_REFUSED: &str = "the declared gate refused the commit";

/// The named files other sessions are writing now: the holders an
/// admission of them would meet.
fn writing(
    state_dir: &Path,
    me: &str,
    named: &BTreeSet<String>,
    deadline: Instant,
) -> Result<Vec<Held>, crate::Error> {
    let command = Command::Holders {
        session_id: me.into(),
        paths: named.iter().cloned().collect(),
        base: Vec::new(),
        regions: Vec::new(),
    };
    let reply = crate::ipc::client::call_until(state_dir, &Request::new("read", command), deadline)
        .map_err(|e| format!("coordinator: {e}"))?;
    let Outcome::Holders { holders } = reply.outcome else {
        return Err(format!("coordinator answered {:?}", reply.outcome).into());
    };
    let held: BTreeSet<(String, String)> = holders
        .into_iter()
        .flat_map(|holder| {
            holder
                .paths
                .into_iter()
                .filter(|path| named.contains(path))
                .map(move |path| (path, holder.session_id.clone()))
        })
        .collect();
    Ok(held
        .into_iter()
        .map(|(path, session_id)| Held { path, session_id })
        .collect())
}

/// The other sessions whose uncommitted lines `files` hold, with where.
fn credit(
    me: &str,
    root: &Path,
    files: &mut [FileDiff],
    entries: &[Entry],
    head: &str,
    deadline: Instant,
) -> Vec<CoAuthor> {
    let claims = journal::by_file(entries);
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in files.iter_mut() {
        let reading = Reading {
            head: Some(head),
            deadline,
            made: None,
            named: None,
            versions: None,
        };
        let attributed = file_owners(
            me,
            root,
            file,
            &claims,
            entries,
            &crate::fs::file_state::file_state,
            reading,
        );
        for (index, owner) in attributed.owners.iter().enumerate() {
            let mut sessions = attributed.foreign.get(index).cloned().unwrap_or_default();
            if let Owner::Others(theirs) = owner {
                sessions.extend(theirs.iter().cloned());
            }
            let lines = match file.hunks.get(index) {
                Some(hunk) if !attributed.whole => lines_of(hunk),
                _ => "the whole file".into(),
            };
            for session in sessions.into_iter().filter(|s| !is_own(me, s)) {
                found
                    .entry(session)
                    .or_default()
                    .push(format!("{} ({lines})", file.path));
            }
        }
    }
    found
        .into_iter()
        .map(|(session_id, hunks)| CoAuthor { session_id, hunks })
        .collect()
}

fn with_trailers(message: &str, co_authors: &[CoAuthor]) -> String {
    if co_authors.is_empty() {
        return message.to_owned();
    }
    let trailers: Vec<String> = co_authors
        .iter()
        .map(|author| format!("{TRAILER}: {}", author.session_id))
        .collect();
    format!("{}\n\n{}", message.trim_end(), trailers.join("\n"))
}

/// After the commit: the shared index takes the committed files, and the
/// journal forgets every session's lines in them, now committed.
fn finish(
    state_dir: &Path,
    root: &Path,
    report: &mut SharedReport,
    commit: &str,
    entries: &[Entry],
    deadline: Instant,
) {
    report.result = "committed";
    report.commit = Some(
        super::commit_mine::git_in(root, &["rev-parse", "--short", commit], None, deadline)
            .map(|short| String::from_utf8_lossy(&short).trim().to_owned())
            .unwrap_or_else(|_| commit.to_owned()),
    );
    let paths: BTreeSet<String> = report.paths.iter().cloned().collect();
    let literal: Vec<String> = report
        .paths
        .iter()
        .map(|path| format!(":(literal){path}"))
        .collect();
    let mut reset = vec!["reset", "-q", commit, "--"];
    reset.extend(literal.iter().map(String::as_str));
    if let Err(why) = super::commit_mine::git_in(root, &reset, None, deadline) {
        report.notices.push(format!(
            "The commit was made, but the shared index could not take it ({why}): `git status` may show its files as staged reversals."
        ));
    }
    let read: Vec<&Entry> = entries
        .iter()
        .filter(|entry| paths.contains(&entry.path))
        .collect();
    let sessions: BTreeSet<String> = read.iter().map(|entry| entry.session_id.clone()).collect();
    // Only the writes this commit read: one made while the gate ran is a
    // co-author's newer change, still its own.
    let until = read.iter().map(|entry| entry.at_ms).max().unwrap_or(0);
    journal::forget_until(state_dir, root, &sessions, &paths, until);
}

/// Tell each live co-author its lines are committed, so it does not commit
/// them again.
fn tell(
    state_dir: &Path,
    workspace: &str,
    report: &mut SharedReport,
    sender: &crate::shell::sender::Sender,
    deadline: Instant,
) {
    let commit = report.commit.clone().unwrap_or_default();
    let authors = report.co_authors.iter().map(|a| a.session_id.as_str());
    let live = match live_in(state_dir, workspace, authors, deadline) {
        Ok(live) => live,
        Err(why) => {
            report
                .notices
                .push(format!("Could not tell the co-authors: {why}."));
            return;
        }
    };
    for author in &report.co_authors {
        let Some(to) = live.nearest(&author.session_id) else {
            continue;
        };
        let text = crate::text::clean(
            &format!(
                "{} committed your uncommitted lines as {commit} (commit --shared): {}. They are committed; don't commit them again.",
                report.session_id,
                author.hunks.join(", ")
            ),
            langspan_core::MESSAGE_BYTES,
        );
        let id = crate::ids::wire_id("commit-shared", &[workspace, &commit, to]);
        let command = crate::shell::sender::message(workspace, sender, to, text, Vec::new());
        let sent = crate::ipc::client::call_until(state_dir, &Request::new(id, command), deadline);
        report.notices.push(match sent.map(|reply| reply.outcome) {
            Ok(Outcome::MessageSent { .. }) => format!("Told {to}."),
            Ok(other) => format!("Could not tell {to}: {other:?}."),
            Err(why) => format!("Could not tell {to}: {why}."),
        });
    }
}
