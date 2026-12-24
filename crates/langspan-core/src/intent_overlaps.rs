//! What a new intent overlaps (issue #715, ADR 0047): the live work of other
//! sessions that shares a path with the paths a session has just declared,
//! in the same repository across its linked worktrees (the scope briefings
//! and `reserve` use). Advisory: the intent is recorded whatever it overlaps.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::sessions::finished;
use crate::shared::{live_lease, related_workspace};
use crate::validate::{current_session, error, normalized_paths, validate_summary};
use crate::{
    BRIEF_HORIZON_MS, Command, CoreError, Decision, Event, Intent, Outcome, Session, State,
};

/// Entries an answer lists; the rest are counted.
pub const MAX_INTENT_OVERLAPS: usize = 8;

/// What kind of live work shares a path with the new intent.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum OverlapKind {
    Intent,
    Admission,
    PromptTarget,
    /// The other intent changes a contract this one changes or reads, or
    /// reads one this one changes (issue #716).
    Contract,
}

/// One other session's live work that shares paths with a new intent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IntentOverlap {
    pub session_id: String,
    pub kind: OverlapKind,
    /// The paths both name, sorted.
    pub paths: Vec<String>,
    /// For kind `contract`: the contracts the other session changes that
    /// this intent changes or reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    /// For kind `contract`: the contracts the other session only reads that
    /// this intent changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    /// The other session's checkout root, when it is not the caller's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// The overlaps of a new intent: newest first, at most `MAX_INTENT_OVERLAPS`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct IntentOverlaps {
    pub entries: Vec<IntentOverlap>,
    /// Entries past the limit.
    #[serde(default, skip_serializing_if = "crate::is_zero")]
    pub omitted: u32,
    /// True when LangSpan has not scanned the caller's checkout yet: only
    /// this checkout's work is listed, not that of its other worktrees.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub worktrees_unavailable: bool,
}

impl IntentOverlaps {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && !self.worktrees_unavailable
    }
}

/// Contracts one intent names at most.
const MAX_INTENT_CONTRACTS: usize = 8;

fn validate_key(key: &str) -> Result<(), CoreError> {
    if key.is_empty()
        || key.len() > 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    {
        return Err(error(
            "invalid_key",
            "A contract key is 1 to 64 lowercase ASCII letters, digits, dots, underscores or hyphens, such as http.api",
        ));
    }
    Ok(())
}

/// The contracts an intent changes and reads, validated, sorted and without
/// repeats; a key named in both is a change.
pub(crate) fn contract_keys(
    changes: &[String],
    reads: &[String],
) -> Result<(Vec<String>, Vec<String>), CoreError> {
    for key in changes.iter().chain(reads) {
        validate_key(key)?;
    }
    let changes: BTreeSet<String> = changes.iter().cloned().collect();
    let reads: BTreeSet<String> = reads
        .iter()
        .filter(|k| !changes.contains(*k))
        .cloned()
        .collect();
    if changes.len() > MAX_INTENT_CONTRACTS || reads.len() > MAX_INTENT_CONTRACTS {
        return Err(error(
            "too_many_contracts",
            "An intent names at most 8 contracts it changes and 8 it reads; name the shared ones",
        ));
    }
    Ok((changes.into_iter().collect(), reads.into_iter().collect()))
}

fn shared<'a>(mine: &BTreeSet<&str>, theirs: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let common: BTreeSet<&str> = theirs
        .into_iter()
        .map(String::as_str)
        .filter(|path| mine.contains(path))
        .collect();
    common.into_iter().map(str::to_owned).collect()
}

/// Other running sessions' work sharing a path with `intent`, as session
/// `me` declares them. Newest first by the other session's last activity.
fn intent_overlaps(state: &State, me: &Session, intent: &Intent, now_ms: u64) -> IntentOverlaps {
    let mine: BTreeSet<&str> = intent.paths.iter().map(String::as_str).collect();
    let scope_unknown = !state.workspace_git.contains_key(&me.workspace_id)
        && !state.scan_failures.contains_key(&me.workspace_id);
    let mut found: Vec<(u64, IntentOverlap)> = Vec::new();
    for peer in state.sessions.values() {
        if peer.session_id == me.session_id
            || peer.generation != state.generation
            || me.parent.as_deref() == Some(peer.session_id.as_str())
            || finished(state, &peer.session_id)
            || !related_workspace(state, &me.workspace_id, &peer.workspace_id)
        {
            continue;
        }
        let worktree = (peer.workspace_id != me.workspace_id)
            .then(|| state.workspaces.get(&peer.workspace_id))
            .flatten()
            .map(|w| w.root.clone());
        let activity = state
            .activity
            .get(&peer.session_id)
            .filter(|a| a.generation == state.generation);
        let seen = activity.map_or(0, |a| a.last_seen_ms());
        let mut push = |kind, paths: Vec<String>, (changes, reads): (Vec<String>, Vec<String>)| {
            if !paths.is_empty() || !changes.is_empty() || !reads.is_empty() {
                found.push((
                    seen,
                    IntentOverlap {
                        session_id: peer.session_id.clone(),
                        kind,
                        paths,
                        changes,
                        reads,
                        worktree: worktree.clone(),
                    },
                ));
            }
        };
        if let Some(theirs) = state
            .intents
            .get(&peer.session_id)
            .filter(|i| i.generation == state.generation && i.unexpired(now_ms))
        {
            push(
                OverlapKind::Intent,
                shared(&mine, &theirs.paths),
                Default::default(),
            );
            let contracts = contract_meetings(&intent.changes, &intent.reads, theirs);
            push(OverlapKind::Contract, Vec::new(), contracts);
        }
        let held = state
            .leases
            .values()
            .filter(|l| l.session_id == peer.session_id && live_lease(state, l, now_ms))
            .flat_map(|l| &l.paths);
        push(
            OverlapKind::Admission,
            shared(&mine, held),
            Default::default(),
        );
        if let Some(targets) = activity
            .and_then(|a| a.prompt_targets.as_ref())
            .filter(|t| now_ms.saturating_sub(t.at_ms) <= BRIEF_HORIZON_MS)
        {
            push(
                OverlapKind::PromptTarget,
                shared(&mine, &targets.paths),
                Default::default(),
            );
        }
    }
    found.sort_by(|(a_seen, a), (b_seen, b)| {
        (b_seen, &a.session_id, a.kind).cmp(&(a_seen, &b.session_id, b.kind))
    });
    let omitted =
        u32::try_from(found.len().saturating_sub(MAX_INTENT_OVERLAPS)).unwrap_or(u32::MAX);
    IntentOverlaps {
        entries: found
            .into_iter()
            .take(MAX_INTENT_OVERLAPS)
            .map(|(_, e)| e)
            .collect(),
        omitted,
        worktrees_unavailable: scope_unknown,
    }
}

/// Where `theirs` meets an intent that changes `my_changes` and reads
/// `my_reads` (issue #716): the contracts `theirs` changes that this one
/// changes or reads, and those `theirs` only reads that this one changes.
/// Two reads never meet.
pub(crate) fn contract_meetings(
    my_changes: &[String],
    my_reads: &[String],
    theirs: &Intent,
) -> (Vec<String>, Vec<String>) {
    let changes = my_changes
        .iter()
        .chain(my_reads)
        .filter(|key| theirs.changes.contains(key))
        .cloned()
        .collect();
    let reads = my_changes
        .iter()
        .filter(|key| theirs.reads.contains(key))
        .cloned()
        .collect();
    (changes, reads)
}

/// The decision for `IntentSet` or `IntentPlan`: the intent, which replaces
/// the session's earlier one, and the live work it overlaps.
pub(crate) fn decide_intent(
    state: &State,
    command: &Command,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let (session_id, paths, summary, ttl_ms, plan) = match command {
        Command::IntentSet {
            session_id,
            paths,
            summary,
            ttl_ms,
        } => (session_id, paths, summary, ttl_ms, None),
        Command::IntentPlan {
            session_id,
            paths,
            summary,
            changes,
            reads,
            parts,
            ttl_ms,
        } => (
            session_id,
            paths,
            summary,
            ttl_ms,
            Some((changes, reads, parts)),
        ),
        _ => return Err(error("internal", "not an intent command")),
    };
    let session = current_session(state, session_id)?;
    validate_summary(summary)?;
    let (changes, reads, parts) = match plan {
        Some((c, r, p)) => {
            let (changes, reads) = contract_keys(c, r)?;
            (changes, reads, crate::typed_parts::clean(p)?)
        }
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    let intent = Intent {
        session_id: session_id.clone(),
        workspace_id: session.workspace_id.clone(),
        paths: normalized_paths(paths)?,
        summary: summary.clone(),
        generation: state.generation,
        expires_at_ms: ttl_ms.map(|ttl| now_ms.saturating_add(ttl)),
        changes,
        reads,
        parts,
    };
    let overlaps = intent_overlaps(state, session, &intent, now_ms);
    let events = (state.intents.get(session_id) != Some(&intent))
        .then(|| Event::IntentSet {
            intent: intent.clone(),
        })
        .into_iter()
        .collect();
    Ok(Decision {
        events,
        outcome: Outcome::Intent { intent, overlaps },
    })
}
