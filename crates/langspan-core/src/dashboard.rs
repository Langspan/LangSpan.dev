//! A bounded, read-only account of everything this coordinator knows: every
//! local session, every teammate's published session, what is held, what
//! overlaps, and the evidence and health around them. It is the dashboard's
//! one source. Built from projected state only; the daemon adds the facts
//! that only its stores hold (recorded denials, index coverage, uptime).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    Applicability, BRIEF_HORIZON_MS, CheckResult, ClockAnchor, CollisionList, Delivery, Event,
    GraphCoverage, LivenessStatus, QueuedLanding, REMOTE_HORIZON_MS, Recipient, RefusalKind,
    RefusedRow, SourceOrigin, State, ToolResult, live_lease,
};

/// Agent rows in one view, at most.
pub const DASHBOARD_AGENTS: usize = 50;
/// Rows in every other list, at most.
pub const DASHBOARD_ITEMS: usize = 20;
/// Files listed per row, at most, for each kind of file list.
pub const DASHBOARD_PATHS: usize = 8;
/// Characters of any one string shown, at most, before an ellipsis.
pub const DASHBOARD_TEXT: usize = 240;
/// Recorded events and receipts searched for denials, counting back from
/// the newest. Older denials are not shown.
pub const DENIAL_WINDOW: u32 = 5000;

/// Encoded bytes each section may take. Together, with the daemon's
/// additions, they stay well inside one 64 KiB transport frame.
const AGENT_BYTES: usize = 20 * 1024;
const SECTION_BYTES: usize = 3 * 1024;
const NOTICE_BYTES: usize = 4 * 1024;
const MESSAGE_BYTES: usize = 4 * 1024;
const WORKSPACE_BYTES: usize = 4 * 1024;
const DENIAL_BYTES: usize = 3 * 1024;

/// What an agent is doing, in the order the dashboard lists them.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// Holds a current admission (local), or publishes files being edited
    /// now (a teammate heard within the horizon).
    Editing,
    /// Local, with recorded activity within the briefing horizon.
    Active,
    /// A teammate's session in a publication heard within the horizon.
    Published,
    /// Local and registered in this daemon run, with no recent activity.
    Idle,
    /// A teammate's session whose publication is older than the horizon or
    /// was received before this daemon started.
    Unheard,
    /// The host reported the session over.
    Ended,
    /// The session's process was observed to have exited.
    Exited,
    /// Registered in an earlier daemon run and not seen since.
    EarlierRun,
}

impl AgentState {
    fn is_active(self) -> bool {
        matches!(self, Self::Editing | Self::Active | Self::Published)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentFile {
    pub path: String,
    /// Absent where no comparable time exists: a teammate's file, or one
    /// edited in an earlier daemon run.
    pub age_ms: Option<u64>,
}

/// One agent session, local or a teammate's.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentRow {
    /// An opaque identity, stable across views: the same session on every
    /// row that shows it, and never shared by two sessions. Overlap
    /// `members` name rows by it. Absent from a coordinator that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The overlap group of the row's workspace: an opaque key that linked
    /// worktrees of one repository share. Absent from an older coordinator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub local: bool,
    /// The teammate's published name; absent for this machine.
    pub machine: Option<String>,
    /// `claude-code`, `codex`, or what the session ID names.
    pub host: String,
    /// The first characters of the host's session ID.
    pub session: String,
    /// The full logical session ID, for a local session.
    pub session_id: Option<String>,
    /// The local workspace: the session's, or the one that received the
    /// teammate's publication.
    pub workspace_id: String,
    pub branch_ref: Option<String>,
    pub task: Option<String>,
    pub intent: Option<String>,
    pub editing: Vec<String>,
    pub recent: Vec<RecentFile>,
    /// Files left out of `editing` and `recent`.
    pub more_files: u32,
    pub state: AgentState,
    pub liveness: Option<LivenessStatus>,
    /// Local: time since the session's last recorded activity in this run.
    pub active_age_ms: Option<u64>,
    /// A teammate: time since this daemon last received their publication.
    pub heard_age_ms: Option<u64>,
    /// Local: the session that took over this ended session's uncommitted
    /// work (issue #161).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted_by: Option<String>,
    /// Local: ended sessions whose uncommitted work this session took
    /// over, at most `ADOPTED_SHOWN`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adopted: Vec<String>,
}

/// Adopted sessions one agent row names, at most.
const ADOPTED_SHOWN: usize = 4;

/// A file a local session holds a current admission for.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditRow {
    pub workspace_id: String,
    pub path: String,
    pub session_id: String,
    pub expires_in_ms: u64,
    /// Admitted with no recorded read to compare its version with.
    pub base_unknown: bool,
}

/// A file that two or more agents, local or remote, touched recently.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OverlapRow {
    pub workspace_id: String,
    pub path: String,
    /// Labels of the agents: `host prefix`, or `name: host prefix`, at most
    /// `DASHBOARD_PATHS`. Labels are shortened and can collide.
    pub agents: Vec<String>,
    /// At least one of them is editing it now.
    pub editing: bool,
    /// The overlap group, as on the agent rows. Absent from an older
    /// coordinator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The agent row `id` of each label in `agents`, index for index. Empty
    /// from an older coordinator.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    /// Agents left out of `agents`. Absent from an older coordinator, which
    /// cut the list without a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_agents: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangeRow {
    pub name: String,
    pub kind: String,
    pub change: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoticeRow {
    pub workspace_id: String,
    pub path: String,
    pub by_session: Option<String>,
    pub changes: Vec<ChangeRow>,
    pub more_changes: u32,
    pub dependents: Vec<String>,
    pub more_dependents: u32,
    pub age_ms: Option<u64>,
}

/// One recorded refusal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DenialRow {
    pub session_id: String,
    pub paths: Vec<String>,
    pub more_paths: u32,
    /// A conflict: the sessions holding the files.
    pub holders: Vec<String>,
    /// Absent when the record carries no time (conflicts) or one from an
    /// earlier daemon run.
    pub age_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic: Option<SemanticDenial>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SemanticDenial {
    pub symbol: String,
    pub edge: crate::SemanticEdge,
    #[serde(rename = "holderScope")]
    pub holder_scope: String,
    #[serde(rename = "requestedScope")]
    pub requested_scope: String,
    pub retry_after_ms: u64,
}

/// A denial as the store recovered it, before bounding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenialRecord {
    pub session_id: String,
    pub paths: Vec<String>,
    pub holders: Vec<String>,
    pub at_ms: Option<u64>,
    pub generation: Option<u64>,
    pub semantic: Option<SemanticDenial>,
    pub receipt: Option<u64>,
}

/// Recent refusals, newest first, from the last `window` recorded events
/// (stale-source refusals) and receipts (conflicts).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Denials {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub deferred_landings: BTreeSet<String>,
    pub conflicts: Vec<DenialRow>,
    pub more_conflicts: bool,
    pub stale_refusals: Vec<DenialRow>,
    pub more_stale_refusals: bool,
    pub window: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic_conflicts: Vec<DenialRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckRow {
    pub workspace_id: String,
    pub name: String,
    pub result: CheckResult,
    pub tree_oid: String,
    /// A check of combined branches, not of a working tree.
    pub combined: bool,
    /// `stale` once a file was observed to change after it; otherwise
    /// `unknown`: no change was seen, and no tree was compared.
    pub applies: Applicability,
    pub duration_ms: u64,
    pub age_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LandingRow {
    pub workspace_id: String,
    pub onto: String,
    pub commit_oid: String,
    pub tree_oid: String,
    pub check_id: String,
    pub inputs: u32,
}

/// One target's push turn: who holds it and who waits for it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PushTurnRow {
    pub workspace_id: String,
    pub onto: String,
    /// The holding landing's request ID; absent when the turn is free.
    pub holder: Option<String>,
    /// Its session; absent for the owner's terminal.
    pub holder_session: Option<String>,
    pub held_ms: Option<u64>,
    /// Landings in line, first first, at most `DASHBOARD_PATHS`.
    pub waiting: Vec<QueuedLanding>,
    pub more_waiting: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageRow {
    pub workspace_id: String,
    /// Absent for the owner.
    pub from: Option<String>,
    pub to: Recipient,
    pub text: String,
    pub paths: Vec<String>,
    pub acknowledged: u32,
    /// Withdrawn by its sender or the owner; no longer delivered.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub retracted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoteRow {
    pub workspace_id: String,
    pub author: Option<String>,
    pub text: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanRow {
    pub detail: String,
    pub age_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublishRow {
    pub remote: String,
    pub name: String,
    pub enabled: bool,
    pub withdrawn: bool,
    pub share_task: bool,
    /// The last sequence recorded as pushed; zero when none was.
    pub sequence: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceRow {
    pub workspace_id: String,
    /// The overlap group, as on the agent rows. Absent from an older
    /// coordinator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub root: String,
    pub branch_ref: Option<String>,
    /// Sessions registered in this daemon run.
    pub sessions: u32,
    pub scan_failure: Option<ScanRow>,
    pub publishing: Option<PublishRow>,
    /// Teammates whose publication this workspace holds.
    pub teammates: u32,
    /// Filled by the daemon from the source index; absent when the index
    /// could not be read.
    pub coverage: Option<GraphCoverage>,
}

/// The whole view. Every list is bounded, with the number left out.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Dashboard {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub swarms: Vec<crate::SwarmView>,
    #[serde(default, skip_serializing_if = "crate::is_zero")]
    pub more_swarms: u32,
    pub generation: u64,
    /// Filled by the daemon.
    pub uptime_ms: Option<u64>,
    /// Agents editing, active or heard from recently, on every machine.
    pub active_agents: u32,
    /// Teammates heard from within the horizon in this daemon run.
    pub teammates_heard: u32,
    /// Teammates whose publication is held, however old.
    pub teammates_known: u32,
    pub agents: Vec<AgentRow>,
    pub more_agents: u32,
    pub editing: Vec<EditRow>,
    pub more_editing: u32,
    pub overlaps: Vec<OverlapRow>,
    pub more_overlaps: u32,
    pub interface_changes: Vec<NoticeRow>,
    pub more_interface_changes: u32,
    /// Filled by the store; absent if it was not read.
    pub denials: Option<Denials>,
    pub checks: Vec<CheckRow>,
    pub more_checks: u32,
    pub landings: Vec<LandingRow>,
    pub more_landings: u32,
    /// Push turns held now or waited for.
    pub push_turns: Vec<PushTurnRow>,
    pub more_push_turns: u32,
    pub messages: Vec<MessageRow>,
    pub more_messages: u32,
    pub notes: Vec<NoteRow>,
    pub more_notes: u32,
    pub workspaces: Vec<WorkspaceRow>,
    pub more_workspaces: u32,
    /// Agent hosts on this machine with no LangSpan install covering them,
    /// by name; at most `MAX_HOSTS` (roadmap A7).
    #[serde(default)]
    pub uninstalled_hosts: Vec<String>,
    /// This run's clock anchor, recorded at boot and so far back in a long
    /// log, for the Live view, which reads only the log's tail (issue
    /// #491). Absent before one is recorded, and from an older daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_anchor: Option<ClockAnchor>,
    /// Checkouts whose hooks were turned away because their workspace ID is
    /// bound to another root (issue #714). Filled by the daemon; at most
    /// `MAX_REFUSED`, and only for a client with `refused_roots`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused_roots: Vec<RefusedRow>,
    /// Open collisions of every workspace, at most `COLLISIONS_OPEN`
    /// (roadmap B19). Filled by the store, from the log.
    #[serde(default, skip_serializing_if = "CollisionList::is_empty")]
    pub collisions: CollisionList,
}

/// Bytes a string takes encoded as JSON, an upper bound.
pub(crate) fn encoded(text: &str) -> usize {
    2 + text
        .bytes()
        .map(|byte| match byte {
            b'"' | b'\\' => 2,
            0..=0x1f => 6,
            _ => 1,
        })
        .sum::<usize>()
}

fn encoded_all<'a>(texts: impl IntoIterator<Item = &'a String>) -> usize {
    texts.into_iter().map(|text| encoded(text) + 1).sum()
}

fn encoded_opt(text: &Option<String>) -> usize {
    text.as_deref().map_or(4, encoded)
}

fn encoded_strs(texts: &[&str]) -> usize {
    texts.iter().map(|text| encoded(text)).sum()
}

fn encoded_opts(texts: &[&Option<String>]) -> usize {
    texts.iter().map(|text| encoded_opt(text)).sum()
}

/// At most `DASHBOARD_TEXT` characters, cut with an ellipsis.
pub(crate) fn clip(text: &str) -> String {
    if text.chars().count() <= DASHBOARD_TEXT {
        return text.into();
    }
    let mut cut: String = text.chars().take(DASHBOARD_TEXT - 1).collect();
    cut.push('…');
    cut
}

fn clip_opt(text: Option<&String>) -> Option<String> {
    text.map(|text| clip(text))
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn current_age(state: &State, now_ms: u64, at_ms: u64, generation: u64) -> Option<u64> {
    (generation == state.generation).then(|| now_ms.saturating_sub(at_ms))
}

fn branch_ref(state: &State, workspace: &str) -> Option<String> {
    clip_opt(
        state
            .workspace_git
            .get(workspace)
            .and_then(|git| git.branch_ref.as_ref()),
    )
}

/// The first `limit` rows that fit in `bytes`, and how many were left out.
/// A row that does not fit ends the list, so the order is kept.
fn bounded<T>(
    rows: impl IntoIterator<Item = T>,
    limit: usize,
    bytes: usize,
    cost: impl Fn(&T) -> usize,
) -> (Vec<T>, u32) {
    let (mut kept, mut used, mut omitted) = (Vec::new(), 0usize, 0usize);
    let mut full = false;
    for row in rows {
        if !full && kept.len() < limit {
            used += cost(&row);
            if used <= bytes {
                kept.push(row);
                continue;
            }
            full = true;
        }
        omitted += 1;
    }
    (kept, count(omitted))
}

/// `host` and the first characters of the host's session ID, the way a
/// publication names a session.
pub(crate) fn host_and_prefix(session_id: &str) -> (String, String) {
    let (host, id) = session_id.split_once('.').unwrap_or(("agent", session_id));
    (
        host.chars().take(32).collect(),
        id.chars().take(8).collect(),
    )
}

fn clip_paths<S: AsRef<str>>(
    items: impl IntoIterator<Item = S>,
    limit: usize,
) -> (Vec<String>, u32) {
    let (mut kept, mut omitted) = (Vec::new(), 0usize);
    for item in items {
        if kept.len() < limit {
            kept.push(clip(item.as_ref()));
        } else {
            omitted += 1;
        }
    }
    (kept, count(omitted))
}

pub(crate) fn section<T>(
    rows: impl IntoIterator<Item = T>,
    cost: impl Fn(&T) -> usize,
) -> (Vec<T>, u32) {
    bounded(rows, DASHBOARD_ITEMS, SECTION_BYTES, cost)
}

fn agent_files<'a>(
    editing: impl IntoIterator<Item = &'a str>,
    recent: impl IntoIterator<Item = (&'a str, Option<u64>)>,
) -> (Vec<String>, Vec<RecentFile>, u32) {
    let (editing, more_editing) = clip_paths(editing, DASHBOARD_PATHS);
    let (mut recent_kept, mut more_recent) = (Vec::new(), 0usize);
    for (path, age_ms) in recent {
        if recent_kept.len() < DASHBOARD_PATHS {
            recent_kept.push(RecentFile {
                path: clip(path),
                age_ms,
            });
        } else {
            more_recent += 1;
        }
    }
    (
        editing,
        recent_kept,
        more_editing.saturating_add(count(more_recent)),
    )
}

fn agent_cost(row: &AgentRow) -> usize {
    320 + encoded_strs(&[&row.host, &row.session, &row.workspace_id])
        + encoded_opts(&[
            &row.id,
            &row.group,
            &row.machine,
            &row.session_id,
            &row.branch_ref,
            &row.task,
            &row.intent,
        ])
        + encoded_all(&row.editing)
        + row
            .recent
            .iter()
            .map(|f| encoded(&f.path) + 32)
            .sum::<usize>()
}

/// One agent's recent contact with one file, a candidate overlap.
struct Touch {
    /// The repository, or the workspace when its repository is unknown.
    group: String,
    path: String,
    /// The full session identity, local or published: what makes two
    /// touches two sessions. Labels are shortened and can collide.
    session: String,
    label: String,
    editing: bool,
}

fn push_touches<'a>(
    touches: &mut Vec<Touch>,
    group: &str,
    session: &str,
    label: &str,
    editing: impl IntoIterator<Item = &'a str>,
    recent: impl IntoIterator<Item = &'a str>,
) {
    for (path, is_editing) in editing
        .into_iter()
        .map(|p| (p, true))
        .chain(recent.into_iter().map(|p| (p, false)))
    {
        touches.push(Touch {
            group: group.to_owned(),
            path: path.to_owned(),
            session: session.to_owned(),
            label: label.to_owned(),
            editing: is_editing,
        });
    }
}

/// Every local session, then every teammate's published one, current
/// activity first. Also returns the overlap candidates each contributes.
fn agents(state: &State, now_ms: u64) -> (Vec<AgentRow>, Vec<Touch>) {
    let mut rows = Vec::new();
    let mut touches = Vec::new();
    push_local_agents(state, now_ms, &mut rows, &mut touches);
    push_peer_agents(state, now_ms, &mut rows, &mut touches);
    rows.sort_by(|a, b| {
        (
            a.state,
            a.active_age_ms.or(a.heard_age_ms).unwrap_or(u64::MAX),
            !a.local,
            a.machine.as_deref(),
            a.session.as_str(),
            a.session_id.as_deref(),
        )
            .cmp(&(
                b.state,
                b.active_age_ms.or(b.heard_age_ms).unwrap_or(u64::MAX),
                !b.local,
                b.machine.as_deref(),
                b.session.as_str(),
                b.session_id.as_deref(),
            ))
    });
    (rows, touches)
}

pub(crate) fn local_agent_state(
    state: &State,
    session: &crate::Session,
    now_ms: u64,
    editing: bool,
) -> AgentState {
    let id = &session.session_id;
    let liveness = state.session_liveness.get(id).map(|l| l.status);
    let active_age_ms = state
        .activity
        .get(id)
        .filter(|a| a.generation == state.generation)
        .map(|a| now_ms.saturating_sub(a.last_seen_ms()));
    if session.generation != state.generation {
        AgentState::EarlierRun
    } else if liveness == Some(LivenessStatus::Exited) {
        AgentState::Exited
    } else if state.activity.get(id).is_some_and(|a| a.ended) {
        AgentState::Ended
    } else if editing {
        AgentState::Editing
    } else if active_age_ms.is_some_and(|age| crate::replying::working(state, id, age)) {
        AgentState::Active
    } else {
        AgentState::Idle
    }
}

fn push_local_agents(
    state: &State,
    now_ms: u64,
    rows: &mut Vec<AgentRow>,
    touches: &mut Vec<Touch>,
) {
    for session in state.sessions.values() {
        let id = &session.session_id;
        let activity = state.activity.get(id);
        let liveness = state.session_liveness.get(id).map(|l| l.status);
        let editing: BTreeSet<&str> = state
            .leases
            .values()
            .filter(|lease| &lease.session_id == id && live_lease(state, lease, now_ms))
            .flat_map(|lease| lease.paths.iter().map(String::as_str))
            .collect();
        let recent: Vec<(&str, Option<u64>)> = activity
            .into_iter()
            .flat_map(|a| {
                a.touched
                    .iter()
                    .filter(|t| !editing.contains(t.path.as_str()))
                    .map(|t| {
                        (
                            t.path.as_str(),
                            current_age(state, now_ms, t.at_ms, a.generation),
                        )
                    })
            })
            .collect();
        let active_age_ms = activity
            .filter(|a| a.generation == state.generation)
            .map(|a| now_ms.saturating_sub(a.last_seen_ms()));
        let state_now = local_agent_state(state, session, now_ms, !editing.is_empty());
        let (host, prefix) = host_and_prefix(id);
        let identity = format!("local:{id}");
        let group = overlap_group(state, &session.workspace_id);
        if matches!(
            state_now,
            AgentState::Editing | AgentState::Active | AgentState::Idle | AgentState::Ended
        ) {
            let label = match session
                .parent
                .as_deref()
                .and_then(|parent| id.strip_prefix(parent))
                .and_then(|rest| rest.strip_prefix('.'))
            {
                Some(agent) => format!(
                    "{host} {prefix} subagent {}",
                    agent.chars().take(8).collect::<String>()
                ),
                None => format!("{host} {prefix}"),
            };
            push_touches(
                touches,
                &group,
                &identity,
                &label,
                editing.iter().copied(),
                recent
                    .iter()
                    .filter(|(_, age)| age.is_some_and(|a| a <= BRIEF_HORIZON_MS))
                    .map(|(path, _)| *path),
            );
        }
        let (editing, recent, more_files) = agent_files(editing, recent);
        rows.push(AgentRow {
            id: Some(identity),
            group: Some(group),
            local: true,
            machine: None,
            more_files,
            host,
            session: prefix,
            session_id: Some(clip(id)),
            workspace_id: clip(&session.workspace_id),
            branch_ref: branch_ref(state, &session.workspace_id),
            task: clip_opt(activity.and_then(|a| a.summary.as_ref())),
            intent: clip_opt(
                state
                    .intents
                    .get(id)
                    .filter(|i| i.generation == state.generation && i.unexpired(now_ms))
                    .map(|i| &i.summary),
            ),
            editing,
            recent,
            state: state_now,
            liveness,
            active_age_ms,
            heard_age_ms: None,
            adopted_by: state.adoptions.get(id).map(|a| clip(&a.session_id)),
            adopted: state
                .adoptions
                .values()
                .filter(|a| &a.session_id == id)
                .take(ADOPTED_SHOWN)
                .map(|a| clip(&a.from))
                .collect(),
        });
    }
}

fn push_peer_agents(
    state: &State,
    now_ms: u64,
    rows: &mut Vec<AgentRow>,
    touches: &mut Vec<Touch>,
) {
    for peer in state.remote_peers.values() {
        let heard_age_ms = current_age(state, now_ms, peer.received_ms, peer.generation);
        let fresh = heard_age_ms.is_some_and(|age| age <= REMOTE_HORIZON_MS);
        let group = overlap_group(state, &peer.workspace_id);
        for work in &peer.publication.work {
            // Participant, host and session are validated IDs, which never contain `:`.
            let identity = format!(
                "peer:{}:{}:{}",
                peer.publication.participant, work.host, work.session
            );
            if fresh {
                let label = format!("{}: {} {}", peer.publication.name, work.host, work.session);
                push_touches(
                    touches,
                    &group,
                    &identity,
                    &label,
                    work.editing.iter().map(String::as_str),
                    work.recent.iter().map(String::as_str),
                );
            }
            let (editing, recent, more_files) = agent_files(
                work.editing.iter().map(String::as_str),
                work.recent
                    .iter()
                    .filter(|p| !work.editing.contains(p))
                    .map(|p| (p.as_str(), None)),
            );
            rows.push(AgentRow {
                id: Some(identity),
                group: Some(group.clone()),
                local: false,
                machine: Some(clip(&peer.publication.name)),
                host: clip(&work.host),
                session: clip(&work.session),
                session_id: None,
                workspace_id: clip(&peer.workspace_id),
                branch_ref: clip_opt(work.branch_ref.as_ref()),
                task: clip_opt(work.summary.as_ref()),
                intent: None,
                more_files,
                editing,
                recent,
                state: match (fresh, work.editing.is_empty()) {
                    (true, false) => AgentState::Editing,
                    (true, true) => AgentState::Published,
                    (false, _) => AgentState::Unheard,
                },
                liveness: None,
                active_age_ms: None,
                heard_age_ms,
                adopted_by: None,
                adopted: Vec::new(),
            });
        }
    }
}

/// Linked worktrees of one repository share their files' relative paths;
/// a teammate's paths are relative to the same repository.
fn overlap_group(state: &State, workspace_id: &str) -> String {
    match state.workspace_git.get(workspace_id) {
        Some(git) => format!("repository:{}", git.repository_id),
        None => format!("workspace:{workspace_id}"),
    }
}

fn overlaps(state: &State, touches: Vec<Touch>) -> Vec<OverlapRow> {
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for id in state.workspaces.keys().rev() {
        names.insert(overlap_group(state, id.as_str()), id.to_string());
    }
    for peer in state.remote_peers.values() {
        names
            .entry(overlap_group(state, &peer.workspace_id))
            .or_insert_with(|| peer.workspace_id.clone());
    }
    type Sessions = BTreeMap<String, String>;
    let mut files: BTreeMap<(String, String), (Sessions, bool)> = BTreeMap::new();
    for touch in touches {
        let entry = files.entry((touch.group, touch.path)).or_default();
        entry.0.insert(touch.session, touch.label);
        entry.1 |= touch.editing;
    }
    let mut rows: Vec<OverlapRow> = files
        .into_iter()
        .filter(|(_, (agents, _))| agents.len() >= 2)
        .map(|((group, path), (agents, editing))| {
            let mut members: Vec<(&String, &String)> =
                agents.iter().map(|(id, label)| (label, id)).collect();
            members.sort();
            let more_agents = count(members.len().saturating_sub(DASHBOARD_PATHS));
            members.truncate(DASHBOARD_PATHS);
            OverlapRow {
                workspace_id: clip(names.get(&group).map_or("", String::as_str)),
                path: clip(&path),
                agents: members.iter().map(|(label, _)| clip(label)).collect(),
                editing,
                members: members.iter().map(|(_, id)| (*id).clone()).collect(),
                more_agents: Some(more_agents),
                group: Some(group),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        (!a.editing, b.agents.len(), &a.path).cmp(&(!b.editing, a.agents.len(), &b.path))
    });
    rows
}

fn notice_rows(state: &State, now_ms: u64) -> (Vec<NoticeRow>, u32) {
    let mut notices: Vec<_> = state.interface_notices.values().flatten().collect();
    notices.sort_by_key(|n| (n.generation != state.generation, u64::MAX - n.at_ms));
    bounded(
        notices.into_iter().map(|n| {
            let (dependents, more_dependents) = clip_paths(&n.dependents, DASHBOARD_PATHS);
            NoticeRow {
                workspace_id: clip(&n.workspace_id),
                path: clip(&n.path),
                by_session: clip_opt(n.by_session.as_ref()),
                changes: n
                    .changes
                    .iter()
                    .take(DASHBOARD_PATHS)
                    .map(|c| ChangeRow {
                        name: clip(&c.name),
                        kind: clip(&c.kind),
                        change: clip(&c.change),
                    })
                    .collect(),
                more_changes: count(n.changes.len().saturating_sub(DASHBOARD_PATHS)),
                dependents,
                more_dependents,
                age_ms: current_age(state, now_ms, n.at_ms, n.generation),
            }
        }),
        DASHBOARD_ITEMS,
        NOTICE_BYTES,
        |row| {
            160 + encoded_strs(&[&row.workspace_id, &row.path])
                + encoded_opt(&row.by_session)
                + row
                    .changes
                    .iter()
                    .map(|c| 40 + encoded_strs(&[&c.name, &c.kind, &c.change]))
                    .sum::<usize>()
                + encoded_all(&row.dependents)
        },
    )
}

fn push_turn_rows(state: &State, now_ms: u64) -> (Vec<PushTurnRow>, u32) {
    let keys: BTreeSet<&String> = state
        .turns
        .iter()
        .filter(|(_, turn)| turn.expires_at_ms > now_ms)
        .map(|(key, _)| key)
        .chain(state.turn_queues.keys())
        .collect();
    section(
        keys.into_iter().filter_map(|key| {
            let holder = state.turns.get(key).filter(|t| t.expires_at_ms > now_ms);
            let waiting = crate::line(&crate::waiting_for(state, key, now_ms), now_ms);
            let (workspace_id, onto) =
                holder.map(|t| (&t.workspace_id, &t.onto)).or_else(|| {
                    state
                        .turn_queues
                        .get(key)
                        .and_then(|q| q.first())
                        .map(|w| (&w.workspace_id, &w.onto))
                })?;
            if holder.is_none() && waiting.is_empty() {
                return None;
            }
            let more_waiting = count(waiting.len().saturating_sub(DASHBOARD_PATHS));
            Some(PushTurnRow {
                workspace_id: clip(workspace_id),
                onto: clip(onto),
                holder: holder.map(|t| clip(&t.turn_id)),
                holder_session: holder.and_then(|t| clip_opt(t.session_id.as_ref())),
                held_ms: holder.map(|t| now_ms.saturating_sub(t.taken_ms)),
                waiting: waiting
                    .into_iter()
                    .take(DASHBOARD_PATHS)
                    .map(|w| QueuedLanding {
                        ticket: clip(&w.ticket),
                        session_id: clip_opt(w.session_id.as_ref()),
                        ..w
                    })
                    .collect(),
                more_waiting,
            })
        }),
        |row| {
            120 + encoded_strs(&[&row.workspace_id, &row.onto])
                + row.holder.as_deref().map_or(0, encoded)
                + row.holder_session.as_deref().map_or(0, encoded)
                + row
                    .waiting
                    .iter()
                    .map(|w| 100 + encoded(&w.ticket) + w.session_id.as_deref().map_or(0, encoded))
                    .sum::<usize>()
        },
    )
}

fn message_rows(state: &State) -> (Vec<MessageRow>, u32) {
    let withdrawn = state
        .message_history
        .values()
        .flatten()
        .filter(|m| m.retracted);
    bounded(
        state
            .messages
            .values()
            .flatten()
            .chain(withdrawn)
            .map(|m| MessageRow {
                workspace_id: clip(&m.workspace_id),
                from: clip_opt(m.from.as_ref()),
                to: match &m.to {
                    Recipient::Session { session_id } => Recipient::Session {
                        session_id: clip(session_id),
                    },
                    Recipient::Paths {
                        paths,
                        at_ms,
                        generation,
                        symbol,
                    } => Recipient::Paths {
                        paths: paths.iter().map(|p| clip(p)).collect(),
                        at_ms: *at_ms,
                        generation: *generation,
                        symbol: clip_opt(symbol.as_ref()),
                    },
                    other => other.clone(),
                },
                text: clip(&m.text),
                paths: clip_paths(&m.paths, DASHBOARD_PATHS).0,
                acknowledged: count(m.acknowledged.len()),
                retracted: m.retracted,
            }),
        DASHBOARD_ITEMS,
        MESSAGE_BYTES,
        |row| {
            160 + encoded(&row.workspace_id)
                + encoded_opt(&row.from)
                + match &row.to {
                    Recipient::Session { session_id } => encoded(session_id),
                    Recipient::Paths { paths, .. } => paths.iter().map(|p| encoded(p)).sum(),
                    _ => 0,
                }
                + encoded(&row.text)
                + encoded_all(&row.paths)
        },
    )
}

fn workspace_rows(state: &State, now_ms: u64) -> (Vec<WorkspaceRow>, u32) {
    bounded(
        state.workspaces.values().map(|w| {
            let id = &w.workspace_id;
            WorkspaceRow {
                group: Some(overlap_group(state, id)),
                workspace_id: clip(id),
                root: clip(&w.root),
                branch_ref: branch_ref(state, id),
                sessions: count(
                    state
                        .sessions
                        .values()
                        .filter(|s| &s.workspace_id == id && s.generation == state.generation)
                        .count(),
                ),
                scan_failure: state.scan_failures.get(id).map(|f| ScanRow {
                    detail: clip(&f.detail),
                    age_ms: current_age(state, now_ms, f.at_ms, f.generation),
                }),
                publishing: state.remote_links.get(id).map(|l| PublishRow {
                    remote: clip(&l.remote),
                    name: clip(&l.name),
                    enabled: l.enabled,
                    withdrawn: l.withdrawn,
                    share_task: l.share_task,
                    sequence: l.sequence,
                }),
                teammates: count(
                    state
                        .remote_peers
                        .values()
                        .filter(|p| &p.workspace_id == id)
                        .count(),
                ),
                coverage: None,
            }
        }),
        DASHBOARD_ITEMS,
        WORKSPACE_BYTES,
        |row| {
            360 + encoded_strs(&[&row.workspace_id, &row.root])
                + encoded_opts(&[&row.group, &row.branch_ref])
                + row.scan_failure.as_ref().map_or(0, |s| encoded(&s.detail))
                + row
                    .publishing
                    .as_ref()
                    .map_or(0, |p| encoded_strs(&[&p.remote, &p.name]))
        },
    )
}

pub(crate) fn dashboard(state: &State, now_ms: u64) -> Dashboard {
    let (all_agents, touches) = agents(state, now_ms);
    let active_agents = count(all_agents.iter().filter(|r| r.state.is_active()).count());
    let (agents, more_agents) = bounded(all_agents, DASHBOARD_AGENTS, AGENT_BYTES, agent_cost);

    let mut editing: Vec<EditRow> = state
        .leases
        .values()
        .filter(|lease| live_lease(state, lease, now_ms))
        .flat_map(|lease| {
            lease.paths.iter().map(move |path| EditRow {
                workspace_id: clip(&lease.workspace_id),
                path: clip(path),
                session_id: clip(&lease.session_id),
                expires_in_ms: lease.expires_at_ms.saturating_sub(now_ms),
                base_unknown: lease.base_unknown.contains(path),
            })
        })
        .collect();
    editing.sort_by(|a, b| (&a.workspace_id, &a.path).cmp(&(&b.workspace_id, &b.path)));
    let (editing, more_editing) = section(editing, |r| {
        120 + encoded_strs(&[&r.workspace_id, &r.path, &r.session_id])
    });

    let (overlaps, more_overlaps) = section(overlaps(state, touches), |r| {
        100 + encoded_strs(&[&r.workspace_id, &r.path])
            + encoded_all(&r.agents)
            + encoded_opt(&r.group)
            + encoded_all(&r.members)
    });

    let (interface_changes, more_interface_changes) = notice_rows(state, now_ms);

    let mut checks: Vec<_> = state.checks.values().flatten().collect();
    checks.sort_by_key(|c| (c.generation != state.generation, u64::MAX - c.recorded_ms));
    let (checks, more_checks) = section(
        checks.into_iter().map(|c| CheckRow {
            workspace_id: clip(&c.workspace_id),
            name: clip(&c.name),
            result: c.result.clone(),
            tree_oid: clip(&c.tree_oid),
            combined: !c.inputs.is_empty(),
            applies: if c.changed_since {
                Applicability::Stale
            } else {
                Applicability::Unknown
            },
            duration_ms: c.duration_ms,
            age_ms: current_age(state, now_ms, c.recorded_ms, c.generation),
        }),
        |r| 200 + encoded_strs(&[&r.workspace_id, &r.name, &r.tree_oid]),
    );

    let (landings, more_landings) = section(
        state.landings.values().flatten().map(|l| LandingRow {
            workspace_id: clip(&l.workspace_id),
            onto: clip(&l.onto),
            commit_oid: clip(&l.commit_oid),
            tree_oid: clip(&l.tree_oid),
            check_id: clip(&l.check_id),
            inputs: count(l.inputs.len()),
        }),
        |r| {
            120 + encoded_strs(&[
                &r.workspace_id,
                &r.onto,
                &r.commit_oid,
                &r.tree_oid,
                &r.check_id,
            ])
        },
    );

    let (push_turns, more_push_turns) = push_turn_rows(state, now_ms);
    let (messages, more_messages) = message_rows(state);

    let (notes, more_notes) = section(
        state.notes.values().flatten().map(|n| NoteRow {
            workspace_id: clip(&n.workspace_id),
            author: clip_opt(n.author.as_ref()),
            text: clip(&n.text),
            paths: clip_paths(&n.paths, DASHBOARD_PATHS).0,
        }),
        |r| {
            80 + encoded_strs(&[&r.workspace_id, &r.text])
                + encoded_opt(&r.author)
                + encoded_all(&r.paths)
        },
    );

    let (workspaces, more_workspaces) = workspace_rows(state, now_ms);

    let (mut heard, mut known) = (BTreeSet::new(), BTreeSet::new());
    for peer in state.remote_peers.values() {
        known.insert(&peer.publication.participant);
        if current_age(state, now_ms, peer.received_ms, peer.generation)
            .is_some_and(|age| age <= REMOTE_HORIZON_MS)
        {
            heard.insert(&peer.publication.participant);
        }
    }

    let (swarms, more_swarms) = crate::swarm::views(state, now_ms);
    Dashboard {
        swarms,
        more_swarms,
        generation: state.generation,
        uptime_ms: None,
        active_agents,
        teammates_heard: count(heard.len()),
        teammates_known: count(known.len()),
        agents,
        more_agents,
        editing,
        more_editing,
        overlaps,
        more_overlaps,
        interface_changes,
        more_interface_changes,
        denials: None,
        checks,
        more_checks,
        landings,
        more_landings,
        push_turns,
        more_push_turns,
        messages,
        more_messages,
        notes,
        more_notes,
        workspaces,
        more_workspaces,
        uninstalled_hosts: state.uninstalled_hosts.keys().cloned().collect(),
        clock_anchor: state.clock_anchor,
        refused_roots: Vec::new(),
        collisions: CollisionList::default(),
    }
}

/// Bound the denials a store recovered, newest first, for a dashboard, with
/// every requester a live semantic refusal pauses, unbounded; `more_*` flags.
pub fn dashboard_denials(
    state: &State,
    claims: &crate::SemanticClaims,
    now_ms: u64,
    conflicts: Vec<DenialRecord>,
    stale_refusals: Vec<DenialRecord>,
    mut semantic_conflicts: Vec<DenialRecord>,
    grants: &BTreeMap<String, u64>,
) -> (Denials, BTreeSet<String>) {
    let mut paused = BTreeSet::new();
    semantic_conflicts.retain(|record| {
        let seen = |lease: &str| {
            record
                .receipt
                .zip(grants.get(lease))
                .is_none_or(|(refused, granted)| *granted < refused)
        };
        record.semantic.as_ref().is_some_and(|s| {
            record
                .holders
                .iter()
                .any(|holder| claims.holds(state, holder, &s.holder_scope, &s.symbol, now_ms, seen))
        }) && paused.insert(record.session_id.clone())
    });
    let rows = |records: Vec<DenialRecord>| -> (Vec<DenialRow>, bool) {
        let (rows, omitted) = bounded(
            records.into_iter().map(|record| {
                let (paths, more_paths) = clip_paths(record.paths, 4);
                DenialRow {
                    session_id: clip(&record.session_id),
                    paths,
                    more_paths,
                    holders: clip_paths(&record.holders, 4).0,
                    age_ms: record
                        .at_ms
                        .zip(record.generation)
                        .and_then(|(at, g)| current_age(state, now_ms, at, g)),
                    semantic: record.semantic,
                }
            }),
            DASHBOARD_ITEMS / 2,
            DENIAL_BYTES,
            |row| {
                100 + encoded(&row.session_id)
                    + encoded_all(&row.paths)
                    + encoded_all(&row.holders)
                    + row.semantic.as_ref().map_or(0, |s| {
                        100 + 2 * encoded(&s.symbol)
                            + encoded(&s.holder_scope)
                            + encoded(&s.requested_scope)
                    })
            },
        );
        (rows, omitted > 0)
    };
    paused.extend(crate::summary::conflict_waiters(state, now_ms, &conflicts));
    let (conflicts, more_conflicts) = rows(conflicts);
    let (stale_refusals, more_stale_refusals) = rows(stale_refusals);
    let denials = Denials {
        deferred_landings: BTreeSet::new(),
        conflicts,
        more_conflicts,
        stale_refusals,
        more_stale_refusals,
        window: DENIAL_WINDOW,
        semantic_conflicts: rows(semantic_conflicts).0,
    };
    (denials, paused)
}

/// The version of the `/api/events` page; a breaking change bumps it.
/// Version 2 added the Live view's facts (issue #491); a version 1 row still
/// reads.
const DASHBOARD_EVENTS_VERSION: u32 = 2;

/// One page of the dashboard's event feed (issue #500, ADR 0013).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DashboardEvents {
    pub version: u32,
    /// The seq to ask after next: the last row's, or the one asked after
    /// when the page is empty.
    pub next: u64,
    pub events: Vec<DashboardEvent>,
}

/// One recorded event, reduced to an allowlist: its seq and type, the first
/// session, workspace and time it names, and the file paths it carries.
/// Every other field, and any added later, is left out, so prompt
/// summaries, message and note text, task lines and payloads never are.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DashboardEvent {
    pub seq: u64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    /// At most `DASHBOARD_PATHS`, each clipped.
    pub paths: Vec<String>,
    pub more_paths: u32,
    /// Version 2, the facts the Live view's cards and wires read: IDs, enums and
    /// numbers only, each from one event type (`detail`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<RefusalKind>,
    /// The host's tool name, clipped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ToolResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SourceOrigin>,
    /// A clock anchor: the wall time at the daemon's `clock_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_ms: Option<u64>,
    /// A landing: the branch it went onto, the commit it made and the
    /// commits it took in. Added to version 2 for the Moments "Landed"
    /// scene (issue #755); version 2 readers ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing: Option<DashboardLanding>,
    /// A held rename: the names it held. Added to version 2 for the Moments
    /// "Rename held" scene (issue #811); version 2 readers ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub renamed: Vec<DashboardRename>,
    /// A message sent or acknowledged: its ID, which pairs the Live view's
    /// "Sent" and "Got" cards (issue #794). Never its text. Added to
    /// version 2; version 2 readers ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// How an acknowledged message reached the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Delivery>,
}

/// One name a held write renamed (to `to`) or removed (`to` absent) in
/// `file`, clipped. Repository text, never instructions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DashboardRename {
    pub file: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// What a landing served to the feed: Git names and object IDs, clipped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DashboardLanding {
    pub onto: String,
    pub commit: String,
    /// At most `DASHBOARD_PATHS` commits.
    pub inputs: Vec<String>,
}

impl DashboardEvents {
    /// The page read after `after`, its rows in seq order.
    pub fn new(after: u64, events: Vec<DashboardEvent>) -> Self {
        Self {
            version: DASHBOARD_EVENTS_VERSION,
            next: events.last().map_or(after, |event| event.seq),
            events,
        }
    }
}

impl DashboardEvent {
    /// A row bounded as the rest of the view is: every string clipped to
    /// `DASHBOARD_TEXT`, at most `DASHBOARD_PATHS` paths.
    pub fn new(
        seq: u64,
        kind: &str,
        session_id: Option<&str>,
        workspace_id: Option<&str>,
        at_ms: Option<u64>,
        found: Vec<String>,
    ) -> Self {
        let (paths, more_paths) = clip_paths(found, DASHBOARD_PATHS);
        Self {
            seq,
            kind: clip(kind),
            session_id: session_id.map(clip),
            workspace_id: workspace_id.map(clip),
            at_ms,
            paths,
            more_paths,
            peer_session_id: None,
            refusal: None,
            tool: None,
            result: None,
            origin: None,
            wall_ms: None,
            clock_ms: None,
            landing: None,
            renamed: Vec::new(),
            message_id: None,
            via: None,
        }
    }

    /// The row with the version 2 facts `event` carries: a refusal's kind
    /// and peer, an operation's tool and result, a source observation's
    /// origin and a clock anchor. Every other field,
    /// such as an input digest, stays out.
    pub fn detail(mut self, event: &Event) -> Self {
        match event {
            Event::WriteRefused {
                kind,
                peer_session_id,
                renamed,
                ..
            } => {
                self.refusal = Some(*kind);
                self.peer_session_id = clip_opt(peer_session_id.as_ref());
                self.renamed = renamed
                    .iter()
                    .take(DASHBOARD_PATHS)
                    .map(|held| DashboardRename {
                        file: clip(&held.path),
                        name: clip(&held.name),
                        to: clip_opt(held.to.as_ref()),
                    })
                    .collect();
            }
            Event::OperationObserved { observation } => {
                self.tool = Some(clip(&observation.tool));
                self.result = Some(observation.result);
            }
            Event::Landed { landing } => {
                self.landing = Some(DashboardLanding {
                    onto: clip(&landing.onto),
                    commit: clip(&landing.commit_oid),
                    inputs: clip_paths(&landing.inputs, DASHBOARD_PATHS).0,
                });
            }
            // The sender is the message's `from`, which the generic walk
            // doesn't read as a session.
            Event::MessageSent { message, .. } => {
                self.session_id = clip_opt(message.from.as_ref());
                self.message_id = Some(clip(&message.message_id));
            }
            Event::MessageAcknowledged {
                message_id, via, ..
            } => {
                self.message_id = Some(clip(message_id));
                self.via = *via;
            }
            Event::SourceObserved { origin, .. } => self.origin = Some(*origin),
            Event::ClockAnchored { anchor } => {
                self.wall_ms = Some(anchor.wall_ms);
                self.clock_ms = Some(anchor.clock_ms);
            }
            _ => {}
        }
        self
    }
}
