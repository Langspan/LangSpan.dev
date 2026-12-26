#![allow(clippy::ptr_arg)]

pub(crate) mod activity;
mod adoptable;
pub(crate) mod lifecycle;
pub(crate) mod process;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    CONTEXT_DEFINITIONS, CONTEXT_NAMES, Command, CoreError, Decision, Event, KnownVersions,
    Outcome, State, ToldNotice, activity_mut, current_session, error, is_false, is_gone,
    is_zero_u64, kept_prompt, known_session, normalized_workspace_links, prompt_target_paths,
    told_by_briefing, validate_canonical_paths, validate_failure, validate_id,
    validate_prompt_summary, validate_request_id, validate_session_registration, validate_summary,
    validate_told, validate_workspace, validate_workspace_link_targets, workspaces,
};
use crate::{SessionId, TouchedPath};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub workspace_id: String,
    pub root: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified_overlaps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub last_contact_wall_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_origin_ms: Option<u64>,
    pub workspace_id: String,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub headless: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_token: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LivenessStatus {
    Alive,
    Exited,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionLiveness {
    pub session_id: String,
    pub process: ProcessIdentity,
    pub status: LivenessStatus,
    pub observed_at_ms: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub session_id: String,
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub summary: String,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
}

impl Intent {
    pub(crate) fn unexpired(&self, now_ms: u64) -> bool {
        self.expires_at_ms.is_none_or(|deadline| now_ms < deadline)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ToolIdentity {
    pub operation_id: String,
    pub source: String,
    pub tool: String,
    pub input_digest: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionActivity {
    pub session_id: String,
    pub generation: u64,
    pub last_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits_observed_unadmitted: Option<u32>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub last_hook_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touched: Vec<TouchedPath>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wrote_symbols: BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "KnownVersions::is_empty")]
    pub known: KnownVersions,
    #[serde(default, skip_serializing_if = "is_false")]
    pub forgot: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub told: Vec<u64>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub told_at_ms: u64,
    #[serde(default, skip_serializing_if = "ContextUse::is_empty")]
    pub context: ContextUse,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices_told: Vec<ToldNotice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inflight_told: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_targets: Option<PromptTargets>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line_digests: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

pub const MAX_TOLD: usize = 256;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ContextUse {
    pub turns: u64,
    pub bytes: u64,
    #[serde(default)]
    pub largest_turn_bytes: u64,
    #[serde(default)]
    pub turn_bytes: u64,
}

pub const BYTES_PER_TOKEN: u64 = 4;

pub(crate) const MAX_CONTEXT_RECORD_BYTES: u64 = 1024 * 1024;

impl ContextUse {
    pub fn is_empty(&self) -> bool {
        self.turns == 0 && self.bytes == 0
    }
    fn add(&mut self, bytes: u64, turn: bool) {
        if turn {
            self.turns = self.turns.saturating_add(1);
            self.turn_bytes = 0;
        }
        self.bytes = self.bytes.saturating_add(bytes);
        self.turn_bytes = self.turn_bytes.saturating_add(bytes);
        self.largest_turn_bytes = self.largest_turn_bytes.max(self.turn_bytes);
    }
    pub fn bytes_per_turn(&self) -> u64 {
        self.bytes.checked_div(self.turns).unwrap_or(0)
    }
    pub fn estimated_tokens(bytes: u64) -> u64 {
        bytes.div_ceil(BYTES_PER_TOKEN)
    }
}

impl SessionActivity {
    pub(crate) fn last_seen_ms(&self) -> u64 {
        self.last_ms.max(self.last_hook_ms)
    }
}

pub const SESSION_SEEN_INTERVAL_MS: u64 = 30 * 1000;

pub fn acting_session(command: &Command) -> Option<&str> {
    match command {
        Command::SessionRegister { session_id, .. }
        | Command::ObserveSessionLiveness { session_id, .. }
        | Command::SessionResume { session_id, .. }
        | Command::IntentSet { session_id, .. }
        | Command::IntentEnd { session_id }
        | Command::Admit { session_id, .. }
        | Command::AdmitExpected { session_id, .. }
        | Command::AdmitTool { session_id, .. }
        | Command::ObserveSource { session_id, .. }
        | Command::ConfirmMessageOutput { session_id, .. }
        | Command::Handoff { session_id, .. }
        | Command::RecordRefusal { session_id, .. }
        | Command::RecordWait { session_id, .. }
        | Command::CheckCalls { session_id, .. }
        | Command::Complete { session_id, .. }
        | Command::Observe { session_id, .. }
        | Command::ObserveTool { session_id, .. }
        | Command::SessionPrompt { session_id, .. }
        | Command::SetPromptTargets { session_id, .. }
        | Command::SessionStop { session_id, .. }
        | Command::ObserveToolBatch { session_id, .. }
        | Command::Adopt { session_id, .. }
        | Command::Brief {
            session_id,
            deliver: true,
            ..
        } => Some(session_id),
        _ => None,
    }
}

pub fn session_seen_due(state: &State, session_id: &str, now_ms: u64) -> bool {
    if current_session(state, session_id).is_err() {
        return false;
    }
    let activity = state
        .activity
        .get(session_id)
        .filter(|activity| activity.generation == state.generation);
    if activity.is_some_and(|activity| activity.ended) {
        return true;
    }
    let last = activity.map_or(0, |activity| activity.last_hook_ms);
    last == 0 || now_ms.saturating_sub(last) >= SESSION_SEEN_INTERVAL_MS
}

pub const MAX_PROMPT_LINES: usize = 32;
pub(crate) const MAX_PROMPT_LINE_DIGEST: usize = 64;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PromptTargets {
    pub paths: Vec<String>,
    pub at_ms: u64,
}

pub const MAX_PROMPT_TARGETS: usize = CONTEXT_NAMES * CONTEXT_DEFINITIONS as usize;

pub const MAX_PROMPT_SUMMARY_BYTES: usize = 512;
pub const MAX_INTENT_SUMMARY_BYTES: usize = 2048;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdoptReason {
    Handoff { message_id: String },
    SameTask {},
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Adoption {
    pub from: String,
    pub session_id: String,
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<AdoptReason>,
    pub at_ms: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeftWork {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

const BRIEF_LEFT_WORK: usize = 4;

fn validate_line_digests(digests: &[String]) -> Result<(), CoreError> {
    if digests.len() > MAX_PROMPT_LINES
        || digests.iter().any(|digest| {
            digest.is_empty()
                || digest.len() > MAX_PROMPT_LINE_DIGEST
                || !digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
    {
        return Err(error(
            "invalid_line_digests",
            &format!(
                "Prompt line digests are at most {MAX_PROMPT_LINES} lower-case hex strings of 1 to {MAX_PROMPT_LINE_DIGEST} characters"
            ),
        ));
    }
    Ok(())
}

fn shared_prompt_lines(state: &State, session_id: &str, digests: &[String]) -> u32 {
    let Some(me) = state.sessions.get(session_id) else {
        return 0;
    };
    let repository = |workspace_id: &str| {
        state
            .workspace_git
            .get(workspace_id)
            .map(|git| git.repository_id.as_str())
    };
    let mine = repository(&me.workspace_id);
    state
        .sessions
        .values()
        .filter(|peer| peer.session_id != session_id && peer.generation == state.generation)
        .filter(|peer| {
            peer.workspace_id == me.workspace_id
                || (mine.is_some() && repository(&peer.workspace_id) == mine)
        })
        .filter(|peer| {
            state
                .session_liveness
                .get(&peer.session_id)
                .is_none_or(|liveness| liveness.status != LivenessStatus::Exited)
        })
        .filter_map(|peer| state.activity.get(&peer.session_id))
        .filter(|activity| activity.generation == state.generation && !activity.ended)
        .map(|activity| {
            digests
                .iter()
                .zip(&activity.line_digests)
                .take_while(|(mine, theirs)| mine == theirs)
                .count()
        })
        .max()
        .unwrap_or(0) as u32
}

pub(crate) fn finished(state: &State, session_id: &str) -> bool {
    state
        .activity
        .get(session_id)
        .is_some_and(|activity| activity.ended)
        || state
            .session_liveness
            .get(session_id)
            .is_some_and(|liveness| liveness.status == LivenessStatus::Exited)
}

pub const MAX_LEFT: usize = 64;

pub(crate) fn adopt(state: &State, command: &Command, now_ms: u64) -> Result<Decision, CoreError> {
    let Command::Adopt {
        session_id,
        from,
        same_task,
    } = command
    else {
        return Err(error("internal", "not an adoption"));
    };
    let (session_id, from) = (session_id.as_str(), from.as_str());
    let me = adoptable::adoptable(state, &SessionId::from(session_id), from, *same_task)?;
    let mut earlier: Vec<String> = Vec::new();
    let mut pending = vec![from.to_owned()];
    while let Some(adopter) = pending.pop() {
        for adoption in state.adoptions.values() {
            if adoption.session_id != adopter
                || adoption.workspace_id != me.workspace_id
                || adoption.from == from
                || earlier.contains(&adoption.from)
                || !finished(state, &adoption.from)
            {
                continue;
            }
            if earlier.len() >= MAX_LEFT {
                return Err(error(
                    "adoption_chain",
                    &format!(
                        "More than {MAX_LEFT} earlier adoptions lead to that session; commit part of the work, then adopt again"
                    ),
                ));
            }
            earlier.push(adoption.from.clone());
            pending.push(adoption.from.clone());
        }
    }
    earlier.sort();
    let live: Vec<String> = state
        .sessions
        .values()
        .filter(|session| {
            session.workspace_id == me.workspace_id
                && [from]
                    .into_iter()
                    .chain(earlier.iter().map(String::as_str))
                    .any(|source| {
                        session.parent.as_deref() == Some(source)
                            || session
                                .session_id
                                .strip_prefix(source)
                                .is_some_and(|rest| rest.starts_with('.'))
                    })
                && !finished(state, &session.session_id)
        })
        .map(|session| session.session_id.clone())
        .collect();
    if live.len() > MAX_LEFT {
        return Err(error(
            "session_live",
            &format!(
                "More than {MAX_LEFT} subagents of that session have not ended; adopt once they have"
            ),
        ));
    }
    let mut kept: Vec<String> = state
        .adoptions
        .values()
        .filter(|adoption| {
            adoption.workspace_id == me.workspace_id
                && adoption.session_id != session_id
                && !earlier.contains(&adoption.from)
                && [from]
                    .into_iter()
                    .chain(earlier.iter().map(String::as_str))
                    .any(|source| {
                        adoption
                            .from
                            .strip_prefix(source)
                            .is_some_and(|rest| rest.starts_with('.'))
                    })
        })
        .map(|adoption| adoption.from.clone())
        .collect();
    kept.sort();
    if kept.len() > MAX_LEFT {
        return Err(error(
            "adoption_chain",
            &format!(
                "Other sessions adopted more than {MAX_LEFT} subagents of that session; commit part of the work, then adopt again"
            ),
        ));
    }
    let root = state
        .workspaces
        .get(&me.workspace_id)
        .map(|workspace| workspace.root.clone())
        .unwrap_or_default();
    if let Some(adoption) = state.adoptions.get(from) {
        if adoption.session_id != session_id {
            return Err(error(
                "already_adopted",
                &format!(
                    "Session {} already adopted that session's work; adopt from {} once it has ended",
                    adoption.session_id, adoption.session_id
                ),
            ));
        }
        return Ok(Decision {
            events: Vec::new(),
            outcome: Outcome::Adopted {
                adoption: adoption.clone(),
                root,
                recorded: false,
                live,
                earlier,
                kept,
            },
        });
    }
    let adoption = Adoption {
        from: from.to_owned(),
        session_id: session_id.to_owned(),
        workspace_id: me.workspace_id.clone(),
        reason: adoptable::same_task_line(state, session_id, from)
            .then_some(AdoptReason::SameTask {}),
        at_ms: now_ms,
        generation: state.generation,
    };
    Ok(Decision {
        events: vec![Event::SessionAdopted {
            adoption: adoption.clone(),
        }],
        outcome: Outcome::Adopted {
            adoption,
            root,
            recorded: true,
            live,
            earlier,
            kept,
        },
    })
}

pub(crate) fn left_work(
    state: &State,
    session_id: &str,
    left: &[String],
) -> Result<Vec<LeftWork>, CoreError> {
    if left.len() > MAX_LEFT {
        return Err(error(
            "invalid_left",
            &format!("A briefing names at most {MAX_LEFT} sessions that left work"),
        ));
    }
    for id in left {
        validate_id(id, "session ID")?;
    }
    if left.is_empty() {
        return Ok(Vec::new());
    }
    let me = known_session(state, session_id)?;
    let mut found: Vec<LeftWork> = Vec::new();
    for id in left {
        let Some(session) = state.sessions.get(id) else {
            continue;
        };
        if matches!(id.strip_prefix(session_id), Some(own) if own.is_empty() || own.starts_with('.'))
            || session.workspace_id != me.workspace_id
            || !finished(state, id)
            || state.adoptions.contains_key(id)
            || found.iter().any(|work| &work.session_id == id)
        {
            continue;
        }
        found.push(LeftWork {
            session_id: id.clone(),
            summary: state
                .activity
                .get(id)
                .and_then(|activity| activity.summary.clone()),
        });
        if found.len() == BRIEF_LEFT_WORK {
            break;
        }
    }
    Ok(found)
}

pub(crate) fn decide_workspace_register(
    state: &State,
    command: &Command,
    workspace_id: &String,
    root: &String,
) -> Result<Decision, CoreError> {
    let verified_overlaps = if let Command::WorkspaceRegisterVerified {
        verified_overlaps, ..
    } = command
    {
        let links = normalized_workspace_links(verified_overlaps)?;
        validate_workspace_link_targets(state, workspace_id, root, &links)?;
        links
    } else {
        Vec::new()
    };
    let workspace = Workspace {
        workspace_id: workspace_id.clone(),
        root: root.clone(),
        verified_overlaps: state
            .workspaces
            .get(workspace_id)
            .map(|old| old.verified_overlaps.clone())
            .unwrap_or(verified_overlaps),
    };
    validate_workspace(state, &workspace)?;
    let events = if state.workspaces.contains_key(workspace_id) {
        Vec::new()
    } else {
        vec![Event::WorkspaceRegistered {
            workspace: workspace.clone(),
        }]
    };
    Ok(Decision {
        events,
        outcome: Outcome::Workspace { workspace },
    })
}

pub(crate) fn decide_workspace_list(
    state: &State,
    after: &Option<String>,
) -> Result<Decision, CoreError> {
    let (workspaces, next) = workspaces::list(state, after.as_deref())?;
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Workspaces { workspaces, next },
    })
}

pub(crate) fn decide_session_register(
    state: &State,
    session_id: &String,
    workspace_id: &String,
    parent: &Option<String>,
    headless: &bool,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let known = state.sessions.get(session_id);
    let previous =
        known.filter(|old| old.workspace_id == *workspace_id && old.generation == state.generation);
    let anchor = state.clock_anchor;
    let session = Session {
        session_id: session_id.clone(),
        workspace_id: workspace_id.clone(),
        generation: state.generation,
        parent: parent.clone().or_else(|| known?.parent.clone()),
        headless: *headless,
        last_contact_wall_ms: previous.map_or_else(
            || anchor.map_or(0, |a| a.wall(now_ms.max(a.clock_ms))),
            |old| old.last_contact_wall_ms,
        ),
        contact_origin_ms: previous.map_or_else(
            || anchor.filter(|a| now_ms < a.clock_ms).map(|_| now_ms),
            |old| old.contact_origin_ms,
        ),
    };
    validate_session_registration(state, &session)?;
    let events = if state.sessions.get(session_id) == Some(&session) {
        Vec::new()
    } else {
        vec![Event::SessionRegistered {
            session: session.clone(),
        }]
    };
    Ok(Decision {
        events,
        outcome: Outcome::Session { session },
    })
}

pub(crate) fn decide_session_seen(
    state: &State,
    session_id: &String,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    let due = session_seen_due(state, session_id, now_ms);
    let last = state
        .activity
        .get(session_id)
        .filter(|activity| activity.generation == state.generation)
        .map_or(0, |activity| activity.last_hook_ms);
    let events = if due {
        vec![Event::SessionSeen {
            session_id: session_id.clone(),
            at_ms: now_ms,
            generation: state.generation,
        }]
    } else {
        Vec::new()
    };
    Ok(Decision {
        events,
        outcome: Outcome::SessionSeen {
            session_id: session_id.clone(),
            last_hook_ms: if due { now_ms } else { last },
        },
    })
}

pub(crate) fn decide_record_context(
    state: &State,
    session_id: &String,
    bytes: &u64,
    turn: &bool,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    if *bytes > MAX_CONTEXT_RECORD_BYTES || (*bytes == 0 && !*turn) {
        return Err(error(
            "invalid_request",
            "A context record names at most 1 MiB, and zero bytes only at a turn's start",
        ));
    }
    let event = Event::ContextAdded {
        session_id: session_id.clone(),
        bytes: *bytes,
        turn: *turn,
        generation: state.generation,
    };
    let mut after = state
        .activity
        .get(session_id)
        .filter(|activity| activity.generation == state.generation)
        .map(|activity| activity.context)
        .unwrap_or_default();
    after.add(*bytes, *turn);
    Ok(Decision {
        events: vec![event],
        outcome: Outcome::ContextRecorded {
            session_id: session_id.clone(),
            context: after,
        },
    })
}

pub(crate) fn decide_confirm_told(state: &State, command: &Command) -> Result<Decision, CoreError> {
    let Command::ConfirmTold {
        session_id,
        keys,
        notice_ids,
        names,
    } = command
    else {
        return Err(error("invalid_command", "Not a report of what was told"));
    };
    current_session(state, session_id)?;
    if keys.len() > MAX_TOLD {
        return Err(error(
            "invalid_request",
            "Confirm at most 256 briefing item keys at once",
        ));
    }
    if !notice_ids.is_empty() {
        validate_told(notice_ids, names, crate::NoticeVia::Briefing)?;
    }
    let activity = (state.activity.get(session_id))
        .filter(|a| a.generation == state.generation && a.told_at_ms > 0);
    let mut seen: BTreeSet<u64> = activity
        .map(|activity| activity.told.iter().copied().collect())
        .unwrap_or_default();
    let told: Vec<u64> = (keys.iter().copied())
        .filter(|key| activity.is_some() && seen.insert(*key))
        .collect();
    let confirmed = told.len();
    let mut events = Vec::from_iter(told_by_briefing(state, session_id, notice_ids, names));
    if !told.is_empty() {
        events.push(Event::BriefingDelivered {
            session_id: session_id.clone(),
            told,
            told_at_ms: None,
        });
    }
    Ok(Decision {
        events,
        outcome: Outcome::ToldConfirmed {
            session_id: session_id.clone(),
            confirmed: u32::try_from(confirmed).unwrap_or(u32::MAX),
        },
    })
}

pub(crate) fn decide_intent_end(state: &State, session_id: &String) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    let events = if state.intents.contains_key(session_id) {
        vec![Event::IntentEnded {
            session_id: session_id.clone(),
        }]
    } else {
        Vec::new()
    };
    Ok(Decision {
        events,
        outcome: Outcome::IntentEnded {
            session_id: session_id.clone(),
        },
    })
}

pub(crate) fn decide_session_prompt(
    state: &State,
    session_id: &String,
    summary: &String,
    line_digests: &Vec<String>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    let (summary, digests) = kept_prompt(state.activity_of(session_id), summary, line_digests)?;
    validate_line_digests(digests)?;
    Ok(Decision {
        events: vec![Event::SessionPrompted {
            session_id: session_id.clone(),
            summary: summary.clone(),
            line_digests: digests.clone(),
            at_ms: now_ms,
            generation: state.generation,
        }],
        outcome: Outcome::SessionPrompted {
            session_id: session_id.clone(),
            shared_lines: shared_prompt_lines(state, session_id, digests),
        },
    })
}

pub(crate) fn decide_set_prompt_targets(
    state: &State,
    session_id: &String,
    paths: &Vec<String>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    current_session(state, session_id)?;
    let paths = prompt_target_paths(paths)?;
    Ok(Decision {
        events: vec![Event::PromptTargetsSet {
            session_id: session_id.clone(),
            paths: paths.clone(),
            at_ms: now_ms,
            generation: state.generation,
        }],
        outcome: Outcome::PromptTargets {
            session_id: session_id.clone(),
            paths,
        },
    })
}

pub(crate) fn decide_session_end(
    state: &State,
    session_id: &String,
) -> Result<Decision, CoreError> {
    known_session(state, session_id)?;
    let ending = state
        .activity
        .get(session_id)
        .is_none_or(|activity| !activity.ended);
    let events = if ending || state.intents.contains_key(session_id) {
        vec![Event::SessionEnded {
            session_id: session_id.clone(),
            ended_by: None,
        }]
    } else {
        Vec::new()
    };
    Ok(Decision {
        events,
        outcome: Outcome::SessionEnded {
            session_id: session_id.clone(),
        },
    })
}

pub(crate) fn decide_session_stop(
    state: &State,
    session_id: &String,
    failure: &Option<String>,
    prompt_id: &Option<String>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    known_session(state, session_id)?;
    if let Some(failure) = failure {
        validate_failure(failure)?;
    }
    if let Some(prompt_id) = prompt_id {
        validate_request_id(prompt_id)?;
    }
    let released: Vec<String> = state
        .leases
        .of_session(session_id)
        .filter(|lease| lease.operation.is_some() && crate::live_lease(lease, now_ms))
        .map(|lease| lease.lease_id.clone())
        .collect();
    let mut events: Vec<Event> = released
        .iter()
        .map(|lease_id| Event::LeaseCompleted {
            lease_id: lease_id.clone(),
        })
        .collect();
    events.push(Event::SessionStopped {
        session_id: session_id.clone(),
        released: released.clone(),
        failure: failure.clone(),
        at_ms: now_ms,
        generation: state.generation,
        prompt_id: prompt_id.clone(),
    });
    Ok(Decision {
        events,
        outcome: Outcome::SessionStopped {
            session_id: session_id.clone(),
            released,
        },
    })
}

pub(crate) fn apply_workspace_registered(
    state: &mut State,
    workspace: &Workspace,
) -> Result<(), CoreError> {
    validate_workspace(state, workspace)?;
    state
        .workspaces
        .insert(workspace.workspace_id.clone().into(), workspace.clone());
    Ok(())
}

pub(crate) fn apply_session_registered(
    state: &mut State,
    session: &Session,
) -> Result<(), CoreError> {
    validate_session_registration(state, session)?;
    state
        .sessions
        .insert(session.session_id.clone().into(), session.clone());
    Ok(())
}

pub(crate) fn apply_session_seen(
    state: &mut State,
    session_id: &String,
    at_ms: &u64,
    generation: &u64,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    if *generation != state.generation {
        return Err(error(
            "invalid_event",
            "A hook-run record must belong to the current daemon generation",
        ));
    }
    let activity = activity_mut(state, session_id);
    activity.last_hook_ms = activity.last_hook_ms.max(*at_ms);
    Ok(())
}

pub(crate) fn apply_intent_set(state: &mut State, intent: &Intent) -> Result<(), CoreError> {
    let session = current_session(state, &intent.session_id)?;
    if intent.workspace_id != session.workspace_id || intent.generation != state.generation {
        return Err(error(
            "invalid_event",
            "Intent must match its session's workspace and current generation",
        ));
    }
    validate_canonical_paths(&intent.paths)?;
    validate_summary(&intent.summary)?;
    state
        .intents
        .insert(intent.session_id.clone(), intent.clone());
    Ok(())
}

pub(crate) fn apply_intent_ended(state: &mut State, session_id: &String) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    if !state.intents.contains_key(session_id) {
        return Err(error(
            "invalid_event",
            "Intent-ended event references no existing intent",
        ));
    }
    state.intents.remove(session_id);
    Ok(())
}

pub(crate) fn apply_session_prompted(
    state: &mut State,
    session_id: &String,
    summary: &String,
    line_digests: &Vec<String>,
    at_ms: &u64,
    generation: &u64,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    validate_prompt_summary(summary)?;
    validate_line_digests(line_digests)?;
    if *generation != state.generation {
        return Err(error(
            "invalid_event",
            "A prompt record must belong to the current daemon generation",
        ));
    }
    let activity = activity_mut(state, session_id);
    activity.summary = Some(summary.clone());
    activity.line_digests = line_digests.clone();
    activity.last_ms = activity.last_ms.max(*at_ms);
    activity.failed = None;
    Ok(())
}

pub(crate) fn apply_prompt_targets_set(
    state: &mut State,
    session_id: &String,
    paths: &Vec<String>,
    at_ms: &u64,
    generation: &u64,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    if prompt_target_paths(paths)? != *paths {
        return Err(error(
            "invalid_event",
            "Prompt targets must be recorded sorted and without repeats",
        ));
    }
    if *generation != state.generation {
        return Err(error(
            "invalid_event",
            "A prompt targets record must belong to the current daemon generation",
        ));
    }
    let activity = activity_mut(state, session_id);
    activity.prompt_targets = Some(PromptTargets {
        paths: paths.clone(),
        at_ms: *at_ms,
    });
    activity.last_ms = activity.last_ms.max(*at_ms);
    Ok(())
}

pub(crate) fn apply_session_ended(
    state: &mut State,
    session_id: &String,
    ended_by: Option<&str>,
) -> Result<(), CoreError> {
    if let Some(actor) = ended_by {
        validate_id(actor, "ending session")?;
    }
    known_session(state, session_id)?;
    activity_mut(state, session_id).ended = true;
    if is_gone(state, session_id)
        && let Some(activity) = state.activity.get_mut(session_id)
    {
        let edited = activity.touched.iter();
        let edited = edited.filter_map(|touch| activity.known.get(&touch.path));
        activity.known = edited.cloned().collect();
        activity.forgot = true;
    }
    crate::messages::mail::leave(state, session_id);
    state.intents.remove(session_id);
    Ok(())
}

pub(crate) fn apply_session_adopted(
    state: &mut State,
    adoption: &Adoption,
) -> Result<(), CoreError> {
    let adopter = known_session(state, &adoption.session_id)?;
    let ended = known_session(state, &adoption.from)?;
    if adoption.from == adoption.session_id
        || adopter.workspace_id != adoption.workspace_id
        || ended.workspace_id != adoption.workspace_id
    {
        return Err(error(
            "invalid_event",
            "An adoption names two different sessions of its workspace",
        ));
    }
    if let Some(AdoptReason::Handoff { message_id }) = &adoption.reason {
        validate_request_id(message_id)?;
    }
    state
        .adoptions
        .insert(adoption.from.clone(), adoption.clone());
    Ok(())
}

pub(crate) fn apply_session_stopped(
    state: &mut State,
    session_id: &String,
    failure: &Option<String>,
    generation: &u64,
    prompt_id: &Option<String>,
) -> Result<(), CoreError> {
    known_session(state, session_id)?;
    if let Some(failure) = failure {
        validate_failure(failure)?;
    }
    if let Some(prompt_id) = prompt_id {
        validate_request_id(prompt_id)?;
    }
    if *generation != state.generation {
        return Err(error(
            "invalid_event",
            "A stop record must belong to the current daemon generation",
        ));
    }
    if failure.is_some() {
        activity_mut(state, session_id);
    }
    if let Some(activity) = state.activity.get_mut(session_id) {
        activity.failed = failure.clone();
    }
    Ok(())
}

pub(crate) fn apply_context_added(
    state: &mut State,
    session_id: &String,
    bytes: &u64,
    turn: &bool,
    generation: &u64,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    if *generation != state.generation || *bytes > MAX_CONTEXT_RECORD_BYTES {
        return Err(error(
            "invalid_event",
            "A context record belongs to the current daemon generation and names at most 1 MiB",
        ));
    }
    activity_mut(state, session_id).context.add(*bytes, *turn);
    Ok(())
}

pub(crate) fn apply_told_forgotten(
    state: &mut State,
    session_id: &String,
    keys: &Vec<u64>,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    if keys.len() > MAX_TOLD {
        return Err(error(
            "invalid_event",
            "A forget names at most 256 briefing item keys",
        ));
    }
    activity_mut(state, session_id)
        .told
        .retain(|key| !keys.contains(key));
    Ok(())
}
