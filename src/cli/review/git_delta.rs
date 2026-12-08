//! Read-only Git inspection for `langspan review`: revision resolution,
//! commit-vs-tree identity comparison, multi-step commit deltas, and
//! private-index working-tree snapshots.

use super::store::ReviewHandoff;
use crate::checks::integrate;
use crate::git;
use crate::text::clean;
use crate::text::redact::redact;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

const MAX_COMMIT_STEPS: usize = 64;
const MAX_FILES_PER_STEP: usize = 200;
const MAX_PATH_BYTES: usize = 256;
const MAX_SUBJECT_BYTES: usize = 200;
const MAX_DIFF_BYTES: usize = 4 * 1024 * 1024;
const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CommitRef {
    pub(super) commit_oid: String,
    pub(super) tree_oid: String,
    pub(super) subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum BaseState {
    Resolved {
        source: &'static str,
        label: String,
        #[serde(flatten)]
        commit: CommitRef,
    },
    HandoffTree {
        source: &'static str,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        commit_oid: Option<String>,
        tree_oid: String,
    },
    Unavailable {
        source: &'static str,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        recorded_commit_oid: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recorded_tree_oid: Option<String>,
        reason: String,
    },
    Missing {
        reason: String,
    },
}

impl BaseState {
    pub(super) fn commit_oid(&self) -> Option<&str> {
        match self {
            Self::Resolved { commit, .. } => Some(commit.commit_oid.as_str()),
            Self::HandoffTree { commit_oid, .. } => commit_oid.as_deref(),
            Self::Unavailable {
                recorded_commit_oid,
                ..
            } => recorded_commit_oid.as_deref(),
            Self::Missing { .. } => None,
        }
    }

    pub(super) fn tree_oid(&self) -> Option<&str> {
        match self {
            Self::Resolved { commit, .. } => Some(commit.tree_oid.as_str()),
            Self::HandoffTree { tree_oid, .. } => Some(tree_oid.as_str()),
            Self::Unavailable {
                recorded_tree_oid, ..
            } => recorded_tree_oid.as_deref(),
            Self::Missing { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum CandidateState {
    WorkingTree {
        #[serde(skip_serializing_if = "Option::is_none")]
        head: Option<CommitRef>,
        tree_oid: String,
        has_uncommitted: bool,
    },
    Committed {
        label: String,
        #[serde(flatten)]
        commit: CommitRef,
    },
    Unavailable {
        label: String,
        reason: String,
    },
}

impl CandidateState {
    pub(super) fn commit_oid(&self) -> Option<&str> {
        match self {
            Self::WorkingTree { head, .. } => head.as_ref().map(|c| c.commit_oid.as_str()),
            Self::Committed { commit, .. } => Some(commit.commit_oid.as_str()),
            Self::Unavailable { .. } => None,
        }
    }

    pub(super) fn tree_oid(&self) -> Option<&str> {
        match self {
            Self::WorkingTree { tree_oid, .. } => Some(tree_oid.as_str()),
            Self::Committed { commit, .. } => Some(commit.tree_oid.as_str()),
            Self::Unavailable { .. } => None,
        }
    }

    pub(super) fn head_ref(&self) -> Option<&CommitRef> {
        match self {
            Self::WorkingTree { head, .. } => head.as_ref(),
            Self::Committed { commit, .. } => Some(commit),
            Self::Unavailable { .. } => None,
        }
    }

    pub(super) fn has_uncommitted(&self) -> bool {
        matches!(
            self,
            Self::WorkingTree {
                has_uncommitted: true,
                ..
            }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum IdentityRelation {
    Unchanged,
    UncommittedChanges,
    CommitRewrittenSameTree,
    Advanced,
    Diverged,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct IdentitySummary {
    pub(super) relation: IdentityRelation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) commit_changed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) tree_changed: Option<bool>,
    pub(super) has_uncommitted: bool,
    pub(super) summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RevisionPoint {
    pub(super) role: &'static str,
    pub(super) label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) commit_oid: Option<String>,
    pub(super) tree_oid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) subject: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct FileDelta {
    pub(super) status: String,
    pub(super) path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) old_path: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) untracked: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct DeltaStep {
    pub(super) kind: &'static str,
    pub(super) label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) from_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) to_commit: Option<String>,
    pub(super) from_tree: String,
    pub(super) to_tree: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) subject: Option<String>,
    pub(super) tree_changed: bool,
    pub(super) files: Vec<FileDelta>,
    pub(super) total_files: usize,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Comparison {
    pub(super) base: BaseState,
    pub(super) candidate: CandidateState,
    pub(super) identity: IdentitySummary,
    pub(super) revisions: Vec<RevisionPoint>,
    pub(super) deltas: Vec<DeltaStep>,
    pub(super) steps_truncated: bool,
    pub(super) missing_evidence: Vec<String>,
}

/// Validates a user-supplied Git revision string against option and range
/// injection while permitting commit SHAs, branch/tag names, `HEAD~N` and `HEAD^N`.
pub(super) fn validate_rev(name: &str) -> Result<&str, crate::Error> {
    if name.is_empty()
        || name.len() > 255
        || name.starts_with('-')
        || name.chars().any(|c| c.is_control() || c.is_whitespace())
        || name.contains("..")
        || name.contains("@{")
        || name.contains([':', '?', '*', '[', '\\'])
    {
        return Err(format!(
            "{name:?} is not a valid revision name; give a commit SHA, branch, tag or HEAD~N"
        )
        .into());
    }
    Ok(name)
}

pub(super) fn short_oid(oid: &str) -> &str {
    oid.get(..12).unwrap_or(oid)
}

fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn git_line(root: &Path, args: &[&str], deadline: Instant) -> Result<Option<String>, crate::Error> {
    let (status, bytes) = git::run_with_env(root, args, &[], deadline, 64 * 1024)?;
    if !status.success() {
        return Ok(None);
    }
    let text = String::from_utf8(bytes).map_err(|_| "Git output is not UTF-8")?;
    Ok(Some(text.trim_end_matches(['\n', '\r']).to_owned()))
}

pub(super) fn resolve_commit(
    root: &Path,
    rev: &str,
    deadline: Instant,
) -> Result<Option<CommitRef>, crate::Error> {
    let rev = validate_rev(rev)?;
    let spec = format!("{rev}^{{commit}}");
    let Some(commit_oid) = git_line(root, &["rev-parse", "--verify", "--quiet", &spec], deadline)?
        .filter(|value| is_oid(value))
    else {
        return Ok(None);
    };
    let tree_spec = format!("{commit_oid}^{{tree}}");
    let Some(tree_oid) = git_line(
        root,
        &["rev-parse", "--verify", "--quiet", &tree_spec],
        deadline,
    )?
    .filter(|value| is_oid(value)) else {
        return Ok(None);
    };
    let subject = git_line(root, &["show", "-s", "--format=%s", &commit_oid], deadline)?
        .map(|line| clean(&redact(&line), MAX_SUBJECT_BYTES))
        .unwrap_or_default();
    Ok(Some(CommitRef {
        commit_oid,
        tree_oid,
        subject,
    }))
}

fn tree_exists(root: &Path, tree_oid: &str, deadline: Instant) -> Result<bool, crate::Error> {
    if !is_oid(tree_oid) {
        return Ok(false);
    }
    Ok(git_line(root, &["cat-file", "-t", tree_oid], deadline)?.as_deref() == Some("tree"))
}

fn is_ancestor(
    root: &Path,
    ancestor: &str,
    of: &str,
    deadline: Instant,
) -> Result<bool, crate::Error> {
    let (status, _) = git::run_with_env(
        root,
        &["merge-base", "--is-ancestor", ancestor, of],
        &[],
        deadline,
        256,
    )?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err("Git could not compare the ancestry of the two commits".into()),
    }
}

fn untracked_files(root: &Path, deadline: Instant) -> Result<BTreeSet<Vec<u8>>, crate::Error> {
    let bytes = git::output(
        root,
        &["ls-files", "-z", "--others", "--exclude-standard"],
        deadline,
        MAX_DIFF_BYTES,
    )?;
    Ok(bytes
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| path.to_vec())
        .collect())
}

pub(super) fn parse_diff_tree_z(
    bytes: &[u8],
    untracked: &BTreeSet<Vec<u8>>,
) -> (Vec<FileDelta>, usize, bool) {
    let mut fields = bytes.split(|byte| *byte == 0);
    let mut files = Vec::new();
    let mut total = 0usize;
    while let Some(status_bytes) = fields.next() {
        if status_bytes.is_empty() {
            continue;
        }
        let status_raw = String::from_utf8_lossy(status_bytes);
        let code = status_raw.chars().next().unwrap_or('M');
        let (old_path, path_bytes) = if matches!(code, 'R' | 'C') {
            let Some(old) = fields.next() else { break };
            let Some(new) = fields.next() else { break };
            (Some(old), new)
        } else {
            let Some(path) = fields.next() else { break };
            (None, path)
        };
        total += 1;
        if files.len() >= MAX_FILES_PER_STEP {
            continue;
        }
        let clean_path = |raw: &[u8]| clean(&redact(&String::from_utf8_lossy(raw)), MAX_PATH_BYTES);
        files.push(FileDelta {
            status: code.to_string(),
            path: clean_path(path_bytes),
            old_path: old_path.map(clean_path),
            untracked: untracked.contains(path_bytes),
        });
    }
    let truncated = total > files.len();
    (files, total, truncated)
}

fn diff_trees(
    root: &Path,
    from_tree: &str,
    to_tree: &str,
    untracked: &BTreeSet<Vec<u8>>,
    deadline: Instant,
) -> Result<(Vec<FileDelta>, usize, bool), crate::Error> {
    if from_tree == to_tree {
        return Ok((Vec::new(), 0, false));
    }
    let bytes = git::output(
        root,
        &[
            "diff-tree",
            "-r",
            "-z",
            "-M",
            "--name-status",
            from_tree,
            to_tree,
        ],
        deadline,
        MAX_DIFF_BYTES,
    )?;
    Ok(parse_diff_tree_z(&bytes, untracked))
}

fn resolve_candidate(
    root: &Path,
    to_arg: Option<&str>,
    deadline: Instant,
    missing: &mut Vec<String>,
) -> Result<CandidateState, crate::Error> {
    if let Some(rev) = to_arg {
        let rev = validate_rev(rev)?;
        return match resolve_commit(root, rev, deadline)? {
            Some(commit) => Ok(CandidateState::Committed {
                label: rev.to_owned(),
                commit,
            }),
            None => {
                let reason = format!(
                    "candidate revision {rev:?} does not resolve to a commit in this repository"
                );
                missing.push(reason.clone());
                Ok(CandidateState::Unavailable {
                    label: rev.to_owned(),
                    reason,
                })
            }
        };
    }
    let (head_oid, working_tree_oid) =
        integrate::working_tree(root, deadline).map_err(crate::Error::from)?;
    let head = match head_oid {
        Some(oid) => resolve_commit(root, &oid, deadline)?,
        None => None,
    };
    let has_uncommitted = match &head {
        Some(commit) => commit.tree_oid != working_tree_oid,
        None => working_tree_oid != EMPTY_TREE_SHA1,
    };
    Ok(CandidateState::WorkingTree {
        head,
        tree_oid: working_tree_oid,
        has_uncommitted,
    })
}

fn resolve_base(
    root: &Path,
    since_arg: Option<&str>,
    handoff: Option<&ReviewHandoff>,
    deadline: Instant,
    missing: &mut Vec<String>,
) -> Result<BaseState, crate::Error> {
    if let Some(rev) = since_arg {
        let rev = validate_rev(rev)?;
        return match resolve_commit(root, rev, deadline)? {
            Some(commit) => Ok(BaseState::Resolved {
                source: "cli",
                label: rev.to_owned(),
                commit,
            }),
            None => {
                let reason = format!(
                    "reviewed revision {rev:?} does not resolve to a commit in this repository"
                );
                missing.push(reason.clone());
                Ok(BaseState::Unavailable {
                    source: "cli",
                    label: rev.to_owned(),
                    recorded_commit_oid: None,
                    recorded_tree_oid: None,
                    reason,
                })
            }
        };
    }
    if let Some(handoff) = handoff {
        if let Some(commit_oid) = &handoff.commit_oid {
            if let Some(commit) = resolve_commit(root, commit_oid, deadline)? {
                if commit.tree_oid == handoff.tree_oid {
                    return Ok(BaseState::Resolved {
                        source: "handoff",
                        label: handoff.rev_label.clone(),
                        commit,
                    });
                }
                return Ok(BaseState::HandoffTree {
                    source: "handoff",
                    label: handoff.rev_label.clone(),
                    commit_oid: Some(commit.commit_oid),
                    tree_oid: handoff.tree_oid.clone(),
                });
            }
            let reason = format!(
                "previously reviewed commit {} from the last handoff is unavailable in this repository",
                short_oid(commit_oid)
            );
            missing.push(reason.clone());
            return Ok(BaseState::Unavailable {
                source: "handoff",
                label: handoff.rev_label.clone(),
                recorded_commit_oid: Some(commit_oid.clone()),
                recorded_tree_oid: Some(handoff.tree_oid.clone()),
                reason,
            });
        }
        return Ok(BaseState::HandoffTree {
            source: "handoff",
            label: handoff.rev_label.clone(),
            commit_oid: None,
            tree_oid: handoff.tree_oid.clone(),
        });
    }
    let reason =
        "no previously reviewed revision specified (--since) and no prior review handoff recorded"
            .to_owned();
    missing.push(reason.clone());
    Ok(BaseState::Missing { reason })
}

pub(super) fn classify_identity(
    base_commit: Option<&str>,
    base_tree: Option<&str>,
    candidate_commit: Option<&str>,
    candidate_tree: Option<&str>,
    has_uncommitted: bool,
    ancestor: Option<bool>,
    commit_steps: usize,
) -> IdentitySummary {
    let Some(cand_tree) = candidate_tree else {
        return IdentitySummary {
            relation: IdentityRelation::Unavailable,
            commit_changed: None,
            tree_changed: None,
            has_uncommitted,
            summary: "candidate revision is unavailable; cannot compare identity".into(),
        };
    };
    let Some(base_t) = base_tree else {
        return IdentitySummary {
            relation: IdentityRelation::Unavailable,
            commit_changed: None,
            tree_changed: None,
            has_uncommitted,
            summary: "previously reviewed revision is unavailable; showing candidate state only"
                .into(),
        };
    };
    let tree_changed = base_t != cand_tree;
    let commit_changed = match (base_commit, candidate_commit) {
        (Some(a), Some(b)) => Some(a != b),
        _ => None,
    };
    match (commit_changed, tree_changed, has_uncommitted) {
        (Some(false), false, false) => IdentitySummary {
            relation: IdentityRelation::Unchanged,
            commit_changed: Some(false),
            tree_changed: Some(false),
            has_uncommitted: false,
            summary: "commit and tree are unchanged".into(),
        },
        (Some(false), false, true) => IdentitySummary {
            relation: IdentityRelation::Unchanged,
            commit_changed: Some(false),
            tree_changed: Some(false),
            has_uncommitted: true,
            summary: "commit and working-tree content are unchanged since reviewed base (uncommitted changes remain)".into(),
        },
        (Some(false), true, true) => IdentitySummary {
            relation: IdentityRelation::UncommittedChanges,
            commit_changed: Some(false),
            tree_changed: Some(true),
            has_uncommitted: true,
            summary: "HEAD commit unchanged; working tree has uncommitted changes (tree changed)"
                .into(),
        },
        (Some(true), false, _) => IdentitySummary {
            relation: IdentityRelation::CommitRewrittenSameTree,
            commit_changed: Some(true),
            tree_changed: Some(false),
            has_uncommitted,
            summary: "commit changed, tree unchanged (same content identity)".into(),
        },
        (Some(true), true, dirty) if ancestor == Some(true) => IdentitySummary {
            relation: IdentityRelation::Advanced,
            commit_changed: Some(true),
            tree_changed: Some(true),
            has_uncommitted: dirty,
            summary: if dirty {
                "commit advanced with uncommitted working-tree changes".into()
            } else if commit_steps == 0 {
                "commit advanced and tree changed".into()
            } else {
                format!("commit advanced ({commit_steps} commit step(s)) and tree changed")
            },
        },
        (Some(true), true, dirty) => IdentitySummary {
            relation: IdentityRelation::Diverged,
            commit_changed: Some(true),
            tree_changed: Some(true),
            has_uncommitted: dirty,
            summary: if dirty {
                "commit rewritten or diverged, tree changed, and working tree has uncommitted changes"
                    .into()
            } else {
                "commit rewritten or diverged and tree changed".into()
            },
        },
        (None, false, _) => IdentitySummary {
            relation: IdentityRelation::Unchanged,
            commit_changed: None,
            tree_changed: Some(false),
            has_uncommitted,
            summary: "tree unchanged (same content identity)".into(),
        },
        (None, true, dirty) => IdentitySummary {
            relation: if dirty {
                IdentityRelation::UncommittedChanges
            } else {
                IdentityRelation::Diverged
            },
            commit_changed: None,
            tree_changed: Some(true),
            has_uncommitted: dirty,
            summary: "tree changed from previously reviewed tree".into(),
        },
        (Some(false), true, false) => IdentitySummary {
            relation: IdentityRelation::Diverged,
            commit_changed: Some(false),
            tree_changed: Some(true),
            has_uncommitted: false,
            summary: "commit matches, tree differs from previously reviewed tree".into(),
        },
    }
}

fn commit_chain(
    root: &Path,
    base_commit: &str,
    head_commit: &str,
    deadline: Instant,
) -> Result<(Vec<CommitRef>, bool), crate::Error> {
    let range = format!("{base_commit}..{head_commit}");
    let limit_arg = format!("--max-count={}", MAX_COMMIT_STEPS + 1);
    let bytes = git::output(
        root,
        &[
            "rev-list",
            "--reverse",
            "--first-parent",
            &limit_arg,
            &range,
        ],
        deadline,
        256 * 1024,
    )?;
    let text = String::from_utf8(bytes).map_err(|_| "Git rev-list output is not UTF-8")?;
    let oids: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    let truncated = oids.len() > MAX_COMMIT_STEPS;
    if truncated {
        return Ok((Vec::new(), true));
    }
    let mut commits = Vec::with_capacity(oids.len());
    for oid in oids {
        if let Some(commit) = resolve_commit(root, oid, deadline)? {
            commits.push(commit);
        }
    }
    Ok((commits, truncated))
}

struct CommitDeltaResult {
    revisions: Vec<RevisionPoint>,
    deltas: Vec<DeltaStep>,
    steps: usize,
    truncated: bool,
}

fn build_commit_deltas(
    root: &Path,
    base_commit: Option<&str>,
    base_tree: &str,
    head: &CommitRef,
    ancestor: Option<bool>,
    deadline: Instant,
) -> Result<CommitDeltaResult, crate::Error> {
    let empty = BTreeSet::new();
    let mut revisions = Vec::new();
    let mut deltas = Vec::new();
    let mut truncated = false;
    if let Some(base_c) = base_commit
        && base_c != head.commit_oid
        && ancestor == Some(true)
    {
        let (chain, too_long) = commit_chain(root, base_c, &head.commit_oid, deadline)?;
        truncated = too_long;
        let mut prev_commit = Some(base_c.to_owned());
        let mut prev_tree = base_tree.to_owned();
        let step_count = chain.len();
        for (idx, commit) in chain.iter().enumerate() {
            let is_last = idx + 1 == step_count;
            revisions.push(RevisionPoint {
                role: if is_last { "head" } else { "intermediate" },
                label: if is_last {
                    format!("HEAD ({})", short_oid(&commit.commit_oid))
                } else {
                    format!("commit {}", short_oid(&commit.commit_oid))
                },
                commit_oid: Some(commit.commit_oid.clone()),
                tree_oid: commit.tree_oid.clone(),
                subject: Some(commit.subject.clone()),
            });
            let (files, total_files, file_trunc) =
                diff_trees(root, &prev_tree, &commit.tree_oid, &empty, deadline)?;
            deltas.push(DeltaStep {
                kind: "commit",
                label: format!("commit {}", short_oid(&commit.commit_oid)),
                from_commit: prev_commit,
                to_commit: Some(commit.commit_oid.clone()),
                from_tree: prev_tree.clone(),
                to_tree: commit.tree_oid.clone(),
                subject: Some(commit.subject.clone()),
                tree_changed: prev_tree != commit.tree_oid,
                files,
                total_files,
                truncated: file_trunc,
            });
            prev_commit = Some(commit.commit_oid.clone());
            prev_tree = commit.tree_oid.clone();
        }
        if !truncated {
            return Ok(CommitDeltaResult {
                revisions,
                deltas,
                steps: step_count,
                truncated,
            });
        }
    }

    if base_commit != Some(head.commit_oid.as_str()) || base_tree != head.tree_oid {
        revisions.push(RevisionPoint {
            role: "head",
            label: format!("HEAD ({})", short_oid(&head.commit_oid)),
            commit_oid: Some(head.commit_oid.clone()),
            tree_oid: head.tree_oid.clone(),
            subject: Some(head.subject.clone()),
        });
    }
    if base_tree != head.tree_oid && tree_exists(root, base_tree, deadline)? {
        let (files, total_files, file_trunc) =
            diff_trees(root, base_tree, &head.tree_oid, &empty, deadline)?;
        deltas.push(DeltaStep {
            kind: "tree_comparison",
            label: format!(
                "tree {} -> {}",
                short_oid(base_tree),
                short_oid(&head.tree_oid)
            ),
            from_commit: base_commit.map(str::to_owned),
            to_commit: Some(head.commit_oid.clone()),
            from_tree: base_tree.to_owned(),
            to_tree: head.tree_oid.clone(),
            subject: Some(head.subject.clone()),
            tree_changed: true,
            files,
            total_files,
            truncated: file_trunc,
        });
    }
    Ok(CommitDeltaResult {
        revisions,
        deltas,
        steps: 0,
        truncated,
    })
}

/// Compares a previously reviewed revision against the current candidate
/// (working tree by default, or `--to REV`) without modifying Git state.
pub(super) fn compare(
    root: &Path,
    since_arg: Option<&str>,
    to_arg: Option<&str>,
    handoff: Option<&ReviewHandoff>,
    deadline: Instant,
) -> Result<Comparison, crate::Error> {
    let mut missing_evidence = Vec::new();
    let base = resolve_base(root, since_arg, handoff, deadline, &mut missing_evidence)?;
    let candidate = resolve_candidate(root, to_arg, deadline, &mut missing_evidence)?;

    let mut revisions = Vec::new();
    let mut deltas = Vec::new();
    let mut steps_truncated = false;

    if let Some(base_tree) = base.tree_oid() {
        let (label, subject) = match &base {
            BaseState::Resolved { label, commit, .. } => (
                format!("reviewed base ({label})"),
                Some(commit.subject.clone()),
            ),
            BaseState::HandoffTree { label, .. } => (format!("reviewed base ({label})"), None),
            BaseState::Unavailable { label, .. } => {
                (format!("reviewed base ({label}, commit unavailable)"), None)
            }
            BaseState::Missing { .. } => (String::new(), None),
        };
        revisions.push(RevisionPoint {
            role: "reviewed_base",
            label,
            commit_oid: base.commit_oid().map(str::to_owned),
            tree_oid: base_tree.to_owned(),
            subject,
        });
    }

    let ancestor = match (&base, candidate.head_ref()) {
        (BaseState::Resolved { commit: b, .. }, Some(h)) if b.commit_oid != h.commit_oid => {
            Some(is_ancestor(root, &b.commit_oid, &h.commit_oid, deadline)?)
        }
        (BaseState::Resolved { commit: b, .. }, Some(h)) if b.commit_oid == h.commit_oid => {
            Some(true)
        }
        _ => None,
    };

    let mut commit_steps = 0usize;
    if let Some(head) = candidate.head_ref() {
        if let Some(base_tree) = base.tree_oid() {
            let built =
                build_commit_deltas(root, base.commit_oid(), base_tree, head, ancestor, deadline)?;
            revisions.extend(built.revisions);
            deltas.extend(built.deltas);
            commit_steps = built.steps;
            steps_truncated = built.truncated;
        } else {
            revisions.push(RevisionPoint {
                role: "head",
                label: format!("HEAD ({})", short_oid(&head.commit_oid)),
                commit_oid: Some(head.commit_oid.clone()),
                tree_oid: head.tree_oid.clone(),
                subject: Some(head.subject.clone()),
            });
        }
    }

    if let CandidateState::WorkingTree {
        head,
        tree_oid,
        has_uncommitted: true,
    } = &candidate
    {
        let from_tree = head
            .as_ref()
            .map_or(EMPTY_TREE_SHA1, |commit| commit.tree_oid.as_str());
        let untracked = untracked_files(root, deadline)?;
        let (files, total_files, file_trunc) =
            diff_trees(root, from_tree, tree_oid, &untracked, deadline)?;
        revisions.push(RevisionPoint {
            role: "working_tree",
            label: "working tree (uncommitted)".into(),
            commit_oid: None,
            tree_oid: tree_oid.clone(),
            subject: None,
        });
        deltas.push(DeltaStep {
            kind: "working_tree",
            label: "working tree (uncommitted)".into(),
            from_commit: head.as_ref().map(|commit| commit.commit_oid.clone()),
            to_commit: None,
            from_tree: from_tree.to_owned(),
            to_tree: tree_oid.clone(),
            subject: None,
            tree_changed: true,
            files,
            total_files,
            truncated: file_trunc,
        });
    }

    let identity = classify_identity(
        base.commit_oid(),
        base.tree_oid(),
        candidate.commit_oid(),
        candidate.tree_oid(),
        candidate.has_uncommitted(),
        ancestor,
        commit_steps,
    );

    Ok(Comparison {
        base,
        candidate,
        identity,
        revisions,
        deltas,
        steps_truncated,
        missing_evidence,
    })
}
