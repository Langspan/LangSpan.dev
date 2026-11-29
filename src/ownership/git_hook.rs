//! The Git `pre-commit` hook: holds a commit made outside an agent shell once when it takes a live session's lines (roadmap B8).
//!
//! The agent shell's own guard (`commit::guard_hook`) covers an agent's
//! commands. This covers every other committer in the checkout: a terminal,
//! an IDE or a script. It never unstages, stashes or rewrites anything, and
//! any failure to decide lets the commit through with one line saying so.

use super::attribution::{Reading, file_owners, is_live, lines_of};
use super::commit::{diff, live_in};
use super::commit_mine::{checkout_paths, git_in};
use crate::journal;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The hook file's second line; a `pre-commit` without it is the owner's.
const MARKER: &str = "# langspan-git-hook v1";
/// The exit code of `git-hook run` that means "hold the commit"; any other
/// code, an error included, lets it through.
pub const HOLD_EXIT: u8 = 10;
/// How long the check may take before the commit goes through unchecked.
const DEADLINE: Duration = Duration::from_secs(2);
/// The longest message the hook prints, in bytes.
const MESSAGE_BYTES: usize = 1200;
/// Stands for the person at a terminal: no session's lines are theirs.
const COMMITTER: &str = "\u{0}terminal";
/// The session the held-once fingerprints are kept under.
const TOLD_AS: &str = "git-hook";
/// A private index of `commit --mine` is named with this prefix.
const MINE_INDEX: &str = "langspan-mine-";

/// What `git-hook run pre-commit` decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The commit goes through; the line, when there is one, says the check
    /// did not run.
    Pass(Option<String>),
    /// The commit is held, with the message for the committer.
    Hold(String),
}

/// What `git-hook install` or `remove` did or would do.
#[derive(Debug, PartialEq, Eq)]
pub struct HookChange {
    pub path: PathBuf,
    /// Written or removed; false for a dry run.
    pub applied: bool,
    /// The hook's text for an install, `None` for a remove.
    pub content: Option<String>,
}

impl HookChange {
    pub fn text(&self, install: bool) -> String {
        let verb = match (install, self.applied) {
            (true, true) => "Installed",
            (true, false) => "Would install",
            (false, true) => "Removed",
            (false, false) => "Would remove",
        };
        let mut out = format!("{verb} the Git pre-commit hook {}.", self.path.display());
        if let (Some(content), false) = (&self.content, self.applied) {
            out.push_str(&format!("\n{content}\nAdd --apply to write it."));
        } else if !self.applied {
            out.push_str("\nAdd --apply to remove it.");
        }
        out
    }
}

/// The directory Git runs hooks from in the checkout at `root`, which
/// follows `core.hooksPath`.
fn hooks_dir(root: &Path, deadline: Instant) -> Result<PathBuf, crate::Error> {
    let (top, _) = checkout_paths(root, deadline)?;
    let out = git_in(&top, &["rev-parse", "--git-path", "hooks"], None, deadline)?;
    let out = String::from_utf8(out).map_err(|_| "Git printed a path that is not UTF-8")?;
    Ok(top.join(out.trim()))
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn hook_text(binary: &Path, state_dir: &Path) -> String {
    let (binary, state_dir) = (
        quote(&binary.to_string_lossy()),
        quote(&state_dir.to_string_lossy()),
    );
    // Only exit code 10 holds the commit: a missing binary or any error in
    // LangSpan lets it through.
    format!(
        "#!/bin/sh\n{MARKER}\n\
         # Written by `langspan git-hook install`; remove it with `langspan git-hook remove --apply`.\n\
         [ -x {binary} ] || {{ echo 'langspan: the commit check did not run (langspan is not installed there)' >&2; exit 0; }}\n\
         {binary} --state-dir {state_dir} git-hook run pre-commit\n\
         [ \"$?\" -eq {HOLD_EXIT} ] && exit 1\n\
         exit 0\n"
    )
}

/// Write (with `apply`) or print the `pre-commit` hook for the checkout at
/// `root`. Refuses when a hook LangSpan did not write is there.
pub fn install(
    root: &Path,
    binary: &Path,
    state_dir: &Path,
    apply: bool,
) -> Result<HookChange, crate::Error> {
    let path = hooks_dir(root, Instant::now() + Duration::from_secs(10))?.join("pre-commit");
    if let Ok(existing) = fs::read_to_string(&path)
        && !existing.contains(MARKER)
    {
        return Err(format!(
            "{} is a pre-commit hook LangSpan did not write, so it is left as it is. Call `langspan --state-dir {} git-hook run pre-commit` from it, and treat exit code {HOLD_EXIT} as \"hold the commit\".",
            path.display(),
            quote(&state_dir.to_string_lossy())
        )
        .into());
    }
    let content = hook_text(binary, state_dir);
    if apply {
        write_executable(&path, &content)?;
    }
    Ok(HookChange {
        path,
        applied: apply,
        content: Some(content),
    })
}

#[cfg(unix)]
fn write_executable(path: &Path, content: &str) -> Result<(), crate::Error> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, content)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

/// Remove the hook LangSpan wrote; leaves any other `pre-commit` alone.
pub fn remove(root: &Path, apply: bool) -> Result<HookChange, crate::Error> {
    let path = hooks_dir(root, Instant::now() + Duration::from_secs(10))?.join("pre-commit");
    match fs::read_to_string(&path) {
        Ok(existing) if existing.contains(MARKER) => {
            if apply {
                fs::remove_file(&path)?;
            }
            Ok(HookChange {
                path,
                applied: apply,
                content: None,
            })
        }
        Ok(_) => Err(format!(
            "{} is a pre-commit hook LangSpan did not write, so it is left as it is.",
            path.display()
        )
        .into()),
        Err(_) => Err(format!("there is no pre-commit hook at {}.", path.display()).into()),
    }
}

/// The check, for the commit in progress in the checkout at `root`.
pub fn pre_commit(state_dir: &Path, root: &Path) -> Verdict {
    let not_run = |why: String| {
        Verdict::Pass(Some(format!(
            "langspan: the commit check did not run ({why})"
        )))
    };
    let deadline = Instant::now() + DEADLINE;
    // `commit --mine` commits through a private index of only its own hunks.
    let private = std::env::var_os("GIT_INDEX_FILE").is_some_and(|index| {
        Path::new(&index)
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(MINE_INDEX))
    });
    if private {
        return Verdict::Pass(None);
    }
    let top = match checkout_paths(root, deadline) {
        Ok((top, _)) => top,
        Err(error) => return not_run(error.to_string()),
    };
    // An agent's own `git commit` was decided by its shell guard already.
    if crate::shell::commit_command_running(state_dir, &crate::shell::workspace_identity(&top)) {
        return Verdict::Pass(None);
    }
    match decide(state_dir, &top, deadline) {
        Ok(verdict) => verdict,
        Err(why) => not_run(why.to_string()),
    }
}

fn decide(state_dir: &Path, top: &Path, deadline: Instant) -> Result<Verdict, crate::Error> {
    let mut files = diff(top, &["--cached"], &[], deadline)?;
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let entries = journal::entries_for(state_dir, top, &paths);
    if entries.is_empty() {
        return Ok(Verdict::Pass(None));
    }
    let request = langspan_core::Command::StatusLine {
        root: top.to_string_lossy().into_owned(),
        from_ms: 0,
    };
    let workspace = match crate::client::call_until(
        state_dir,
        &crate::protocol::Request::new("read", request),
        deadline,
    ) {
        Ok(response) => match response.outcome {
            langspan_core::Outcome::StatusLine { line } => line.workspace_id,
            _ => None,
        },
        Err(error) => return Err(format!("coordinator: {error}").into()),
    };
    // No registered workspace: no session is live here.
    let Some(workspace) = workspace else {
        return Ok(Verdict::Pass(None));
    };
    let live = live_in(state_dir, &workspace, deadline)?;
    let claims = journal::by_file(&entries);
    // Session -> path -> where.
    let mut found: BTreeMap<String, BTreeMap<String, BTreeSet<String>>> = BTreeMap::new();
    let mut evidence = Vec::new();
    for file in &mut files {
        let owners = file_owners(
            COMMITTER,
            top,
            file,
            &claims,
            &entries,
            &crate::file_state::file_state,
            Reading {
                deadline,
                made: None,
                named: None,
            },
        );
        for (index, sessions) in owners.foreign.iter().enumerate() {
            let where_ = match file.hunks.get(index) {
                Some(hunk) if !owners.whole && !file.created && !file.deleted => lines_of(hunk),
                _ => "the whole file".into(),
            };
            for session in sessions.iter().filter(|s| is_live(&live, s)) {
                found
                    .entry(session.clone())
                    .or_default()
                    .entry(file.path.clone())
                    .or_default()
                    .insert(where_.clone());
                evidence.push(format!("{session}\0{}\0{where_}", file.path));
                if let Some(hunk) = file.hunks.get(index) {
                    evidence.extend(hunk.added.iter().chain(&hunk.removed).cloned());
                }
            }
        }
    }
    if found.is_empty() {
        return Ok(Verdict::Pass(None));
    }
    let fields: Vec<&str> = evidence.iter().map(String::as_str).collect();
    let fingerprint = crate::ids::wire_id("git-hook-held", &fields);
    if journal::told(state_dir, TOLD_AS, &fingerprint) {
        return Ok(Verdict::Pass(None));
    }
    Ok(Verdict::Hold(message(&found)))
}

/// What the committer sees, at most `MESSAGE_BYTES`.
fn message(found: &BTreeMap<String, BTreeMap<String, BTreeSet<String>>>) -> String {
    let mut named = Vec::new();
    let mut first_path = String::new();
    for (session, paths) in found {
        for (path, where_) in paths {
            if first_path.is_empty() {
                first_path.clone_from(path);
            }
            let where_: Vec<&str> = where_.iter().map(String::as_str).take(3).collect();
            named.push(format!(
                "{path:?} {} (session {session})",
                where_.join(", ")
            ));
        }
    }
    let head = "langspan: this commit takes changes a live session made: ";
    let tail = format!(
        ". Run it again to commit anyway, or unstage with: git restore --staged {}, or commit only a session's lines with: langspan commit --mine --session ID",
        quote(&first_path)
    );
    // The options stay whole; the list of what is taken gives way.
    let mut list = named.join("; ");
    let room = MESSAGE_BYTES.saturating_sub(head.len() + tail.len() + 3);
    if list.len() > room {
        let mut end = room;
        while !list.is_char_boundary(end) {
            end -= 1;
        }
        list.truncate(end);
        list.push_str("...");
    }
    format!("{head}{list}{tail}")
}
