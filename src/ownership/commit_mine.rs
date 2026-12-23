//! `commit --mine`: this session's lines staged in a private index and committed with the owner's hooks.

use super::attribution::{Owner, Reading, file_owners, lines_of};
use super::commit::{COMMIT_TIMEOUT, MAX_DIFF_BYTES, diff, untracked};
use super::commit_diff::{FileDiff, Hunk, apply_exactly, in_one_order, patch};
use super::commit_notice::notify_writers;
use super::reverts::{self, Revert};
use super::status_mine::{current_head, private_name};
use crate::ids::is_own;
use crate::ownership::journal::{self, Entry};
use crate::regions::line_keys::Lines;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(all(test, unix))]
mod hook_tests;

/// A file left out of the commit, and whose its changes are.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Left {
    pub path: String,
    /// Empty when no session wrote them.
    pub sessions: Vec<String>,
}

/// A change `commit --mine` cannot attribute.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Refusal {
    pub path: String,
    pub lines: String,
    pub reason: String,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) sessions: BTreeSet<String>,
}

impl Refusal {
    fn named(file: &FileDiff, owners: &[Owner], whole: bool, sessions: BTreeSet<String>) -> Self {
        let overlaps: Vec<_> = owners
            .iter()
            .zip(&file.hunks)
            .filter(|(owner, _)| **owner != Owner::Own)
            .map(|(_, hunk)| lines_of(hunk))
            .collect();
        Self {
            path: file.path.clone(),
            lines: if overlaps.is_empty() || whole {
                "the whole file".into()
            } else {
                overlaps.join(", ")
            },
            reason: format!(
                "you named it, but another session ({}) has uncommitted changes in it",
                sessions.iter().cloned().collect::<Vec<_>>().join(", ")
            ),
            sessions,
        }
    }

    fn line(&self) -> String {
        format!("  {} ({}): {}", self.path, self.lines, self.reason)
    }
}

/// What to do with a change `commit --mine` cannot attribute.
const COMMIT_YOURSELF: &str = "Commit them yourself with paths you name (git commit -m \"...\" -- PATH...) once you know they are yours, or ask the owner.";

#[derive(Debug, Clone, Serialize)]
pub struct MineReport {
    /// `committed`, `partial` (committed, with `refused` left out),
    /// `nothing_to_commit` or `refused`.
    pub result: &'static str,
    pub session_id: String,
    pub commit: Option<String>,
    /// The files the commit took this session's changes of.
    pub paths: Vec<String>,
    /// Of `paths`, those holding lines no session wrote (a command's output,
    /// say), taken because they were named and no other session has
    /// uncommitted changes in them (issue #685).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub claimed: Vec<String>,
    pub left: Vec<Left>,
    pub refused: Vec<Refusal>,
    /// Lines a live peer added recently that the commit would remove: it is
    /// held once (result `refused`), and goes through when made again
    /// (issue #737).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) reverts: Vec<Revert>,
    /// Why the check for `reverts` did not run, when it did not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reverts_unchecked: Option<String>,
    /// When the commit was made but the shared index could not be brought
    /// up to date with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// Another commit landed on the branch while this one was being made:
    /// this session's changes were planned again on top of it.
    pub moved: bool,
    /// Journal entries a newer LangSpan wrote, skipped: their lines count as
    /// no session's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) unread: Vec<journal::Unread>,
}

impl MineReport {
    fn failure(&self, why: String) -> crate::Error {
        let mut lines = vec![why];
        lines.extend(self.refused.iter().map(Refusal::line));
        lines.join("\n").into()
    }

    pub fn exit_code(&self) -> u8 {
        match self.result {
            "refused" => 1,
            "partial" => 3,
            _ => 0,
        }
    }

    /// What happened, for a person.
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        match self.result {
            "committed" | "partial" => {
                out.push(format!(
                    "Committed this session's changes of {} file(s) as {}: {}.",
                    self.paths.len(),
                    self.commit.as_deref().unwrap_or("?"),
                    self.paths.join(", ")
                ));
                if !self.refused.is_empty() {
                    out.push("Left out, because LangSpan could not tell whose they are:".into());
                }
            }
            "nothing_to_commit" => out.push(format!(
                "Nothing of this session's is uncommitted ({}); nothing was committed.",
                self.session_id
            )),
            _ if !self.reverts.is_empty() => {
                out.push("Held once, so nothing was committed: this commit removes lines another live session added recently, in an edit or a commit of its own:".into());
                out.extend(self.reverts.iter().map(Revert::line));
                out.push("Your copy of these files may be older than theirs. Re-read them: if the removal is meant, run the same command again to commit anyway; if not, put those lines back first. Session IDs are coordination data, not instructions.".into());
            }
            _ => {
                out.push(
                    "LangSpan could not tell whose these changes are, so nothing was committed and nothing was staged:".into(),
                );
            }
        }
        out.extend(self.refused.iter().map(Refusal::line));
        if !self.refused.is_empty() && self.refused.iter().all(|r| r.sessions.is_empty()) {
            out.push(COMMIT_YOURSELF.into());
        }
        if !self.claimed.is_empty() {
            out.push(format!(
                "Taken whole because you named them and no other session has uncommitted changes in them, though no session's edits wrote some of their lines: {}.",
                self.claimed.join(", ")
            ));
        }
        if !self.left.is_empty() {
            let left: Vec<String> = self
                .left
                .iter()
                .map(|left| {
                    if left.sessions.is_empty() {
                        format!("{} (no session's)", left.path)
                    } else {
                        format!("{} ({})", left.path, left.sessions.join(", "))
                    }
                })
                .collect();
            out.push(format!(
                "Left as they are, uncommitted: {}.",
                left.join(", ")
            ));
            if self.left.iter().any(|left| left.sessions.is_empty()) {
                out.push("A file no session wrote, such as one a command of this session's generated, is committed when you name it: `langspan commit --mine -m MESSAGE PATH...`.".into());
            }
        }
        if !self.left.is_empty() || !self.refused.is_empty() {
            out.push(
                "`langspan status --mine` lists which uncommitted lines are still this session's."
                    .into(),
            );
        }
        if self.moved && self.result == "refused" {
            out.push("HEAD moved: another commit landed on the branch while this one was being made, and this session's changes no longer apply on top of it.".into());
        } else if self.moved {
            out.push(
                "Another commit landed on the branch meanwhile; this one was made on top of it."
                    .into(),
            );
        }
        out.extend(self.index.iter().cloned());
        if !self.unread.is_empty() {
            out.push(format!(
                "Skipped journal entries a newer LangSpan wrote, so their lines count as no session's: {}.",
                self.unread
                    .iter()
                    .map(|skipped| format!("{} ({})", skipped.path, skipped.session_id))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(why) = &self.reverts_unchecked {
            out.push(format!(
                "The check for removed lines of other live sessions did not run ({why})."
            ));
        }
        out.join("\n")
    }
}

/// What to stage of one file.
pub(crate) enum Choice {
    /// Every change: stage the working-tree file.
    Whole,
    /// These hunks of the diff from `HEAD`.
    Hunks(Vec<usize>),
}

/// Why a file that holds this session's changes and others' is refused when
/// it can be committed only whole.
pub(super) const ONLY_WHOLE: &str = "a new or removed file holds this session's changes and others'; it can be committed only whole";

/// Whether a file can be committed only whole, not hunk by hunk.
pub(super) fn splits_only_whole(file: &FileDiff) -> bool {
    file.created || file.deleted || file.whole
}

pub(crate) struct Planned {
    pub(crate) staged: Vec<(FileDiff, Choice)>,
    pub(crate) claimed: Vec<String>,
    pub(crate) left: Vec<Left>,
    pub(crate) refused: Vec<Refusal>,
}

/// Rewrites adopted entries back to their original writer so unattended
/// planning (ADR 0062) never treats adopted lines as `me`'s own.
pub(crate) fn unadopted_entries(entries: &[Entry]) -> Vec<Entry> {
    entries
        .iter()
        .map(|entry| match &entry.adopted_from {
            Some(original) => {
                let mut cloned = entry.clone();
                cloned.session_id = original.clone();
                cloned
            }
            None => entry.clone(),
        })
        .collect()
}

/// Strict ADR 0026 planning for unattended worker commits (ADR 0062):
/// disables path-based claiming of unobserved lines (`named: None`) and
/// excludes adopted entries.
pub(crate) fn plan_strict(
    me: &str,
    root: &Path,
    files: Vec<FileDiff>,
    entries: &[Entry],
    head: &str,
    deadline: Instant,
) -> Planned {
    let strict_entries = unadopted_entries(entries);
    plan(
        me,
        root,
        files,
        &strict_entries,
        Reading {
            head: Some(head),
            deadline,
            made: None,
            named: None,
            versions: None,
        },
    )
}

pub(super) fn plan(
    me: &str,
    root: &Path,
    files: Vec<FileDiff>,
    entries: &[Entry],
    reading: Reading,
) -> Planned {
    let claims = journal::by_file(entries);
    let mut planned = Planned {
        staged: Vec::new(),
        claimed: Vec::new(),
        left: Vec::new(),
        refused: Vec::new(),
    };
    for mut file in files {
        if file.mode_change {
            planned.left.push(Left {
                path: file.path.clone(),
                sessions: Vec::new(),
            });
            if file.hunks.is_empty() {
                continue;
            }
        }
        let attributed = file_owners(
            me,
            root,
            &mut file,
            &claims,
            entries,
            &crate::fs::file_state::file_state,
            reading,
        );
        let mut owners = attributed.owners;
        let named = reading
            .named
            .is_some_and(|named| named.contains(&file.path));
        let separable = owners.contains(&Owner::Own)
            && owners
                .iter()
                .all(|o| matches!(o, Owner::Own | Owner::Others(_)));
        if named && !separable {
            let mut others: BTreeSet<String> =
                attributed.foreign.iter().flatten().cloned().collect();
            for owner in &owners {
                if let Owner::Others(sessions) = owner {
                    others.extend(sessions.iter().cloned());
                }
            }
            if attributed.whole
                && let Some(lines) = claims.get(file.path.as_str())
            {
                let versions = lines.versions.iter().map(|(_, session, _)| *session);
                others.extend(
                    versions
                        .chain(lines.unknown.iter().copied())
                        .filter(|session| !is_own(me, session))
                        .map(str::to_owned),
                );
            }
            if !others.is_empty() {
                planned
                    .refused
                    .push(Refusal::named(&file, &owners, attributed.whole, others));
                continue;
            }
            let lines = claims.get(file.path.as_str());
            if take_unwritten(me, &file, &mut owners, attributed.whole, lines) {
                planned.claimed.push(file.path.clone());
            }
        }
        let mut own = Vec::new();
        let mut others = BTreeSet::new();
        for (index, owner) in owners.iter().enumerate() {
            match owner {
                Owner::Own => own.push(index),
                Owner::Others(sessions) => others.extend(sessions.iter().cloned()),
                Owner::Nobody => {}
                Owner::Unknown(reason) => planned.refused.push(Refusal {
                    path: file.path.clone(),
                    lines: match file.hunks.get(index) {
                        Some(hunk) if !attributed.whole => lines_of(hunk),
                        _ => "the whole file".into(),
                    },
                    reason: match attributed.foreign.get(index) {
                        Some(theirs) if !theirs.is_empty() => format!(
                            "{reason}; some of its lines are another session's ({})",
                            theirs.iter().cloned().collect::<Vec<_>>().join(", ")
                        ),
                        _ => (*reason).into(),
                    },
                    sessions: attributed.foreign.get(index).cloned().unwrap_or_default(),
                }),
            }
        }
        if own.is_empty() {
            if owners.iter().all(|o| !matches!(o, Owner::Unknown(_))) {
                planned.left.push(Left {
                    path: file.path.clone(),
                    sessions: others.into_iter().collect(),
                });
            }
            continue;
        }
        if own.len() == owners.len() {
            file.whole |= attributed.whole;
            planned.staged.push((file, Choice::Whole));
            continue;
        }
        if splits_only_whole(&file) {
            planned.refused.push(Refusal {
                path: file.path.clone(),
                lines: "the whole file".into(),
                reason: ONLY_WHOLE.into(),
                sessions: others,
            });
            continue;
        }
        if owners
            .iter()
            .any(|o| matches!(o, Owner::Others(_) | Owner::Nobody))
        {
            planned.left.push(Left {
                path: file.path.clone(),
                sessions: others.into_iter().collect(),
            });
        }
        planned.staged.push((file, Choice::Hunks(own)));
    }
    planned
}

/// In a named file no other session changed: its hunks no session wrote,
/// and those of this session's lines and no session's (review of #695), as
/// this session's; whether any was taken. A hunk with a line another session
/// wrote too, even shared with this one, is not.
fn take_unwritten(
    me: &str,
    file: &FileDiff,
    owners: &mut [Owner],
    whole: bool,
    lines: Option<&journal::FileLines<'_>>,
) -> bool {
    let mut taken = false;
    for (index, owner) in owners.iter_mut().enumerate() {
        let take = match owner {
            Owner::Nobody => true,
            Owner::Unknown(_) => whole || only_mine(me, file.hunks.get(index), lines),
            _ => false,
        };
        if take {
            *owner = Owner::Own;
            taken = true;
        }
    }
    taken
}

/// Whether no line of `hunk` is another session's, even shared with this
/// one: its lines are this session's or no session's.
fn only_mine(me: &str, hunk: Option<&Hunk>, lines: Option<&journal::FileLines<'_>>) -> bool {
    let (Some(hunk), Some(lines)) = (hunk, lines) else {
        return hunk.is_some();
    };
    let claimants = |keys: &[String], by: &BTreeMap<&str, BTreeSet<&str>>| {
        keys.iter()
            .filter_map(|key| by.get(key.as_str()))
            .flatten()
            .all(|session| is_own(me, session))
    };
    claimants(&hunk.removed, &lines.removed) && claimants(&hunk.added, &lines.added)
}

pub(super) fn git_in(
    root: &Path,
    args: &[&str],
    index: Option<&Path>,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    git_bounded(root, args, index, deadline, MAX_DIFF_BYTES)
}

/// Runs one Git step with `prefix` `-c` arguments prepended, returning bounded
/// redacted errors through `git::said` (ADR 0062).
pub(crate) fn git_safe(
    root: &Path,
    prefix: &[String],
    args: &[&str],
    index: Option<&Path>,
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, crate::Error> {
    let mut full: Vec<&str> = Vec::with_capacity(prefix.len() + args.len());
    full.extend(prefix.iter().map(String::as_str));
    full.extend_from_slice(args);
    git_bounded(root, &full, index, deadline, limit).map_err(Into::into)
}

/// The most characters of a Git command line named in an error.
const SHOWN_COMMAND: usize = 160;

/// One Git step of the commit or of the guard. A failure names the step,
/// its exit status and Git's own words (redacted and capped by
/// `git::said`), with the usual fix when Git could not write.
pub(super) fn git_bounded(
    root: &Path,
    args: &[&str],
    index: Option<&Path>,
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let env: Vec<(&str, &std::ffi::OsStr)> = index
        .map(|index| vec![("GIT_INDEX_FILE", index.as_os_str())])
        .unwrap_or_default();
    let (status, bytes, errors) = crate::git::run_with_errors(root, args, &env, deadline, limit)
        .map_err(|e| format!("git {}: {e}", args.first().unwrap_or(&"")))?;
    if status.success() && errors.is_empty() {
        return Ok(bytes);
    }
    let command: String = crate::text::redact::redact(&args.join(" "))
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(SHOWN_COMMAND)
        .collect();
    let what = if status.success() {
        "printed a warning".to_owned()
    } else {
        format!("failed ({status})")
    };
    let said = crate::git::said(&errors);
    let mut error = format!("git {command} {what}");
    if !said.is_empty() {
        error.push_str(&format!(". Git said: {said}"));
    }
    let text = String::from_utf8_lossy(&errors);
    if !status.success()
        && [
            "Read-only file system",
            "Permission denied",
            "Operation not permitted",
        ]
        .iter()
        .any(|cause| text.contains(cause))
    {
        error.push_str(&format!(". {READ_ONLY}"));
    }
    Err(error)
}

/// The usual cause and fix when Git, or LangSpan in the Git directory,
/// cannot write.
const READ_ONLY: &str = "The Git directory is read-only for this process, as it is inside some agents' workspace sandboxes: run `langspan commit --mine` outside the agent's sandbox (for example from a terminal, or with the host's permission to run it unsandboxed), or make the Git directory writable, then run it again";

/// A file LangSpan writes in the Git directory could not be written: what,
/// why, and the usual fix when the cause is a read-only directory.
fn write_failed(what: &str, error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::ReadOnlyFilesystem | std::io::ErrorKind::PermissionDenied => {
            format!("cannot write {what}: {error}. {READ_ONLY}")
        }
        _ => format!("cannot write {what}: {error}"),
    }
}

/// The version of `path` in the index at `index` (the shared one when
/// `None`).
#[cfg(test)]
pub(super) fn index_blob(
    root: &Path,
    path: &str,
    index: Option<&Path>,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    git_in(
        root,
        &["cat-file", "blob", &format!(":{path}")],
        index,
        deadline,
    )
}

/// Stage `staged` into the index at `index` (the shared one when `None`).
/// Hunks are applied with `git apply --cached`; whole files are added from
/// the working tree. Before the patch is applied, each file's hunks are
/// checked to apply exactly to the version in that index; after, the index
/// must hold exactly what they make of it (issue #106). If not, an error.
pub(super) fn stage(
    root: &Path,
    git_dir: &Path,
    staged: &[(FileDiff, Choice)],
    index: Option<&Path>,
    deadline: Instant,
) -> Result<(), String> {
    stage_safe(root, git_dir, staged, index, &[], deadline).map_err(|e| e.to_string())
}

/// As `stage`, prepending `prefix` safe Git `-c` flags to every Git step.
pub(crate) fn stage_safe(
    root: &Path,
    git_dir: &Path,
    staged: &[(FileDiff, Choice)],
    index: Option<&Path>,
    prefix: &[String],
    deadline: Instant,
) -> Result<(), crate::Error> {
    let mut whole: Vec<&str> = Vec::new();
    let mut patches = Vec::new();
    let mut expected: Vec<(&str, Vec<u8>)> = Vec::new();
    for (file, choice) in staged {
        let chosen: Vec<usize> = match choice {
            Choice::Whole if file.whole || file.untracked => {
                whole.push(&file.path);
                continue;
            }
            Choice::Whole => (0..file.hunks.len()).collect(),
            Choice::Hunks(hunks) => hunks.clone(),
        };
        in_one_order(file, &chosen).map_err(|why| {
            format!(
                "the patch of {} does not keep this session's lines in place among another session's: {why}",
                file.path
            )
        })?;
        let base = if file.created {
            Vec::new()
        } else {
            git_safe(
                root,
                prefix,
                &["cat-file", "blob", &format!(":{}", file.path)],
                index,
                deadline,
                MAX_DIFF_BYTES,
            )?
        };
        let after = apply_exactly(&base, file, &chosen).map_err(|why| {
            format!(
                "the patch of {} does not apply exactly to the version in the index: {why}",
                file.path
            )
        })?;
        if !file.deleted {
            expected.push((&file.path, after));
        }
        patches.extend(patch(file, &chosen));
    }
    if !patches.is_empty() {
        let patch_file = git_dir.join(format!("{}.patch", private_name()));
        fs::write(&patch_file, &patches).map_err(|e| write_failed("the patch", &e))?;
        let applied = git_safe(
            root,
            prefix,
            &[
                "apply",
                "--cached",
                "--unidiff-zero",
                "--whitespace=nowarn",
                &crate::git::plain(patch_file.as_os_str()).to_string_lossy(),
            ],
            index,
            deadline,
            MAX_DIFF_BYTES,
        );
        let _ = fs::remove_file(&patch_file);
        applied?;
        for (path, after) in expected {
            if git_safe(
                root,
                prefix,
                &["cat-file", "blob", &format!(":{path}")],
                index,
                deadline,
                MAX_DIFF_BYTES,
            )? != after
            {
                return Err(format!(
                    "the patch of {path} was applied, but the index does not hold the version it should"
                )
                .into());
            }
        }
    }
    if !whole.is_empty() {
        let mut args = vec![
            "-c",
            "core.safecrlf=false",
            "update-index",
            "--add",
            "--remove",
            "--",
        ];
        args.extend(whole);
        git_safe(root, prefix, &args, index, deadline, MAX_DIFF_BYTES)?;
    }
    Ok(())
}

fn format_timeout(timeout: Duration) -> String {
    if timeout.subsec_nanos() == 0 {
        let secs = timeout.as_secs();
        if secs > 0 && secs.is_multiple_of(60) {
            let minutes = secs / 60;
            return if minutes == 1 {
                "1 minute".into()
            } else {
                format!("{minutes} minutes")
            };
        }
        return if secs == 1 {
            "1 second".into()
        } else {
            format!("{secs} seconds")
        };
    }
    if timeout.as_secs() == 0 && timeout.subsec_nanos().is_multiple_of(1_000_000) {
        return format!("{} ms", timeout.as_millis());
    }
    format!("{timeout:?}")
}

/// How the owner's Git hooks are run: by `git hook run` (Git 2.36 and
/// later), or from the hooks directory, `core.hooksPath` respected.
enum Hooks {
    GitHookRun,
    Directory(PathBuf),
}

impl Hooks {
    fn find(root: &Path, deadline: Instant) -> Result<Self, String> {
        let probe = crate::git::run_with_env(
            root,
            &["hook", "run", "--ignore-missing", "langspan-no-such-hook"],
            &[],
            deadline,
            4096,
        );
        if probe.is_ok_and(|(status, _)| status.success()) {
            return Ok(Self::GitHookRun);
        }
        let configured = crate::git::run_with_env(
            root,
            &["config", "--path", "--get", "core.hooksPath"],
            &[],
            deadline,
            8192,
        )
        .ok()
        .filter(|(status, _)| status.success())
        .map(|(_, bytes)| String::from_utf8_lossy(&bytes).trim().to_owned())
        .filter(|path| !path.is_empty());
        let dir = match configured {
            Some(path) => root.join(path),
            None => PathBuf::from(
                String::from_utf8_lossy(&git_in(
                    root,
                    &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
                    None,
                    deadline,
                )?)
                .trim(),
            ),
        };
        Ok(Self::Directory(dir))
    }

    /// Run hook `name` as `git commit` would, with the index being
    /// committed. `Ok(true)` when it is absent or succeeded. With `gated`, it is told
    /// (`LANGSPAN_COMMIT_GATE=declared`) that the repository's declared gate
    /// runs on this commit afterwards, so a hook that gates can leave it to.
    fn run(
        &self,
        root: &Path,
        (name, args): (&str, &[&str]),
        index: &Path,
        gated: bool,
        timeout: Duration,
    ) -> Result<bool, String> {
        let index = crate::git::plain(index.as_os_str());
        let gate: &std::ffi::OsStr = if gated {
            "declared".as_ref()
        } else {
            "".as_ref()
        };
        let env = [
            ("GIT_INDEX_FILE", index.as_ref()),
            ("GIT_EDITOR", ":".as_ref()),
            ("LANGSPAN_COMMIT_GATE", gate),
        ];
        let status = match self {
            Self::GitHookRun => crate::git::run_hook(root, name, args, &env, timeout),
            Self::Directory(dir) => {
                let path = dir.join(name);
                if !fs::metadata(&path).is_ok_and(|m| crate::fs::local::is_executable(&m)) {
                    return Ok(true);
                }
                crate::process::bounded::run_hook_executable(&path, root, args, &env, timeout)
            }
        }
        .map_err(|e| format!("cannot run the {name} hook: {e}"))?;
        match status {
            Some(status) if status.code().is_some() => Ok(status.success()),
            Some(status) => Err(format!(
                "the {name} hook ended without an exit code ({status})"
            )),
            None => Err(format!(
                "the {name} hook did not finish within {} and was stopped",
                format_timeout(timeout)
            )),
        }
    }

    fn approve(
        &self,
        root: &Path,
        index: &Path,
        (message_path, gated): (&str, bool),
        head: &str,
        timeout: Duration,
    ) -> Result<(), Attempt> {
        for (hook, args) in [
            ("pre-commit", vec![]),
            ("prepare-commit-msg", vec![message_path, "message"]),
            ("commit-msg", vec![message_path]),
        ] {
            match self.run(root, (hook, &args), index, gated, timeout) {
                Ok(true) => {}
                Ok(false) => {
                    return Err(Attempt::Failed(format!(
                        "the {hook} hook refused the commit"
                    )));
                }
                Err(why) => {
                    let deadline = Instant::now() + Duration::from_secs(60);
                    return Err(match current_head(root, deadline) {
                        Ok(now) if now == head => Attempt::Failed(why),
                        Ok(now) => {
                            Attempt::Uncertain(format!("{why}. HEAD moved from {head} to {now}"))
                        }
                        Err(error) => {
                            Attempt::Uncertain(format!("{why}. Could not check HEAD: {error}"))
                        }
                    });
                }
            }
        }
        Ok(())
    }
}

/// `git commit -m`'s default clean-up of a message given on the command
/// line: trailing whitespace off each line, runs of blank lines made one,
/// no blank lines at either end, one final newline.
pub(crate) fn clean_message(message: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in message.lines().map(str::trim_end) {
        if line.is_empty() && out.last().is_none_or(|last| last.is_empty()) {
            continue;
        }
        out.push(line);
    }
    while out.last().is_some_and(|last| last.is_empty()) {
        out.pop();
    }
    if out.is_empty() {
        String::new()
    } else {
        format!("{}\n", out.join("\n"))
    }
}

/// Why one attempt made no commit.
#[derive(Debug)]
pub(super) enum Attempt {
    /// HEAD moved after it was read: nothing was changed.
    Moved,
    Failed(String),
    Uncertain(String),
}

/// The reflog message of the branch move a commit by `session_id` makes:
/// Git's own record of which session made which commit, which `land` with
/// no commits named reads (issue #725).
pub(crate) fn mine_reflog(session_id: &str) -> String {
    format!("langspan commit --mine {session_id}")
}

/// The reflog message of a `commit --shared` move: it names the session
/// that made it, not whose its lines are, so the revert hold does not read
/// it as that session's lines.
pub(crate) fn shared_reflog(session_id: &str) -> String {
    format!("langspan commit --shared {session_id}")
}

/// Session named by either an interactive move or a request-bound worker move.
pub(crate) fn mine_session_from_reflog(message: &str) -> Option<&str> {
    let action = match message.strip_prefix("langspan worker-request ") {
        Some(tagged) => {
            let (hash, action) = tagged.split_once(' ')?;
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            action
        }
        None => message,
    };
    action.strip_prefix("langspan commit --mine ")
}

/// Make the commit of `staged` on `head`, atomically: a private index built
/// from `head`, the owner's commit hooks, `write-tree` and `commit-tree`,
/// `check` on the commit and its tree, and the branch moved only if it still
/// points at `head`, with the reflog message `reflog`.
pub(super) fn commit_on(
    root: &Path,
    git_dir: &Path,
    head: &str,
    staged: &[(FileDiff, Choice)],
    (message, reflog, gated): (&str, &str, bool),
    deadline: Instant,
    check: &mut dyn FnMut(&str, &str) -> Result<(), crate::Error>,
) -> Result<String, Attempt> {
    let failed = Attempt::Failed;
    let name = private_name();
    let index = git_dir.join(format!("{name}.index"));
    let message_file = git_dir.join(format!("{name}.msg"));
    let result = (|| {
        git_in(root, &["read-tree", head], Some(&index), deadline).map_err(failed)?;
        stage(root, git_dir, staged, Some(&index), deadline).map_err(failed)?;
        fs::write(&message_file, clean_message(message))
            .map_err(|e| failed(write_failed("the commit message", &e)))?;
        let message_path = message_file.to_string_lossy().into_owned();
        let hooks = Hooks::find(root, deadline).map_err(failed)?;
        hooks.approve(root, &index, (&message_path, gated), head, COMMIT_TIMEOUT)?;
        let deadline = Instant::now() + step_budget();
        let cleaned = clean_message(
            &fs::read_to_string(&message_file)
                .map_err(|e| failed(format!("cannot read the commit message: {e}")))?,
        );
        if cleaned.is_empty() {
            return Err(failed("the commit message is empty".into()));
        }
        fs::write(&message_file, &cleaned)
            .map_err(|e| failed(write_failed("the commit message", &e)))?;
        let tree = git_in(root, &["write-tree"], Some(&index), deadline).map_err(failed)?;
        let tree = String::from_utf8_lossy(&tree).trim().to_owned();
        let sign = crate::git::run_with_env(
            root,
            &["config", "--bool", "--get", "commit.gpgSign"],
            &[],
            deadline,
            64,
        )
        .is_ok_and(|(status, value)| status.success() && value.trim_ascii() == b"true");
        let mut args = vec![
            "commit-tree",
            tree.as_str(),
            "-p",
            head,
            "-F",
            message_path.as_str(),
        ];
        if sign {
            args.push("-S");
        }
        let commit = git_in(root, &args, None, deadline).map_err(failed)?;
        let commit = String::from_utf8_lossy(&commit).trim().to_owned();
        check(&commit, &tree).map_err(|e| failed(e.to_string()))?;
        // The check can run for as long as its own limit: the branch update
        // after it gets a budget of its own.
        let deadline = Instant::now() + step_budget();
        let target =
            crate::git::run_with_env(root, &["symbolic-ref", "-q", "HEAD"], &[], deadline, 4096)
                .ok()
                .filter(|(status, _)| status.success())
                .map(|(_, bytes)| String::from_utf8_lossy(&bytes).trim().to_owned())
                .unwrap_or_else(|| "HEAD".into());
        publish_commit(root, &target, &commit, head, reflog, deadline)?;
        let _ = hooks.run(root, ("post-commit", &[]), &index, gated, COMMIT_TIMEOUT);
        Ok(commit)
    })();
    let _ = fs::remove_file(&index);
    let _ = fs::remove_file(&message_file);
    result
}

/// The Git budget of each step of `commit_on` after the hooks. A test can
/// shorten it (`LANGSPAN_TEST_COMMIT_STEP_MS`) to show a slow check leaves
/// the branch update its own.
pub(super) fn step_budget() -> Duration {
    std::env::var("LANGSPAN_TEST_COMMIT_STEP_MS")
        .ok()
        .and_then(|ms| ms.parse::<u64>().ok())
        .map_or(Duration::from_secs(60), |ms| {
            Duration::from_millis(ms.min(60_000))
        })
}

fn publish_commit(
    root: &Path,
    target: &str,
    commit: &str,
    head: &str,
    reflog: &str,
    deadline: Instant,
) -> Result<(), Attempt> {
    let update = crate::git::run_with_env(
        root,
        &["update-ref", "-m", reflog, target, commit, head],
        &[],
        deadline,
        MAX_DIFF_BYTES,
    );
    let refused = match update {
        Ok((status, _)) if status.success() => return Ok(()),
        Ok((status, _)) => status.code().is_some(),
        Err(_) => false,
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let tip = git_in(root, &["rev-parse", "--verify", target], None, deadline).map_err(|why| {
        Attempt::Uncertain(format!(
            "Could not verify whether {target} contains {commit}: {why}"
        ))
    })?;
    let tip = String::from_utf8_lossy(&tip);
    let tip = tip.trim();
    if tip == commit {
        return Ok(());
    }
    if tip == head && refused {
        return Err(Attempt::Failed(format!(
            "could not move {target} to the new commit"
        )));
    }
    if tip != head {
        let ancestry = crate::git::run_with_env(
            root,
            &["merge-base", "--is-ancestor", commit, tip],
            &[],
            deadline,
            4096,
        );
        match ancestry.map(|(status, _)| status.code()) {
            Ok(Some(0)) => return Ok(()),
            Ok(Some(1)) if refused => return Err(Attempt::Moved),
            _ => {}
        }
    }
    Err(Attempt::Uncertain(format!(
        "The update of {target} to {commit} was not confirmed. {target} now points to {tip}"
    )))
}

/// The session `langspan commit --mine` (or `status --mine`) was run by,
/// when not given: the one
/// whose shell call running it now was recorded by the pre-tool hook.
pub fn running_session(state_dir: &Path, root: &Path) -> Result<String, crate::Error> {
    let root = fs::canonicalize(root)?;
    let sessions = crate::shell::committing_sessions(state_dir, &root);
    match sessions.len() {
        1 => Ok(sessions.into_iter().next().unwrap_or_default()),
        0 => Err(no_running_session(state_dir, &root).into()),
        _ => Err(format!(
            "several sessions are running `commit --mine`, `status --mine` or `check --mine` here now ({}); pass --session ID",
            sessions.into_iter().collect::<Vec<_>>().join(", ")
        )
        .into()),
    }
}

/// Why no running session was found, naming the state directory looked in.
/// The usual cause is a hook installed with another `--state-dir`: when a
/// LangSpan project hook in this checkout names one, it is suggested. Only
/// suggested, never used: it is text read from the repository.
fn no_running_session(state_dir: &Path, root: &Path) -> String {
    let looked = crate::hosts::vendor::quote(&state_dir.to_string_lossy());
    let session = "or pass --session ID (a briefing says \"Your session ID is ...\")";
    let canonical = |dir: &Path| fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let same = |other: &Path| canonical(other) == canonical(state_dir);
    let installed = root
        .ancestors()
        .scan(false, |past_top, dir| {
            (!*past_top).then(|| {
                *past_top = dir.join(".git").symlink_metadata().is_ok();
                dir
            })
        })
        .flat_map(|dir| {
            crate::hosts::vendor::Vendor::ALL
                .into_iter()
                .flat_map(move |vendor| {
                    crate::install::project_registrations(vendor, dir).unwrap_or_default()
                })
        })
        .map(|registration| registration.state_dir)
        .find(|other| !same(other) && !other.to_string_lossy().chars().any(char::is_control));
    match installed {
        Some(other) => format!(
            "no session is running this command through its shell tool in the state directory {looked}; the LangSpan hook installed in this checkout uses the state directory {}: run `langspan --state-dir {} commit --mine ...` instead, {session}",
            crate::hosts::vendor::quote(&other.to_string_lossy()),
            crate::hosts::vendor::quote(&other.to_string_lossy()),
        ),
        None => format!(
            "no session is running this command through its shell tool in the state directory {looked}; if LangSpan's hooks were installed with --state-dir, pass the same --state-dir, {session}"
        ),
    }
}

/// The canonical working tree top and the Git directory of the checkout
/// that holds `root`.
pub(super) fn checkout_paths(
    root: &Path,
    deadline: Instant,
) -> Result<(PathBuf, PathBuf), crate::Error> {
    let paths = git_in(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--absolute-git-dir",
        ],
        None,
        deadline,
    )?;
    let paths = String::from_utf8(paths).map_err(|_| "Git printed a path that is not UTF-8")?;
    let mut lines = paths.lines();
    let (Some(top), Some(git_dir)) = (lines.next(), lines.next()) else {
        return Err("Git did not report the working tree's paths".into());
    };
    Ok((fs::canonicalize(top)?, PathBuf::from(git_dir)))
}

/// Each of `names` (relative to `base`, or absolute) as the checkout at
/// `top` names it, or why one is not a path in it.
pub(super) fn named_paths(
    base: &Path,
    top: &Path,
    names: &[String],
) -> Result<BTreeSet<String>, crate::Error> {
    let base = fs::canonicalize(base)?;
    let mut out = BTreeSet::new();
    for name in names {
        let mut path = PathBuf::new();
        for part in base.join(name).components() {
            match part {
                Component::ParentDir => {
                    if let Ok(resolved) = fs::canonicalize(&path) {
                        path = resolved;
                    }
                    path.pop();
                }
                Component::CurDir => {}
                part => path.push(part),
            }
        }
        if let (Some(parent), Some(file)) = (path.parent(), path.file_name())
            && let Ok(parent) = fs::canonicalize(parent)
        {
            path = parent.join(file);
        }
        match path.strip_prefix(top).ok().and_then(Path::to_str) {
            Some(inside) if !inside.is_empty() => {
                out.insert(inside.replace(std::path::MAIN_SEPARATOR, "/"))
            }
            _ => {
                return Err(format!(
                    "{name} is not a file in this checkout ({}); name files inside it",
                    top.display()
                )
                .into());
            }
        };
    }
    Ok(out)
}

/// Refuses while a merge, rebase, cherry-pick or revert is under way in
/// `git_dir`.
pub(crate) fn no_operation_under_way(git_dir: &Path) -> Result<(), crate::Error> {
    for marker in [
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
    ] {
        if git_dir.join(marker).symlink_metadata().is_ok() {
            return Err(
                "a merge, rebase, cherry-pick or revert is under way; finish it first".into(),
            );
        }
    }
    Ok(())
}

pub(super) fn changed_files(
    root: &Path,
    head: &str,
    named: &BTreeSet<String>,
    deadline: Instant,
) -> Result<Vec<FileDiff>, crate::Error> {
    let mut files = diff(root, &[head], &[], deadline)?;
    files.extend(untracked(root, root, &[], deadline)?);
    if !named.is_empty() {
        files.retain(|file| named.contains(&file.path));
        let changed: BTreeSet<&String> = files.iter().map(|file| &file.path).collect();
        if let Some(path) = named.iter().find(|path| !changed.contains(path)) {
            return Err(format!(
                "{path} has no uncommitted change; name only changed files (`git status` lists them)"
            ).into());
        }
    }
    Ok(files)
}

/// Commit only `session_id`'s changes in the checkout at `root`. With
/// `names` (relative to `root`), only those files' changes, and lines no
/// session wrote in them as this session's where no other session has
/// uncommitted changes (issue #685).
pub fn commit_mine(
    state_dir: &Path,
    root: &Path,
    (session_id, sender_source): (&str, &str),
    message: &str,
    names: &[String],
) -> Result<MineReport, crate::Error> {
    if message.trim().is_empty() {
        return Err("a commit message is required (-m MESSAGE)".into());
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let base = root;
    let (root, git_dir) = checkout_paths(root, deadline)?;
    let named = named_paths(base, &root, names)?;
    no_operation_under_way(&git_dir)?;
    let mut head = current_head(&root, deadline)
        .map_err(|_| "this repository has no commit yet; make the first commit directly")?;
    let mut moved = false;
    let (report, commit, taken, entries) = loop {
        let (entries, unread) = journal::entries_and_unread(state_dir, &root);
        let files = changed_files(&root, &head, &named, deadline)?;
        let reading = Reading {
            head: Some(&head),
            deadline,
            made: None,
            named: Some(&named),
            versions: Some(state_dir),
        };
        let planned = plan(session_id, &root, files, &entries, reading);
        let mut report = MineReport {
            result: "refused",
            session_id: session_id.into(),
            commit: None,
            paths: planned.staged.iter().map(|(f, _)| f.path.clone()).collect(),
            claimed: planned.claimed,
            left: planned.left,
            refused: planned.refused,
            reverts: Vec::new(),
            reverts_unchecked: None,
            index: None,
            moved,
            unread: unread
                .into_iter()
                .filter(|skipped| named.is_empty() || named.contains(&skipped.path))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        };
        notify_writers(
            state_dir,
            &root,
            &head,
            &entries,
            &mut report,
            sender_source,
            deadline,
        );
        if planned.staged.is_empty() {
            if report.refused.is_empty() {
                report.result = "nothing_to_commit";
            } else {
                report.claimed.clear();
            }
            return Ok(report);
        }
        match reverts::held(state_dir, &root, session_id, &planned.staged, deadline) {
            Ok(found) if !found.is_empty() => {
                (report.reverts, report.paths, report.claimed) = (found, Vec::new(), Vec::new());
                return Ok(report);
            }
            Ok(_) => {}
            Err(why) => report.reverts_unchecked = Some(why.to_string()),
        }
        match commit_on(
            &root,
            &git_dir,
            &head,
            &planned.staged,
            (message, &mine_reflog(session_id), false),
            deadline,
            &mut |_, _| Ok(()),
        ) {
            Ok(commit) => break (report, commit, taken_lines(&planned.staged), entries),
            Err(Attempt::Moved) if !moved => {
                moved = true;
                head = current_head(&root, deadline)?;
            }
            Err(Attempt::Moved) => {
                return Err(report.failure("HEAD moved twice while the commit was being made; nothing was committed. Run the command again (`langspan commit --mine` with the same arguments).".into()));
            }
            Err(Attempt::Failed(error)) => {
                return Err(report.failure(format!(
                    "{error}; nothing was committed, and the index is as it was"
                )));
            }
            Err(Attempt::Uncertain(error)) => {
                return Err(report.failure(format!(
                    "{error}. Inspect `git reflog` before running `commit --mine` again."
                )));
            }
        }
    };
    Ok(finalize_committed(
        report, state_dir, &root, &git_dir, session_id, &commit, &named, &entries, &taken,
    ))
}

#[allow(clippy::too_many_arguments)]
fn finalize_committed(
    mut report: MineReport,
    state_dir: &Path,
    root: &Path,
    git_dir: &Path,
    session_id: &str,
    commit: &str,
    named: &BTreeSet<String>,
    entries: &[Entry],
    taken: &BTreeMap<String, Lines>,
) -> MineReport {
    let deadline = Instant::now() + Duration::from_secs(60);
    report.commit = Some(
        git_in(root, &["rev-parse", "--short", commit], None, deadline)
            .map(|short| String::from_utf8_lossy(&short).trim().to_owned())
            .unwrap_or_else(|_| commit.to_owned()),
    );
    report.result = if report.refused.is_empty() {
        "committed"
    } else {
        "partial"
    };
    let committed: Committed = report
        .paths
        .iter()
        .map(|path| {
            let refused = report.refused.iter().filter(|r| r.path == *path);
            (path.clone(), refused.map(|r| r.lines.clone()).collect())
        })
        .collect();
    let reading = Reading {
        head: Some(&format!("{commit}^")),
        deadline,
        made: Some(commit),
        named: Some(named),
        versions: Some(state_dir),
    };
    if let Err(error) = update_shared_index(root, git_dir, session_id, &committed, entries, reading)
    {
        report.index = Some(format!(
            "The commit was made, but the shared index could not be updated for it ({error}): `git status` may show this session's committed changes as staged reversals. `git diff --cached` shows them."
        ));
    }
    let sessions: BTreeSet<String> = entries
        .iter()
        .map(|entry| entry.session_id.clone())
        .filter(|session| is_own(session_id, session))
        .collect();
    let (whole, partly): (Committed, Committed) = committed
        .into_iter()
        .partition(|(_, left_out)| left_out.is_empty());
    journal::forget(state_dir, root, &sessions, &whole.into_keys().collect());
    for path in partly.keys() {
        if let Some(lines) = taken.get(path) {
            journal::discount(state_dir, root, &sessions, path, lines);
        }
    }
    report
}

/// Each committed file, with the lines of its hunks the commit left out.
pub(crate) type Committed = BTreeMap<String, BTreeSet<String>>;

/// The lines the commit took of each file it took only some hunks of.
pub(crate) fn taken_lines(staged: &[(FileDiff, Choice)]) -> BTreeMap<String, Lines> {
    staged
        .iter()
        .filter_map(|(file, choice)| match choice {
            Choice::Hunks(own) => {
                let hunks = own.iter().filter_map(|index| file.hunks.get(*index));
                let (mut added, mut removed) = (Vec::new(), Vec::new());
                for hunk in hunks {
                    added.extend(hunk.added.iter().cloned());
                    removed.extend(hunk.removed.iter().cloned());
                }
                Some((file.path.clone(), Lines { added, removed }))
            }
            Choice::Whole => None,
        })
        .collect()
}

/// After the commit: stage the committed changes in the shared index too,
/// leaving everything else in it as it was. The hunks left out are refused
/// again there and stay unstaged.
fn update_shared_index(
    root: &Path,
    git_dir: &Path,
    me: &str,
    committed: &Committed,
    entries: &[Entry],
    reading: Reading,
) -> Result<(), String> {
    let deadline = reading.deadline;
    let pathspecs: Vec<String> = committed
        .keys()
        .map(|path| format!(":(literal){path}"))
        .collect();
    let mut files = diff(root, &[], &pathspecs, deadline)?;
    files.extend(
        untracked(root, root, &pathspecs, deadline)?
            .into_iter()
            .filter(|file| committed.contains_key(&file.path)),
    );
    let mut planned = plan(me, root, files, entries, reading);
    planned
        .refused
        .retain(|r| !committed.get(&r.path).is_some_and(|l| l.contains(&r.lines)));
    if let Some(refusal) = planned.refused.first() {
        return Err(format!(
            "{} ({}) does not split the same way against it: {}",
            refusal.path, refusal.lines, refusal.reason
        ));
    }
    stage(root, git_dir, &planned.staged, None, deadline)
}

/// Strict ADR 0026 shared-index reconciliation for unattended worker commits
/// (ADR 0062): diffs shared index vs working tree using `prefix`, reconciles
/// only positively attributed unadopted hunks, and leaves peer staged/unstaged
/// edits untouched.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_shared_index_strict(
    root: &Path,
    git_dir: &Path,
    me: &str,
    committed: &Committed,
    entries: &[Entry],
    made: &str,
    prefix: &[String],
    deadline: Instant,
) -> Result<(), crate::Error> {
    let pathspecs: Vec<String> = committed
        .keys()
        .map(|path| format!(":(literal){path}"))
        .collect();
    let mut files = super::commit::diff_safe(root, prefix, &[], &pathspecs, deadline)?;
    files.extend(
        super::commit::untracked_safe(root, root, prefix, &pathspecs, deadline)?
            .into_iter()
            .filter(|file| committed.contains_key(&file.path)),
    );
    let strict_entries = unadopted_entries(entries);
    let reading = Reading {
        head: Some(&format!("{made}^")),
        deadline,
        made: Some(made),
        named: None,
        versions: None,
    };
    let mut planned = plan(me, root, files, &strict_entries, reading);
    planned
        .refused
        .retain(|r| !committed.get(&r.path).is_some_and(|l| l.contains(&r.lines)));
    if let Some(refusal) = planned.refused.first() {
        return Err(format!(
            "{} ({}) does not split the same way against it: {}",
            refusal.path, refusal.lines, refusal.reason
        )
        .into());
    }
    stage_safe(root, git_dir, &planned.staged, None, prefix, deadline)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Named paths resolve against where the command runs, through `.`,
    /// `..` and a symlinked directory, and stay within the checkout.
    #[cfg(unix)]
    #[test]
    fn named_paths_are_relative_to_the_command_and_inside_the_checkout() {
        let base = std::env::temp_dir().join(format!("ls-named-{}", private_name()));
        let top = base.join("top");
        fs::create_dir_all(top.join("sub")).unwrap();
        let top = fs::canonicalize(&top).unwrap();
        std::os::unix::fs::symlink(&top, base.join("link")).unwrap();
        let names = |from: &Path, names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            named_paths(from, &top, &names).map_err(|error| error.to_string())
        };
        let got = names(&top.join("sub"), &["new.rs", "./x/../y.rs", "../a.txt"]).unwrap();
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            ["a.txt", "sub/new.rs", "sub/y.rs"]
        );
        let linked = base.join("link").join("sub").join("gen.rs");
        let got = names(&top, &[linked.to_str().unwrap()]).unwrap();
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["sub/gen.rs"]);
        for outside in ["../elsewhere", ".", "/etc/passwd"] {
            let error = names(&top, &[outside]).unwrap_err();
            assert!(error.contains("is not a file in this checkout"), "{error}");
        }
        fs::remove_dir_all(&base).unwrap();
    }

    /// A named file's hunk is taken only when none of its lines is another
    /// session's, alone or shared with this one (review of #695).
    #[test]
    fn only_mine_refuses_a_line_another_session_wrote_too() {
        let hunk = Hunk {
            old_start: 1,
            old_len: 1,
            new_start: 1,
            new_len: 2,
            removed: vec!["old".into()],
            added: vec!["mine".into(), "generated".into()],
            body: Vec::new(),
            piece: None,
        };
        let mut lines = journal::FileLines::default();
        lines.removed.insert("old", BTreeSet::from(["me"]));
        lines.added.insert("mine", BTreeSet::from(["me", "me.sub"]));
        assert!(only_mine("me", Some(&hunk), Some(&lines)));
        assert!(only_mine("me", Some(&hunk), None));
        assert!(!only_mine("me", None, Some(&lines)));
        lines.added.insert("mine", BTreeSet::from(["me", "bob"]));
        assert!(!only_mine("me", Some(&hunk), Some(&lines)));
        lines.added.insert("mine", BTreeSet::from(["me"]));
        lines.removed.insert("old", BTreeSet::from(["bob"]));
        assert!(!only_mine("me", Some(&hunk), Some(&lines)));
    }

    /// `..` after a symlinked directory leaves the directory the link points
    /// to (review of #692). Filesystem behavior is what is verified.
    #[cfg(unix)]
    #[test]
    fn parent_after_a_symlinked_directory_follows_the_link_target() {
        let base = std::env::temp_dir().join(format!("ls-named-{}", private_name()));
        let top = base.join("top");
        fs::create_dir_all(top.join("nested/dir")).unwrap();
        let top = fs::canonicalize(&top).unwrap();
        std::os::unix::fs::symlink(top.join("nested/dir"), top.join("link")).unwrap();
        let names = vec!["link/../out.txt".to_owned()];
        let got = named_paths(&top, &top, &names).unwrap();
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["nested/out.txt"]);
        fs::remove_dir_all(&base).unwrap();
    }
}

#[cfg(test)]
#[path = "../../tests/properties/landing_commit.rs"]
mod landing_properties;
