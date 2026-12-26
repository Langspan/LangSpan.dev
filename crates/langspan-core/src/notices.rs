use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::*;
pub(crate) mod delivery;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SymbolRef {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub end_line: u32,
    pub signature: String,
    pub exported: bool,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank_reasons: Option<Vec<RankReason>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependents: Option<Vec<Dependent>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependent_count: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NameRef {
    pub path: String,
    pub name: String,
    pub line: u32,
    pub digest: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GraphCoverage {
    pub indexable_files: u32,
    pub current_files: u32,
    pub partial_files: u32,
    pub scanned: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blind_in_scope: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub scan_running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InterfaceChange {
    pub name: String,
    pub kind: String,
    pub change: String,
    pub before: Option<String>,
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_path: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub private: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_arity: Option<Arity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_arity: Option<Arity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_count: Option<u32>,
}

pub const MAX_DEFINITION_COUNT: u32 = 65_535;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Arity {
    pub min: u32,
    pub max: Option<u32>,
    pub receiver: bool,
}

pub const MAX_ARITY: u32 = 255;

impl Arity {
    pub fn fits(&self, args: u32, member: bool) -> bool {
        let within =
            |extra: u32| args >= self.min + extra && self.max.is_none_or(|max| args <= max + extra);
        within(0) || (self.receiver && !member && within(1))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CallSite {
    pub path: String,
    pub line: u32,
    pub name: String,
    pub args: u32,
    pub member: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CallBreak {
    pub notice_id: String,
    pub call: CallSite,
    pub change: String,
    pub defined_in: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub by_session: String,
    pub before: String,
    pub after: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_name: Option<String>,
    pub before_arity: Option<Arity>,
    pub after_arity: Option<Arity>,
    pub age_ms: u64,
}

pub const MAX_CALL_SITES: usize = 64;
pub(crate) const MAX_CALL_BREAKS: usize = 8;
const SPARE_TOLD: usize = 64;
pub(crate) const BRIEF_INTERFACE_NOTICES: usize = 4;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoticeVia {
    Briefing,
    Admission,
    Alert,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ToldNotice {
    pub notice_id: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub names: BTreeSet<String>,
    pub via: NoticeVia,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InterfaceNotice {
    pub notice_id: String,
    pub workspace_id: String,
    pub path: String,
    pub changes: Vec<InterfaceChange>,
    pub by_session: Option<String>,
    pub at_ms: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InterfaceImpact {
    pub path: String,
    pub by_session: Option<String>,
    pub changes: Vec<InterfaceChange>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: u32,
    pub affected: Vec<String>,
    pub age_ms: u64,
}

pub const INFLIGHT_LINES: usize = 3;
pub const INFLIGHT_BYTES: usize = 600;
pub const INFLIGHT_CANDIDATES: usize = 32;
pub const INFLIGHT_MENTIONS: usize = 4;
pub const MAX_INFLIGHT_TOLD: usize = 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InflightSymbol {
    pub workspace_id: String,
    pub path: String,
    pub name: String,
    pub kind: String,
    pub signature: String,
    pub mentioned_in: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InflightNotice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_key: Option<String>,
    pub path: String,
    pub worktree: String,
    pub session: Option<String>,
    pub name: String,
    pub kind: String,
    pub signature: String,
    pub mentioned_in: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
}

pub fn inflight_told(state: &State, session_id: &str, item: &InflightSymbol) -> bool {
    state
        .activity
        .get(session_id)
        .is_some_and(|activity| activity.inflight_told.contains(&inflight_key(item)))
}

pub(crate) fn inflight_notice(state: &State, item: &InflightSymbol) -> Option<InflightNotice> {
    let workspace = state.workspaces.get(&item.workspace_id)?;
    let session = state
        .activity
        .values()
        .filter(|activity| activity.generation == state.generation)
        .filter(|activity| {
            state
                .sessions
                .get(&activity.session_id)
                .is_some_and(|session| session.workspace_id == item.workspace_id)
        })
        .filter_map(|activity| {
            let touch = activity
                .touched
                .iter()
                .find(|touch| touch.path == item.path)?;
            Some((touch.at_ms, &activity.session_id))
        })
        .max()
        .map(|(_, session)| session.clone());
    Some(InflightNotice {
        output_key: None,
        path: item.path.clone(),
        worktree: workspace.root.clone(),
        session,
        name: item.name.clone(),
        kind: item.kind.clone(),
        signature: item.signature.clone(),
        mentioned_in: item.mentioned_in.clone(),
        renamed_from: item.renamed_from.clone(),
    })
}

const SPARE_NOTICES: usize = 32;

pub const CONTEXT_NAMES: usize = 12;
pub const CONTEXT_DEFINITIONS: u32 = 3;
pub const CONTEXT_FILES: u32 = 5;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NameContext {
    pub name: String,
    pub definitions: Vec<SymbolRef>,
    pub mentioned_in: Vec<String>,
    pub truncated: bool,
    pub definition_count: u32,
}

fn follow_moves(state: &mut State, notice: &InterfaceNotice) {
    for change in &notice.changes {
        let moved = change.evidence.as_deref() == Some(FILE_MOVED);
        let Some(from) = change.before_path.as_ref().filter(|_| moved) else {
            continue;
        };
        for note in state
            .notes
            .get_mut(&notice.workspace_id)
            .into_iter()
            .flatten()
        {
            if let Some(at) = note.paths.iter().position(|path| path == from) {
                note.paths[at].clone_from(&notice.path);
                note.paths.sort();
                note.paths.dedup();
            }
        }
    }
}

const RENAME_EVIDENCE: [&str; 3] = ["same_body", "same_signature", FILE_MOVED];
pub const FILE_MOVED: &str = "file_moved";

pub fn rename_evidence_words(evidence: Option<&str>) -> &'static str {
    match evidence {
        Some("same_body") => " (same body)",
        Some("same_signature") => " (same signature)",
        _ => "",
    }
}

pub(crate) fn validate_rename_record(
    notice: &InterfaceNotice,
    change: &InterfaceChange,
) -> Result<(), CoreError> {
    let renamed = change.change == "renamed";
    let moved = change.evidence.as_deref() == Some(FILE_MOVED);
    let shaped = change
        .before_name
        .as_ref()
        .is_none_or(|name| renamed && *name == change.name)
        && change
            .evidence
            .as_deref()
            .is_none_or(|evidence| renamed && RENAME_EVIDENCE.contains(&evidence))
        && match &change.before_path {
            Some(path) => moved && *path != notice.path,
            None => !moved,
        }
        && (!change.private || moved);
    if !shaped {
        return Err(error(
            "invalid_notice",
            "A rename's `before_name` is its name, its `evidence` is `same_body`, `same_signature` or `file_moved`, and only `file_moved` has a `before_path`, another file than the notice's, or is `private`",
        ));
    }
    if let Some(path) = &change.before_path {
        validate_relative_path(path)?;
    }
    Ok(())
}

pub fn is_graph_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    (3..=64).contains(&bytes.len())
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

pub fn validate_graph_context(names: &[String], limit: u32) -> Result<(), CoreError> {
    let distinct: BTreeSet<&String> = names.iter().collect();
    if names.is_empty()
        || names.len() > CONTEXT_NAMES
        || distinct.len() != names.len()
        || !names.iter().all(|name| is_graph_name(name))
        || !(1..=CONTEXT_DEFINITIONS).contains(&limit)
    {
        return Err(error(
            "invalid_graph_context",
            "Ask about 1 to 12 distinct names, each 3 to 64 ASCII letters, digits or underscores not starting with a digit, with a limit of 1 to 3 definitions per name",
        ));
    }
    Ok(())
}

pub(crate) fn validate_told(
    notice_ids: &[String],
    names: &BTreeSet<String>,
    via: NoticeVia,
) -> Result<(), CoreError> {
    let (most, message) = match via {
        NoticeVia::Alert => (MAX_CALL_BREAKS, "An alert names 1 to 8 interface notices"),
        _ => (
            BRIEF_INTERFACE_NOTICES,
            "A delivery tells 1 to 4 interface notices",
        ),
    };
    if notice_ids.is_empty() || notice_ids.len() > most {
        return Err(error("invalid_told", message));
    }
    if names.iter().any(|name| name.is_empty() || name.len() > 128) {
        return Err(error("invalid_told", "A told name has 1 to 128 bytes"));
    }
    notice_ids.iter().try_for_each(|id| validate_request_id(id))
}

pub(crate) fn validate_arity(arity: &Arity) -> Result<(), CoreError> {
    if arity.min > MAX_ARITY
        || arity
            .max
            .is_some_and(|max| max < arity.min || max > MAX_ARITY)
    {
        return Err(error(
            "invalid_notice",
            "A parameter count is at most 255, and its minimum is at most its maximum",
        ));
    }
    Ok(())
}

pub(crate) fn live_session(state: &State, peer: &str) -> bool {
    state
        .sessions
        .get(peer)
        .is_some_and(|session| session.generation == state.generation)
        && state
            .session_liveness
            .get(peer)
            .is_none_or(|liveness| liveness.status != LivenessStatus::Exited)
        && state
            .activity
            .get(peer)
            .is_none_or(|activity| !activity.ended)
}

pub fn validate_calls(calls: &[CallSite]) -> Result<(), CoreError> {
    let invalid = || {
        error(
            "invalid_calls",
            "A write check names 1 to 64 calls, each in a workspace-relative path, on a line from 1 to 2000000, a name of 1 to 128 bytes without control characters, and at most 255 arguments",
        )
    };
    if calls.is_empty() || calls.len() > MAX_CALL_SITES {
        return Err(invalid());
    }
    for call in calls {
        validate_relative_path(&call.path).map_err(|_| invalid())?;
        if !(1..=2_000_000).contains(&call.line) || !call_name(&call.name) || call.args > MAX_ARITY
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(crate) fn call_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Uncommitted,
    Unmerged,
    Merged,
}

pub type Standings = BTreeMap<(String, String), Standing>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingQuestion {
    pub workspace_id: String,
    pub notice_id: String,
    pub path: String,
}

pub fn standing_questions(
    state: &State,
    session_id: &str,
    calls: &[CallSite],
    now_ms: u64,
) -> Result<Vec<StandingQuestion>, CoreError> {
    validate_calls(calls)?;
    let own = &current_session(state, session_id)?.workspace_id;
    let mut questions: Vec<StandingQuestion> = Vec::new();
    for (notice, change, _) in alertable(state, session_id, now_ms, None)? {
        let asked = questions.iter().any(|question| {
            question.workspace_id == notice.workspace_id && question.notice_id == notice.notice_id
        });
        if notice.workspace_id == *own
            || asked
            || !calls.iter().any(|call| call.name == change.name)
        {
            continue;
        }
        questions.push(StandingQuestion {
            workspace_id: notice.workspace_id.clone(),
            notice_id: notice.notice_id.clone(),
            path: notice.path.clone(),
        });
    }
    Ok(questions)
}

fn alertable<'a>(
    state: &'a State,
    session_id: &str,
    now_ms: u64,
    standings: Option<&Standings>,
) -> Result<Vec<(&'a InterfaceNotice, &'a InterfaceChange, &'a str)>, CoreError> {
    let me = current_session(state, session_id)?;
    let alerted: Vec<&ToldNotice> = told_notices(state, session_id)
        .filter(|told| told.via == NoticeVia::Alert)
        .collect();
    let live = |peer: &str| live_session(state, peer);
    let mut found = Vec::new();
    let own = state.interface_notices.get(&me.workspace_id);
    let others = state
        .interface_notices
        .iter()
        .filter(|(workspace_id, _)| {
            **workspace_id != me.workspace_id
                && related_workspace(state, &me.workspace_id, workspace_id)
        })
        .map(|(_, notices)| notices);
    for notice in own.into_iter().chain(others).flatten() {
        let Some(peer) = notice.by_session.as_deref() else {
            continue;
        };
        let standing = if notice.workspace_id == me.workspace_id {
            Some(Standing::Uncommitted)
        } else {
            match standings {
                None => Some(Standing::Unmerged),
                Some(standings) => standings
                    .get(&(notice.workspace_id.clone(), notice.notice_id.clone()))
                    .copied(),
            }
        };
        let committed = match standing {
            Some(Standing::Merged) => continue,
            Some(Standing::Unmerged) => true,
            Some(Standing::Uncommitted) | None => false,
        };
        if peer == session_id
            || (!committed
                && (now_ms.saturating_sub(notice.at_ms) > BRIEF_HORIZON_MS || !live(peer)))
        {
            continue;
        }
        for change in &notice.changes {
            let alerts = match change.change.as_str() {
                "signature_changed" => change.after_arity.is_some(),
                "renamed" => change.after_name.is_some(),
                "removed" => true,
                _ => false,
            };
            if alerts
                && matches!(change.kind.as_str(), "function" | "method")
                && !alerted.iter().any(|told| told.tells(notice, change))
            {
                found.push((notice, change, peer));
            }
        }
    }
    Ok(found)
}

pub fn call_candidates(
    state: &State,
    session_id: &str,
    calls: &[CallSite],
    standings: &Standings,
    now_ms: u64,
) -> Result<BTreeMap<String, BTreeSet<(String, String)>>, CoreError> {
    validate_calls(calls)?;
    let mut candidates: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for (notice, change, _) in alertable(state, session_id, now_ms, Some(standings))? {
        if calls.iter().any(|call| call.name == change.name) {
            candidates
                .entry(notice.workspace_id.clone())
                .or_default()
                .extend(
                    [&change.name]
                        .into_iter()
                        .chain(&change.after_name)
                        .map(|name| (name.clone(), notice.path.clone())),
                );
        }
    }
    Ok(candidates)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexedNames {
    pub definitions: Vec<SymbolRef>,
    pub complete: bool,
}

pub fn call_breaks(
    state: &State,
    session_id: &str,
    calls: &[CallSite],
    standings: &Standings,
    current: &BTreeMap<String, IndexedNames>,
    now_ms: u64,
) -> Result<Vec<CallBreak>, CoreError> {
    validate_calls(calls)?;
    let own_workspace = &current_session(state, session_id)?.workspace_id;
    let mut breaks = Vec::new();
    for (notice, change, peer) in alertable(state, session_id, now_ms, Some(standings))? {
        let Some(indexed) = current.get(&notice.workspace_id) else {
            continue;
        };
        let gone = |name: &str| {
            indexed.complete && !indexed.definitions.iter().any(|symbol| symbol.name == name)
        };
        let holds = |path: &str, name: &str, signature: &str| {
            indexed.definitions.iter().any(|symbol| {
                symbol.path == path && symbol.name == name && symbol.signature == signature
            })
        };
        let worktree = (notice.workspace_id != *own_workspace)
            .then(|| state.workspaces.get(&notice.workspace_id))
            .flatten()
            .map(|workspace| workspace.root.clone());
        let after = change.after.as_deref().unwrap_or("");
        let fit: Option<Arity> = match change.change.as_str() {
            "signature_changed" => match change.after_arity {
                Some(arity) if holds(&notice.path, &change.name, after) => Some(arity),
                _ => continue,
            },
            "renamed" => match &change.after_name {
                Some(to) if holds(&notice.path, to, after) && gone(&change.name) => None,
                _ => continue,
            },
            "removed" if gone(&change.name) => None,
            _ => continue,
        };
        for call in calls.iter().filter(|call| {
            call.name == change.name && fit.is_none_or(|arity| !arity.fits(call.args, call.member))
        }) {
            if breaks.len() == MAX_CALL_BREAKS {
                return Ok(breaks);
            }
            breaks.push(CallBreak {
                notice_id: notice.notice_id.clone(),
                call: call.clone(),
                change: change.change.clone(),
                defined_in: notice.path.clone(),
                worktree: worktree.clone(),
                by_session: peer.to_owned(),
                before: change.before.clone().unwrap_or_default(),
                after: after.to_owned(),
                after_name: change.after_name.clone(),
                before_arity: change.before_arity,
                after_arity: change.after_arity,
                age_ms: now_ms.saturating_sub(notice.at_ms),
            });
        }
    }
    Ok(breaks)
}

pub(crate) fn decide_acknowledge_interface(
    state: &State,
    session_id: &str,
    notice_ids: &[String],
    names: &BTreeSet<String>,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    validate_told(notice_ids, names, NoticeVia::Alert)?;
    Ok(Decision {
        events: vec![Event::InterfaceAlerted {
            session_id: session_id.to_owned(),
            notice_ids: notice_ids.to_vec(),
            names: names.clone(),
        }],
        outcome: Outcome::InterfaceAcknowledged {
            session_id: session_id.to_owned(),
            notice_ids: notice_ids.to_vec(),
        },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_observe_interface(
    state: &State,
    workspace_id: &String,
    path: &String,
    (changes, unwatched): (&Vec<InterfaceChange>, bool),
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    let notice = InterfaceNotice {
        notice_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        path: path.clone(),
        changes: changes.clone(),
        by_session: (!unwatched)
            .then(|| {
                let workspace = WorkspaceId::from(workspace_id.as_str());
                delivery::interface_change_author(state, &workspace, path, now_ms)
            })
            .flatten(),
        at_ms: now_ms,
        generation: state.generation,
    };
    validate_notice(&notice)?;
    Ok(Decision {
        events: vec![Event::InterfaceChanged {
            notice: notice.clone(),
        }],
        outcome: Outcome::InterfaceObserved { notice },
    })
}

pub(crate) fn apply_interface_changed(
    state: &mut State,
    notice: &InterfaceNotice,
) -> Result<(), CoreError> {
    validate_notice(notice)?;
    validate_known_workspace(state, &notice.workspace_id)?;
    follow_moves(state, notice);
    let mut held = notice.clone();
    held.changes
        .retain(|change| change.change != "added" && !change.private);
    if !held.changes.is_empty() {
        let notices = state
            .interface_notices
            .entry(notice.workspace_id.clone())
            .or_default();
        if let Some(at) = notices
            .iter()
            .position(|older| older.path == held.path && older.by_session == held.by_session)
        {
            let mut older = notices.remove(at);
            if held.at_ms.saturating_sub(older.at_ms) <= BRIEF_HORIZON_MS {
                let of = |change: &InterfaceChange| (change.name.clone(), change.kind.clone());
                let newer: BTreeSet<_> = held.changes.iter().map(of).collect();
                older.changes.retain(|change| !newer.contains(&of(change)));
                held.changes.append(&mut older.changes);
            }
        }
        notices.insert(0, held);
        drop_unowed(notices, SPARE_NOTICES, |notice| {
            (notice.generation, notice.at_ms)
        });
    }
    Ok(())
}

pub(crate) fn apply_told(state: &mut State, event: &Event) -> Result<(), CoreError> {
    let (session_id, notice_ids, names, via) = match event {
        Event::InterfaceAlerted {
            session_id,
            notice_ids,
            names,
        } => (session_id, notice_ids, names, NoticeVia::Alert),
        Event::InterfaceNoticesTold {
            session_id,
            notice_ids,
            names,
            via,
        } => (session_id, notice_ids, names, *via),
        _ => return Err(error("invalid_event", "Not an event of told changes")),
    };
    current_session(state, session_id)?;
    validate_told(notice_ids, names, via)
        .map_err(|failure| error("invalid_event", &failure.message))?;
    let held: BTreeSet<String> = (state.interface_notices.values().flatten())
        .map(|notice| notice.notice_id.clone())
        .collect();
    let told = &mut activity_mut(state, session_id).notices_told;
    for id in notice_ids.iter().rev() {
        let mut names = names.clone();
        if let Some(at) = (told.iter()).position(|told| told.notice_id == *id && told.via == via) {
            let before = told.remove(at).names;
            if before.is_empty() || names.is_empty() {
                names.clear();
            } else {
                names.extend(before);
            }
        }
        let notice_id = id.clone();
        told.insert(
            0,
            ToldNotice {
                notice_id,
                names,
                via,
            },
        );
    }
    let mut index = 0;
    told.retain(|told| {
        index += 1;
        index <= SPARE_TOLD || held.contains(&told.notice_id)
    });
    Ok(())
}

#[allow(clippy::ptr_arg)]
pub(crate) fn apply_inflight_delivered(
    state: &mut State,
    session_id: &String,
    keys: &Vec<String>,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    if keys.is_empty()
        || keys.len() > INFLIGHT_LINES
        || keys
            .iter()
            .any(|key| key.is_empty() || key.len() > 64 || !key.is_ascii())
    {
        return Err(error(
            "invalid_event",
            "A delivery names 1 to 3 in-flight keys of at most 64 ASCII bytes",
        ));
    }
    let told = &mut activity_mut(state, session_id).inflight_told;
    told.retain(|held| !keys.contains(held));
    for key in keys.iter().rev() {
        told.insert(0, key.clone());
    }
    told.truncate(MAX_INFLIGHT_TOLD);
    Ok(())
}
