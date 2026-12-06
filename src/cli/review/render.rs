//! Human-readable and JSON rendering for `langspan review`.

use super::git_delta::{BaseState, CandidateState, DeltaStep, IdentitySummary, short_oid};
use super::store::{Concern, ReviewHandoff};
use serde::Serialize;
use std::fmt::Write as _;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum ChecksSource {
    Coordinator { workspaces: Vec<String> },
    Unavailable { detail: String },
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReviewCheck {
    pub(super) check_id: String,
    pub(super) workspace_id: String,
    pub(super) name: String,
    pub(super) command: String,
    pub(super) outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) exit_code: Option<i32>,
    pub(super) tree_oid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) head_oid: Option<String>,
    pub(super) duration_ms: u64,
    pub(super) recorded_ms: u64,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) changed_since: bool,
    pub(super) applies_to_candidate: bool,
    pub(super) matched_revisions: Vec<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct WorkspaceHandoff {
    pub(super) workspace_id: String,
    pub(super) message_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) from: Option<String>,
    pub(super) text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReviewView {
    pub(super) repository_root: String,
    pub(super) base: BaseState,
    pub(super) candidate: CandidateState,
    pub(super) identity: IdentitySummary,
    pub(super) deltas: Vec<DeltaStep>,
    #[serde(skip_serializing_if = "is_false")]
    pub(super) steps_truncated: bool,
    pub(super) checks_source: ChecksSource,
    pub(super) checks: Vec<ReviewCheck>,
    pub(super) missing_evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) handoff: Option<ReviewHandoff>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) workspace_handoffs: Vec<WorkspaceHandoff>,
    pub(super) unresolved_concerns: Vec<Concern>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) resolved_concerns: Vec<Concern>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct HandoffRecorded {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) receipt: Option<std::path::PathBuf>,
    pub(super) handoff: ReviewHandoff,
    pub(super) added_concerns: Vec<Concern>,
    pub(super) unresolved_concerns: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ConcernResolved {
    pub(super) concern: Concern,
}

fn format_base(out: &mut String, base: &BaseState) {
    match base {
        BaseState::Resolved {
            source,
            label,
            commit,
        } => {
            let _ = writeln!(
                out,
                "Reviewed base ({source}, {label}): commit {}  tree {}  {:?}",
                commit.commit_oid, commit.tree_oid, commit.subject
            );
        }
        BaseState::HandoffTree {
            source,
            label,
            commit_oid,
            tree_oid,
        } => {
            let commit_part = commit_oid
                .as_deref()
                .map_or("none".to_owned(), str::to_owned);
            let _ = writeln!(
                out,
                "Reviewed base ({source}, {label}): commit {commit_part}  tree {tree_oid}"
            );
        }
        BaseState::Unavailable {
            source,
            label,
            recorded_commit_oid,
            recorded_tree_oid,
            reason,
        } => {
            let mut extra = String::new();
            if let Some(commit) = recorded_commit_oid {
                let _ = write!(&mut extra, "  recorded commit {commit}");
            }
            if let Some(tree) = recorded_tree_oid {
                let _ = write!(&mut extra, "  recorded tree {tree}");
            }
            let _ = writeln!(
                out,
                "Reviewed base ({source}, {label}): unavailable ({reason}){extra}"
            );
        }
        BaseState::Missing { reason } => {
            let _ = writeln!(out, "Reviewed base: missing ({reason})");
        }
    }
}

fn format_candidate(out: &mut String, candidate: &CandidateState) {
    match candidate {
        CandidateState::WorkingTree {
            head,
            tree_oid,
            has_uncommitted,
        } => {
            if let Some(commit) = head {
                if *has_uncommitted {
                    let _ = writeln!(
                        out,
                        "Candidate (working tree): uncommitted changes on HEAD {} (HEAD tree {})  working tree {}",
                        commit.commit_oid, commit.tree_oid, tree_oid
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "Candidate (working tree, clean): commit {}  tree {}  {:?}",
                        commit.commit_oid, tree_oid, commit.subject
                    );
                }
            } else {
                let _ = writeln!(
                    out,
                    "Candidate (working tree, unborn HEAD): working tree {tree_oid}"
                );
            }
        }
        CandidateState::Committed { label, commit } => {
            let _ = writeln!(
                out,
                "Candidate ({label}): commit {}  tree {}  {:?}",
                commit.commit_oid, commit.tree_oid, commit.subject
            );
        }
        CandidateState::Unavailable { label, reason } => {
            let _ = writeln!(out, "Candidate ({label}): unavailable ({reason})");
        }
    }
}

fn format_deltas(out: &mut String, deltas: &[DeltaStep], steps_truncated: bool) {
    let _ = writeln!(out, "\nDeltas:");
    if steps_truncated {
        let _ = writeln!(out, "  More than 64 commits. Showing the net tree change.");
    }
    if deltas.is_empty() {
        let _ = writeln!(out, "  (none)");
        return;
    }
    for (idx, step) in deltas.iter().enumerate() {
        let step_num = idx + 1;
        let subject_part = step
            .subject
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!("  {s:?}"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "  {step_num}. [{}] {}  tree {} -> {}  ({} file(s)){}",
            step.kind,
            step.label,
            short_oid(&step.from_tree),
            short_oid(&step.to_tree),
            step.total_files,
            subject_part
        );
        for file in &step.files {
            let untracked = if file.untracked { " (untracked)" } else { "" };
            if let Some(old) = &file.old_path {
                let _ = writeln!(
                    out,
                    "     {}  {old} -> {}{untracked}",
                    file.status, file.path
                );
            } else {
                let _ = writeln!(out, "     {}  {}{untracked}", file.status, file.path);
            }
        }
        if step.truncated {
            let more = step.total_files.saturating_sub(step.files.len());
            let _ = writeln!(out, "     ... and {more} more file(s)");
        }
    }
}

fn format_checks(out: &mut String, source: &ChecksSource, checks: &[ReviewCheck]) {
    let _ = writeln!(out, "\nChecks (tree-bound):");
    match source {
        ChecksSource::Unavailable { detail } => {
            let _ = writeln!(out, "  Unavailable: {detail}");
        }
        ChecksSource::Coordinator { workspaces } if workspaces.is_empty() => {
            let _ = writeln!(out, "  No matching workspace registered in coordinator.");
        }
        ChecksSource::Coordinator { .. } if checks.is_empty() => {
            let _ = writeln!(out, "  No recorded checks match any tree in this review.");
        }
        ChecksSource::Coordinator { .. } => {
            for check in checks {
                let outcome = match check.exit_code {
                    Some(code) => format!("{} (exit {code})", check.outcome),
                    None => check.outcome.to_owned(),
                };
                let applies = if check.applies_to_candidate {
                    "applies to candidate tree"
                } else {
                    "earlier tree only (does NOT match candidate tree)"
                };
                let matched = if check.matched_revisions.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", check.matched_revisions.join(", "))
                };
                let _ = writeln!(
                    out,
                    "  - {} {:?}: {}  tree {}  ({} ms) — {}{}",
                    check.name,
                    check.command,
                    outcome,
                    check.tree_oid,
                    check.duration_ms,
                    applies,
                    matched
                );
            }
        }
    }
}

fn format_handoff_and_concerns(out: &mut String, view: &ReviewView) {
    let _ = writeln!(out, "\nReviewer handoff (data from previous reviewer):");
    match &view.handoff {
        Some(handoff) => {
            let commit_part = handoff
                .commit_oid
                .as_deref()
                .map_or("none".to_owned(), |oid| short_oid(oid).to_owned());
            let _ = writeln!(
                out,
                "  At {} (commit {commit_part}, tree {}): {:?}",
                handoff.rev_label,
                short_oid(&handoff.tree_oid),
                handoff.summary
            );
            if let Some(checking) = &handoff.checking_for {
                let _ = writeln!(out, "  Checking for: {:?}", checking);
            }
            if let Some(unverified) = &handoff.unverified {
                let _ = writeln!(out, "  Unverified: {:?}", unverified);
            }
        }
        None => {
            let _ = writeln!(out, "  No review handoff recorded yet.");
        }
    }
    for msg in &view.workspace_handoffs {
        let sender = msg.from.as_deref().unwrap_or("owner");
        let _ = writeln!(
            out,
            "  Workspace handoff {} ({}, from {}): {:?}",
            msg.message_id, msg.workspace_id, sender, msg.text
        );
    }

    let _ = writeln!(out, "\nUnresolved concerns:");
    if view.unresolved_concerns.is_empty() {
        let _ = writeln!(out, "  (none)");
    } else {
        for concern in &view.unresolved_concerns {
            let _ = writeln!(
                out,
                "  - {} [unresolved, recorded on tree {}]: {:?}",
                concern.id,
                short_oid(&concern.recorded_tree_oid),
                concern.text
            );
        }
    }

    if !view.resolved_concerns.is_empty() {
        let _ = writeln!(out, "\nResolved concerns:");
        for concern in &view.resolved_concerns {
            if let Some(res) = &concern.resolution {
                let detail = match (&res.evidence, &res.note) {
                    (Some(ev), Some(note)) => format!("evidence {ev:?}; note {note:?}"),
                    (Some(ev), None) => format!("evidence {ev:?}"),
                    (None, Some(note)) => format!("note {note:?}"),
                    (None, None) => String::new(),
                };
                let _ = writeln!(
                    out,
                    "  - {} [{}]: {:?} ({detail})",
                    concern.id,
                    res.disposition.as_str(),
                    concern.text
                );
            }
        }
    }
}

pub(super) fn render_view(view: &ReviewView) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Review comparison (read-only) for {}",
        view.repository_root
    );
    format_base(&mut out, &view.base);
    format_candidate(&mut out, &view.candidate);
    let _ = writeln!(out, "Identity: {}", view.identity.summary);
    format_deltas(&mut out, &view.deltas, view.steps_truncated);
    format_checks(&mut out, &view.checks_source, &view.checks);
    if !view.missing_evidence.is_empty() {
        let _ = writeln!(out, "\nMissing evidence:");
        for item in &view.missing_evidence {
            let _ = writeln!(out, "  - {item}");
        }
    }
    format_handoff_and_concerns(&mut out, view);
    out
}

pub(super) fn render_handoff_recorded(recorded: &HandoffRecorded) -> String {
    let mut out = String::new();
    if let Some(path) = &recorded.receipt {
        let _ = writeln!(out, "Landing submission receipt: {}", path.display());
    }
    let commit_part = recorded
        .handoff
        .commit_oid
        .as_deref()
        .map_or("none".to_owned(), str::to_owned);
    let _ = writeln!(
        out,
        "Recorded review handoff at {} (commit {commit_part}, tree {}).",
        recorded.handoff.rev_label, recorded.handoff.tree_oid
    );
    let _ = writeln!(out, "Summary: {:?}", recorded.handoff.summary);
    if let Some(checking) = &recorded.handoff.checking_for {
        let _ = writeln!(out, "Checking for: {:?}", checking);
    }
    if let Some(unverified) = &recorded.handoff.unverified {
        let _ = writeln!(out, "Unverified: {:?}", unverified);
    }
    for concern in &recorded.added_concerns {
        let _ = writeln!(out, "Added concern {}: {:?}", concern.id, concern.text);
    }
    let _ = writeln!(
        out,
        "Unresolved concerns carried forward: {}.",
        recorded.unresolved_concerns
    );
    out
}

pub(super) fn render_concern_resolved(resolved: &ConcernResolved) -> String {
    let mut out = String::new();
    let concern = &resolved.concern;
    if let Some(res) = &concern.resolution {
        let _ = writeln!(
            out,
            "Resolved concern {} as {}: {:?}",
            concern.id,
            res.disposition.as_str(),
            concern.text
        );
        if let Some(evidence) = &res.evidence {
            let _ = writeln!(out, "Evidence: {:?}", evidence);
        }
        if let Some(note) = &res.note {
            let _ = writeln!(out, "Note: {:?}", note);
        }
    }
    out
}
