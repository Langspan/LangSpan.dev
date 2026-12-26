use super::attribution::{FileOwners, Owner, Reading, file_owners, span};
use super::commit::{diff, untracked};
use super::commit_diff::FileDiff;
use super::commit_mine::{ONLY_WHOLE, checkout_paths, git_in, splits_only_whole};
use crate::ownership::journal;
use serde::Serialize;
use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

pub const MINE_LISTED: usize = 200;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MineHunk {
    pub start_line: u32,
    pub line_count: u32,
    pub owner: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MineFile {
    pub path: String,
    pub owner: &'static str,
    pub staged: bool,
    pub whole: bool,
    pub hunks: Vec<MineHunk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MineStatus {
    pub session_id: String,
    pub files: Vec<MineFile>,
    pub others: usize,
    pub truncated: bool,
}

impl MineStatus {
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        if self.files.is_empty() {
            out.push(format!(
                "Nothing of this session's is uncommitted ({}).",
                self.session_id
            ));
        } else {
            out.push(format!(
                "Uncommitted changes of this session ({}):",
                self.session_id
            ));
        }
        let width = self.files.iter().map(|f| f.path.len()).max().unwrap_or(0);
        for file in &self.files {
            let parts: Vec<String> = if file.whole {
                vec![format!(
                    "the whole file{}",
                    file.reason
                        .as_ref()
                        .map(|why| format!(": {why}"))
                        .unwrap_or_default()
                )]
            } else {
                file.hunks
                    .iter()
                    .map(|hunk| {
                        let lines = if hunk.line_count <= 1 {
                            format!("line {}", hunk.start_line)
                        } else {
                            format!(
                                "lines {}-{}",
                                hunk.start_line,
                                hunk.start_line + hunk.line_count - 1
                            )
                        };
                        let who = match hunk.owner {
                            "others" => hunk.sessions.join(" and "),
                            "none" => "no session's".into(),
                            "unknown" => format!(
                                "not known ({})",
                                hunk.reason.as_deref().unwrap_or_default()
                            ),
                            mine => mine.into(),
                        };
                        format!("{lines} {who}")
                    })
                    .collect()
            };
            let owner = if file.staged {
                format!("{} staged", file.owner)
            } else {
                file.owner.into()
            };
            out.push(format!(
                "{:width$}  {owner:14}  {}",
                file.path,
                parts.join(", ")
            ));
        }
        if self.truncated {
            out.push(format!("Only the first {MINE_LISTED} files are listed."));
        }
        if self.others > 0 {
            let whose = if self.files.is_empty() {
                "belong to other sessions"
            } else {
                "hold other sessions' lines"
            };
            out.push(format!("{} changed file(s) {whose}.", self.others));
        }
        out.join("\n")
    }
}

pub(super) fn mine_file(
    file: &FileDiff,
    owners: &FileOwners,
    staged: bool,
) -> (Option<MineFile>, bool) {
    let theirs = owners
        .owners
        .iter()
        .any(|owner| matches!(owner, Owner::Others(_)))
        || owners.foreign.iter().any(|sessions| !sessions.is_empty());
    let own = owners.owners.iter().filter(|o| **o == Owner::Own).count();
    let unknown = owners.owners.iter().find_map(|owner| match owner {
        Owner::Unknown(why) => Some(*why),
        _ => None,
    });
    if own == 0 && unknown.is_none() {
        return (None, theirs);
    }
    let all_own = own == owners.owners.len();
    let only_whole = !all_own && unknown.is_none() && splits_only_whole(file);
    let owner = if unknown.is_some() || only_whole {
        "unknown"
    } else if all_own {
        "mine"
    } else {
        "mixed"
    };
    let hunks = if owners.whole {
        Vec::new()
    } else {
        file.hunks
            .iter()
            .zip(&owners.owners)
            .map(|(hunk, owner)| {
                let (start_line, line_count) = span(hunk);
                let (owner, sessions, reason) = match owner {
                    Owner::Own => ("mine", Vec::new(), None),
                    Owner::Others(sessions) => ("others", sessions.iter().cloned().collect(), None),
                    Owner::Nobody => ("none", Vec::new(), None),
                    Owner::Unknown(why) => ("unknown", Vec::new(), Some((*why).to_owned())),
                };
                MineHunk {
                    start_line,
                    line_count,
                    owner,
                    sessions,
                    reason,
                }
            })
            .collect()
    };
    let reason = if owners.whole {
        unknown.map(str::to_owned)
    } else {
        only_whole.then(|| ONLY_WHOLE.to_owned())
    };
    let listed = MineFile {
        path: file.path.clone(),
        owner,
        staged,
        whole: owners.whole,
        hunks,
        reason,
    };
    (Some(listed), theirs)
}

fn staged_paths(root: &Path, deadline: Instant) -> Result<BTreeSet<String>, String> {
    let listed = git_in(
        root,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--no-renames",
            "--ignore-submodules=all",
            "--no-relative",
        ],
        None,
        deadline,
    )?;
    listed
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| {
            String::from_utf8(p.to_vec()).map_err(|_| "a staged path that is not UTF-8".into())
        })
        .collect()
}

pub fn status_mine(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
) -> Result<MineStatus, crate::Error> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let (root, _) = checkout_paths(root, deadline)?;
    let head = current_head(&root, deadline)
        .map_err(|_| "this repository has no commit yet; nothing is uncommitted against HEAD")?;
    let entries = journal::entries(state_dir, &root);
    let mut files = diff(&root, &[&head], &[], deadline)?;
    files.extend(untracked(&root, &root, &[], deadline)?);
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let staged = staged_paths(&root, deadline)?;
    let claims = journal::by_file(&entries);
    let reading = Reading {
        head: Some(&head),
        deadline,
        made: None,
        named: None,
        versions: Some(state_dir),
    };
    let mut status = MineStatus {
        session_id: session_id.into(),
        files: Vec::new(),
        others: 0,
        truncated: false,
    };
    for file in &mut files {
        if file.mode_change && file.hunks.is_empty() {
            continue;
        }
        let owners = file_owners(
            session_id,
            &root,
            file,
            &claims,
            &entries,
            &crate::fs::file_state::file_state,
            reading,
        );
        let (listed, theirs) = mine_file(file, &owners, staged.contains(&file.path));
        status.add(listed, theirs);
    }
    Ok(status)
}

impl MineStatus {
    pub(super) fn add(&mut self, listed: Option<MineFile>, theirs: bool) {
        self.others += usize::from(theirs);
        if let Some(listed) = listed {
            if self.files.len() < MINE_LISTED {
                self.files.push(listed);
            } else {
                self.truncated = true;
            }
        }
    }
}

pub(super) fn current_head(root: &Path, deadline: Instant) -> Result<String, String> {
    git_in(
        root,
        &["rev-parse", "-q", "--verify", "HEAD^{commit}"],
        None,
        deadline,
    )
    .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
}

pub(crate) fn private_name() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "langspan-mine-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        crate::shell::now_ms()
    )
}
