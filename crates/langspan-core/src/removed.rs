//! What removed features logged, read and never acted on, and what 0.70.0 asks.

use serde::{Deserialize, Serialize};

use crate::{CheckResult, CoreError, Decision, LineRange, LivenessStatus, Outcome, Stamp, State};
use crate::{UnitKey, WorkspaceId, is_false, is_zero};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeSetting {
    pub host: String,
    pub path: String,
    pub after_s: u32,
    pub max_per_day: u32,
    pub run_limit_s: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeRun {
    pub wake_id: String,
    pub message_id: String,
    pub host: String,
    pub pid: u32,
    pub started: Stamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeStep {
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_error: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeEnded {
    pub wake_id: String,
    pub message_id: String,
    pub host: String,
    pub step: WakeStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub at: Stamp,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TokenCounts {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitTroubleKind {
    Conflict,
    RejectedPush,
    Revert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitVerb {
    Pull,
    Merge,
    Rebase,
    CherryPick,
    StashPop,
    Push,
    Revert,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrailFile {
    pub path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<LineRange>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub more_lines: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrailCheck {
    pub name: String,
    pub result: CheckResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Trail {
    pub session_id: String,
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_read: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited: Vec<TrailFile>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_edited: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<TrailCheck>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uncommitted: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_uncommitted: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_on: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub headless: bool,
    pub at_ms: u64,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_by: Option<String>,
}

/// What a write did to a versioned key (ADR 0043, removed).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    BodyEdit,
    SignatureChange,
    Rename,
    Add,
    Remove,
    Replace,
}

/// A change a stored admission was rebased over (ADR 0043, removed).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rebased {
    pub key: UnitKey,
    pub from_version: u64,
    pub to_version: u64,
    pub kind: ChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekeyed: Option<UnitKey>,
}

/// One entry of a stored `keys_recorded` event (ADR 0043, removed).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordedKey {
    pub key: UnitKey,
    pub hash: String,
    pub version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChangeKind>,
}

/// Sharing work with other people's computers through a Git remote
/// (ADR 0006, removed).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemoteLink {
    pub workspace_id: String,
    pub remote: String,
    pub participant: String,
    pub name: String,
    pub share_task: bool,
    pub sequence: u64,
    pub signature: String,
    pub enabled: bool,
    pub withdrawn: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub publish_as_branch: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub share_messages: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemotePeer {
    pub workspace_id: String,
    pub(crate) publication: Publication,
    pub received_ms: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Publication {
    pub participant: String,
    pub name: String,
    pub sequence: u64,
    pub(crate) work: Vec<RemoteWork>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub withdrawn: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) messages: Vec<RemoteMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteWork {
    pub host: String,
    pub session: String,
    pub branch_ref: Option<String>,
    pub summary: Option<String>,
    pub editing: Vec<String>,
    pub recent: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteMessage {
    pub message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Recap {
    pub workspace_id: String,
    pub root: String,
    pub(crate) sessions: Vec<RecapSession>,
    pub omitted_sessions: u32,
    pub interface_changes: [(); 0],
    pub checks: [(); 0],
    pub landings: [(); 0],
    pub notes: [(); 0],
    pub teammates: [(); 0],
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct RecapSession {
    pub session_id: String,
    pub current: bool,
    pub ended: bool,
    pub editing: [(); 0],
    pub recent: [(); 0],
}

pub(crate) fn decide_recap(state: &State, id: &WorkspaceId) -> Result<Decision, CoreError> {
    crate::shared::validate_known_workspace(state, id.as_str())?;
    let root = state.workspaces.get(id).map(|w| w.root.clone());
    let live = state.sessions.values().filter(|session| {
        let name = &session.session_id;
        let gone = state.activity.get(name).is_some_and(|a| a.ended)
            || state.session_liveness.get(name).map(|l| l.status) == Some(LivenessStatus::Exited);
        session.workspace_id == id.as_str() && !gone
    });
    let sessions = live.map(|session| RecapSession {
        session_id: session.session_id.clone(),
        current: session.generation == state.generation,
        ..RecapSession::default()
    });
    let recap = Recap {
        workspace_id: id.as_str().into(),
        root: root.unwrap_or_default(),
        sessions: sessions.collect(),
        ..Recap::default()
    };
    let (events, outcome) = (Vec::new(), Outcome::Recap { recap });
    Ok(Decision { events, outcome })
}

/// A number `reserve` gave a session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Reservation {
    pub scope: String,
    pub key: String,
    pub number: u64,
    pub session_id: String,
    pub workspace_id: String,
    pub at_ms: u64,
}
