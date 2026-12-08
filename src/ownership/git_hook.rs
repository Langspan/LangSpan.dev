//! The Git `pre-commit` hook: holds a commit made outside an agent shell once
//! when it takes a live session's lines (roadmap B8). Never modifies Git state;
//! any failure lets the commit through with one stderr line.

use super::commit::{Held, diff, live_at, live_lines};
use super::commit_mine::{checkout_paths, git_in};
use crate::ownership::journal;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The hook file's second line; a `pre-commit` without it is the owner's.
const MARKER: &str = "# langspan-git-hook v1";
/// Exit code of `git-hook run` that means "hold the commit"; any other code passes.
pub const HOLD_EXIT: u8 = 10;
/// Maximum check time before the commit passes unchecked.
const DEADLINE: Duration = Duration::from_secs(2);
/// Maximum bytes printed by the hook.
const MESSAGE_BYTES: usize = 1200;
/// Synthetic session ID for a terminal committer (owns no session lines).
const COMMITTER: &str = "\u{0}terminal";
/// Session bucket for held-once fingerprints.
const TOLD_AS: &str = "git-hook";
/// Prefix of private index files used by `commit --mine`.
const MINE_INDEX: &str = "langspan-mine-";

/// What `git-hook run pre-commit` decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The commit goes through; an optional note says the check did not run.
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
        if !self.applied {
            match &self.content {
                Some(content) => out.push_str(&format!("\n{content}\nAdd --apply to write it.")),
                None => out.push_str("\nAdd --apply to remove it."),
            }
        }
        out
    }
}

/// Path to `pre-commit` in Git's hooks directory for `root` (respecting `core.hooksPath`).
fn hook_path(root: &Path) -> Result<PathBuf, crate::Error> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let (top, _) = checkout_paths(root, deadline)?;
    let out = git_in(&top, &["rev-parse", "--git-path", "hooks"], None, deadline)?;
    let out = String::from_utf8(out).map_err(|_| "Git printed a path that is not UTF-8")?;
    Ok(top.join(out.trim()).join("pre-commit"))
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn hook_text(binary: &Path, state_dir: &Path) -> String {
    let (binary, state_dir) = (
        quote(&binary.to_string_lossy()),
        quote(&state_dir.to_string_lossy()),
    );
    // Only exit code 10 holds the commit: a missing binary or any error lets it through.
    format!(
        "#!/bin/sh\n{MARKER}\n\
         # Written by `langspan git-hook install`; remove it with `langspan git-hook remove --apply`.\n\
         [ -x {binary} ] || {{ echo 'langspan: the commit check did not run (langspan is not installed there)' >&2; exit 0; }}\n\
         {binary} --state-dir {state_dir} git-hook run pre-commit\n\
         [ \"$?\" -eq {HOLD_EXIT} ] && exit 1\n\
         exit 0\n"
    )
}

/// Write (with `apply`) or preview the `pre-commit` hook for `root`; refuses foreign hooks.
pub fn install(
    root: &Path,
    binary: &Path,
    state_dir: &Path,
    apply: bool,
) -> Result<HookChange, crate::Error> {
    let path = hook_path(root)?;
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
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&path, &content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(HookChange {
        path,
        applied: apply,
        content: Some(content),
    })
}

/// Remove the hook LangSpan wrote; leaves any other `pre-commit` alone.
pub fn remove(root: &Path, apply: bool) -> Result<HookChange, crate::Error> {
    let path = hook_path(root)?;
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

/// Run the pre-commit check in the checkout at `root`.
pub fn pre_commit(state_dir: &Path, root: &Path) -> Verdict {
    let not_run = |why: crate::Error| {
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
        Err(error) => return not_run(error),
    };
    // An agent's own `git commit` was decided by its shell guard already.
    if crate::shell::commit_command_running(state_dir, &crate::shell::workspace_identity(&top)) {
        return Verdict::Pass(None);
    }
    decide(state_dir, &top, deadline).unwrap_or_else(not_run)
}

fn decide(state_dir: &Path, top: &Path, deadline: Instant) -> Result<Verdict, crate::Error> {
    let mut files = diff(top, &["--cached"], &[], deadline)?;
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let entries = journal::entries_for(state_dir, top, &paths);
    if entries.is_empty() {
        return Ok(Verdict::Pass(None));
    }
    // No registered workspace: no session is live here.
    let Some(live) = live_at(state_dir, top, deadline)? else {
        return Ok(Verdict::Pass(None));
    };
    let (found, evidence) = live_lines(COMMITTER, top, &mut files, &entries, &live, deadline);
    let fields: Vec<&str> = evidence.iter().map(String::as_str).collect();
    if found.is_empty()
        || journal::told(
            state_dir,
            TOLD_AS,
            &crate::ids::wire_id("git-hook-held", &fields),
        )
    {
        return Ok(Verdict::Pass(None));
    }
    Ok(Verdict::Hold(message(&found)))
}

/// What the committer sees, at most `MESSAGE_BYTES`.
fn message(found: &Held) -> String {
    let first_path = found
        .values()
        .flat_map(|paths| paths.keys())
        .next()
        .map_or("", String::as_str);
    let named: Vec<String> = found
        .iter()
        .flat_map(|(session, paths)| {
            paths.iter().map(move |(path, where_)| {
                let spans: Vec<&str> = where_.iter().map(String::as_str).take(3).collect();
                format!("{path:?} {} (session {session})", spans.join(", "))
            })
        })
        .collect();
    let head = "langspan: this commit takes changes a live session made: ";
    let tail = format!(
        ". Run it again to commit anyway, or unstage with: git restore --staged {}, or commit only a session's lines with: langspan commit --mine --session ID",
        quote(first_path)
    );
    // Keep the options whole; truncate the list of taken paths if needed.
    let mut list = named.join("; ");
    let room = MESSAGE_BYTES.saturating_sub(head.len() + tail.len() + 3);
    if list.len() > room {
        list.truncate(list.floor_char_boundary(room));
        list.push_str("...");
    }
    format!("{head}{list}{tail}")
}
