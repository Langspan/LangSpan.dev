//! Reservations and observations for interactive swarms (ADR 0063).
//! The launcher and the host report independently. A session can join before
//! its launcher reports the pane, and either report can arrive twice.
use crate::*;

mod add;
mod end;
mod handoff;
mod headless;
mod notices;
mod rebind;
pub(crate) use add::expired_requests;
pub(crate) use handoff::lead_write;
pub(crate) use notices::{confirm_notices, wait_notice};
pub(crate) use rebind::{check_replaced, message_recipient};

pub const MAX_SWARM: usize = 4;
pub const SWARM_HOSTS: &[&str] = &[CLAUDE_CODE_HOST, CODEX_HOST, ANTIGRAVITY_HOST, GROK_HOST];
const JOIN_WAIT_MS: u64 = 20_000;
/// Every pane of a start is opened by then.
const OPEN_WAIT_MS: u64 = 60_000;
const SILENT_MS: u64 = 120_000;
/// After this long without a sign, a member is told as silent.
pub const STILL_MS: u64 = 600_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SwarmTarget {
    Private { socket: String, session: String },
    Enclosing { session_id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwarmTerminal {
    pub socket_path: String,
    pub control_pane: String,
    pub window_id: String,
    pub target: SwarmTarget,
}

fn tmux_id(value: &str, prefix: char) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit()))
}

impl SwarmTerminal {
    fn valid(&self, swarm_id: &str) -> bool {
        self.socket_path.starts_with('/')
            && self.socket_path.len() <= 255
            && !self.socket_path.chars().any(char::is_control)
            && tmux_id(&self.control_pane, '%')
            && tmux_id(&self.window_id, '@')
            && match &self.target {
                SwarmTarget::Enclosing { session_id } => tmux_id(session_id, '$'),
                SwarmTarget::Private { socket, session } => {
                    session == &format!("langspan-{swarm_id}")
                        && socket.strip_prefix("langspan-").is_some_and(|s| {
                            s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                        && self.socket_path.rsplit('/').next() == Some(socket)
                }
            }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SwarmExitReason {
    LeadEnded,
    OwnerEnded,
    AllLeft,
    PaneClosed,
    ServerGone,
    SessionEnded,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwarmEnd {
    pub reason: SwarmExitReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub at: Stamp,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwarmReservation {
    pub name: String,
    pub host: String,
    pub session_id: String,
    pub lead: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum SwarmStep {
    PaneClosed {
        member: String,
    },
    Opened {
        terminal: SwarmTerminal,
    },
    ServerGone,
    Unstarted {
        member: String,
        reason: String,
    },
    Started {
        member: String,
        pane_id: String,
        pid: u32,
    },
    Exited {
        member: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    Permission,
    Question,
    NotJoined,
    Idle,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SwarmMemberState {
    Requested,
    Unstarted,
    Reserved,
    Started,
    Joined,
    Exited,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwarmPane {
    pub pane_id: String,
    pub pid: u32,
    pub started: Stamp,
    /// An anchored start lets the join deadline survive a daemon restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_wall_ms: Option<u64>,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaitSource {
    #[default]
    Hooks,
    Inferred,
    Unknown,
}

type SourceLabel = WaitSource;

fn hooks() -> SourceLabel {
    WaitSource::Hooks
}

fn read_source<'de, D: serde::Deserializer<'de>>(input: D) -> Result<SourceLabel, D::Error> {
    WaitSource::deserialize(input)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmWait {
    pub kind: WaitKind,
    pub since: Stamp,
    #[serde(default = "hooks", deserialize_with = "read_source")]
    pub wait_source: WaitSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct SwarmJoin {
    pub(crate) at: Stamp,
    pub(crate) event: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmMember {
    #[serde(flatten)]
    pub reservation: SwarmReservation,
    pub state: SwarmMemberState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) joined: Option<SwarmJoin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<Stamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_wall_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unstarted_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_reason: Option<SwarmExitReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<SwarmPane>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<SwarmWait>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Swarm {
    pub swarm_id: String,
    pub workspace_id: String,
    pub members: Vec<SwarmMember>,
    pub started: Stamp,
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub headless: bool,
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<SwarmTerminal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<SwarmEnd>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ledger: Vec<LedgerTask>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    claim_history_by_task: BTreeMap<String, crate::ledger::ClaimHistory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_notices: Vec<(u64, String)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    session_exit_notices: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "crate::is_zero_u64")]
    notice_sequence: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    agy_member_by_reserved_id: BTreeMap<String, String>,
}

/// Only the reserved roster enters a member's brief.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmBrief {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<(u64, String)>,
    pub swarm_id: String,
    pub members: Vec<SwarmReservation>,
    pub lead: String,
    pub is_lead: bool,
    pub max_members: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmWaitingMember {
    pub session_id: String,
    pub kind: WaitKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmView {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub notice_count: u32,
    #[serde(flatten)]
    pub swarm: Swarm,
    /// Workers that left a run of more than four, by name: a swarm that no
    /// longer fits its section would not be shown at all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    /// Why the last reply of an idle member failed, by name: the error type
    /// its tool gave.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub failures: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<SwarmWaitingMember>,
}

pub(crate) fn live_in<'a>(state: &'a State, workspace: &str) -> Option<&'a Swarm> {
    state
        .swarms
        .values()
        .find(|s| s.running() && s.workspace_id == workspace)
}

pub(crate) fn workspace_busy() -> CoreError {
    error(
        "workspace_busy",
        "A swarm is running in this workspace. Closing the terminal leaves its panes running. Run `langspan swarm stop` first.",
    )
}

fn invalid(message: &str) -> CoreError {
    error("invalid_swarm", message)
}

fn validate_reservation(state: &State, r: &SwarmReservation) -> Result<(), CoreError> {
    if !SWARM_HOSTS.contains(&r.host.as_str()) {
        return Err(error(
            "host_not_offered",
            "Choose Claude Code, Codex, Antigravity or Grok Build for this swarm.",
        ));
    }
    validate_id(&r.name, "member name")?;
    validate_id(&r.session_id, "reserved session ID")?;
    check_replaced(state, &r.session_id)?;
    if r.session_id
        .split_once('.')
        .is_none_or(|(host, id)| host != r.host || id.is_empty())
    {
        return Err(invalid(
            "A reserved session ID must start with its host name and a dot.",
        ));
    }
    if state.sessions.contains_key(r.session_id.as_str())
        || state.swarms.values().filter(|s| s.running()).any(|s| {
            s.members
                .iter()
                .any(|m| m.reservation.session_id == r.session_id)
        })
    {
        return Err(invalid("That session is already registered or reserved."));
    }
    Ok(())
}

fn reserve(
    state: &State,
    swarm_id: &str,
    workspace: &str,
    roster: &[SwarmReservation],
    started: Stamp,
) -> Result<Swarm, CoreError> {
    validate_id(swarm_id, "swarm ID")?;
    validate_known_workspace(state, workspace)?;
    if live_in(state, workspace).is_some() {
        return Err(workspace_busy());
    }
    if state.swarms.contains_key(swarm_id) {
        return Err(invalid("That swarm ID is already in use."));
    }
    if !(1..=MAX_SWARM).contains(&roster.len()) || roster.iter().filter(|r| r.lead).count() != 1 {
        return Err(invalid(
            "A swarm has one to four members, including exactly one lead.",
        ));
    }
    let mut names = BTreeSet::new();
    let mut sessions = BTreeSet::new();
    for r in roster {
        validate_reservation(state, r)?;
        if !names.insert(&r.name) || !sessions.insert(&r.session_id) {
            return Err(invalid("Each member needs a distinct name and session ID."));
        }
    }
    let members = roster
        .iter()
        .cloned()
        .map(|reservation| SwarmMember {
            reservation,
            state: SwarmMemberState::Reserved,
            requested: None,
            requested_wall_ms: None,
            unstarted_reason: None,
            exit_reason: None,
            pane: None,
            joined: None,
            waiting: None,
        })
        .collect();
    Ok(new_swarm(swarm_id, workspace, started, members, false))
}

fn new_swarm(
    swarm_id: &str,
    workspace: &str,
    started: Stamp,
    members: Vec<SwarmMember>,
    headless: bool,
) -> Swarm {
    Swarm {
        headless,
        pending_notices: Vec::new(),
        session_exit_notices: BTreeMap::new(),
        notice_sequence: 0,
        agy_member_by_reserved_id: BTreeMap::new(),
        swarm_id: swarm_id.into(),
        workspace_id: workspace.into(),
        started,
        members,
        stopped: false,
        terminal: None,
        ended: None,
        ledger: Vec::new(),
        claim_history_by_task: BTreeMap::new(),
    }
}

impl Swarm {
    fn lists(&self, m: &SwarmMember) -> bool {
        self.ended.is_some()
            || self.members.len() <= MAX_SWARM
            || m.live()
            || (m.reservation.lead && m.state == SwarmMemberState::Exited)
    }

    fn running(&self) -> bool {
        !self.stopped && self.ended.is_none()
    }

    /// Roster responses have their own byte budget. Members read tasks through TaskList.
    fn roster(&self) -> Self {
        Self {
            pending_notices: Vec::new(),
            session_exit_notices: BTreeMap::new(),
            notice_sequence: 0,
            agy_member_by_reserved_id: BTreeMap::new(),
            swarm_id: self.swarm_id.clone(),
            workspace_id: self.workspace_id.clone(),
            members: self.members.clone(),
            started: self.started,
            headless: self.headless,
            stopped: self.stopped,
            terminal: self.terminal.clone(),
            ended: self.ended.clone(),
            ledger: Vec::new(),
            claim_history_by_task: BTreeMap::new(),
        }
    }

    pub(crate) fn claim_history(&self, task_id: &str) -> Option<&crate::ledger::ClaimHistory> {
        self.claim_history_by_task.get(task_id)
    }

    pub(crate) fn set_claim_history(
        &mut self,
        task_id: &str,
        history: crate::ledger::ClaimHistory,
    ) {
        self.claim_history_by_task.insert(task_id.into(), history);
    }

    fn member(&mut self, name: &str) -> Result<&mut SwarmMember, CoreError> {
        self.members
            .iter_mut()
            .find(|m| m.reservation.name == name)
            .ok_or_else(|| invalid("That member name is not reserved in this swarm."))
    }

    fn active_session<'a>(&self, state: &'a State, id: &str) -> Result<&'a Session, CoreError> {
        check_replaced(state, id)?;
        let session = current_session(state, id)?;
        if session.workspace_id != self.workspace_id
            || session.headless != self.headless
            || (self.headless && sessions::finished(state, id))
            || state.activity.get(id).is_some_and(|a| a.ended)
        {
            return Err(invalid(
                "The session must be active and interactive in the swarm's workspace.",
            ));
        }
        Ok(session)
    }

    fn session(&mut self, state: &State, id: &str) -> Result<&mut SwarmMember, CoreError> {
        self.active_session(state, id)?;
        self.members
            .iter_mut()
            .find(|m| m.reservation.session_id == id)
            .ok_or_else(|| invalid("That session is not reserved in this swarm."))
    }
}

/// Compute the next roster. Decisions and replay
/// use the same transitions. An invalid event cannot partly change a swarm.
fn next(state: &State, event: &Event) -> Result<Swarm, CoreError> {
    let id = match event {
        Event::HeadlessMemberJoined {
            swarm_id,
            session_id,
            lead,
            at,
        } => {
            return headless::join(state, swarm_id, session_id, *lead, *at);
        }
        Event::SwarmStarted {
            swarm_id,
            workspace_id,
            members,
            at,
        } => return reserve(state, swarm_id, workspace_id, members, *at),
        Event::SwarmOpened { swarm_id, .. }
        | Event::SwarmEnded { swarm_id, .. }
        | Event::SwarmMemberRequested { swarm_id, .. }
        | Event::SwarmMemberUnstarted { swarm_id, .. }
        | Event::SwarmMemberStarted { swarm_id, .. }
        | Event::SwarmJoinObserved { swarm_id, .. }
        | Event::SwarmMemberJoined { swarm_id, .. }
        | Event::SwarmMemberRebound { swarm_id, .. }
        | Event::SwarmMemberExited { swarm_id, .. }
        | Event::SwarmPaneClosed { swarm_id, .. }
        | Event::SessionWaitingObserved { swarm_id, .. }
        | Event::SwarmStopped { swarm_id } => swarm_id,
        _ => return Err(error("invalid_event", "Expected a swarm event.")),
    };
    let mut swarm = state
        .swarms
        .get(id)
        .ok_or_else(|| invalid("No swarm has that ID."))?
        .clone();
    transition(&mut swarm, state, event)?;
    Ok(swarm)
}

fn transition(swarm: &mut Swarm, state: &State, event: &Event) -> Result<(), CoreError> {
    if swarm.headless && !headless::accepts(event) {
        return Err(invalid("A headless swarm has no panes."));
    }
    if !swarm.running()
        && !matches!(event, Event::SwarmStopped { .. })
        && (swarm.stopped
            || !matches!(
                event,
                Event::SwarmMemberExited { .. } | Event::SwarmPaneClosed { .. }
            ))
    {
        return Err(invalid("That swarm has stopped."));
    }
    match event {
        Event::SwarmOpened { terminal, .. } => {
            if !terminal.valid(&swarm.swarm_id)
                || swarm.terminal.as_ref().is_some_and(|old| old != terminal)
            {
                return Err(invalid(
                    "The swarm needs one valid, permanent terminal location.",
                ));
            }
            swarm.terminal = Some(terminal.clone());
        }
        Event::SwarmEnded { end, .. } => {
            swarm.apply_end(end)?;
        }
        Event::SwarmMemberRequested {
            by,
            host,
            session_id,
            at,
            wall_ms,
            ..
        } => {
            add::request(swarm, state, by, host, session_id, *at, *wall_ms)?;
        }
        Event::SwarmMemberUnstarted { member, reason, .. } => {
            swarm.unopened(member, reason)?;
        }
        Event::SwarmMemberStarted { member, pane, .. } => {
            if pane.pid == 0 || !tmux_id(&pane.pane_id, '%') {
                return Err(invalid(
                    "A started pane needs a numeric % pane ID and a nonzero process ID.",
                ));
            }
            let member = swarm.member(member)?;
            if member.state == SwarmMemberState::Unstarted
                || member.request_expired(state, pane.started.at_ms)
            {
                return Err(invalid(
                    "This request has expired or failed. Ask the lead to add another member.",
                ));
            }
            if let Some(first) = &member.pane {
                if first.pane_id != pane.pane_id || first.pid != pane.pid {
                    return Err(invalid(
                        "A different pane was already recorded for that member.",
                    ));
                }
            } else {
                member.pane = Some(pane.clone());
                if matches!(
                    member.state,
                    SwarmMemberState::Reserved | SwarmMemberState::Requested
                ) {
                    member.state = SwarmMemberState::Started;
                }
            }
        }
        Event::SwarmJoinObserved {
            session_id,
            host_event,
            at,
            ..
        } => {
            swarm
                .session(state, session_id)?
                .observe_join(state.generation, host_event, *at)?;
        }
        Event::SwarmMemberJoined { session_id, .. } => {
            let member = swarm.session(state, session_id)?;
            if matches!(
                member.state,
                SwarmMemberState::Requested | SwarmMemberState::Unstarted
            ) {
                return Err(invalid("That requested member has no started pane."));
            }
            if member.state == SwarmMemberState::Exited {
                return Err(invalid("That swarm member has exited."));
            }
            member.state = SwarmMemberState::Joined;
        }
        Event::SwarmMemberRebound {
            member,
            pane_id,
            from,
            to,
            ..
        } => {
            rebind::transfer(swarm, state, member, pane_id, from, to)?;
        }
        Event::SwarmPaneClosed { member, .. } => {
            if swarm.member(member)?.state != SwarmMemberState::Exited {
                return Err(invalid("The session must already have exited."));
            }
            swarm.close_pane(member)?;
        }
        Event::SwarmMemberExited {
            member,
            reason,
            notify_lead,
            ..
        } => swarm.exit_member(state, member, *reason, *notify_lead)?,
        Event::SessionWaitingObserved {
            session_id,
            waiting,
            wait_source,
            at,
            ..
        } => {
            swarm.session(state, session_id)?.observe_wait(
                *waiting,
                wait_source.as_deref(),
                *at,
            )?;
        }
        Event::SwarmStopped { .. } => {
            swarm.stopped = true;
            for member in &mut swarm.members {
                member.waiting = None;
            }
        }
        _ => {
            return Err(error(
                "invalid_event",
                "Expected a swarm member or stop event.",
            ));
        }
    }
    Ok(())
}

fn server_gone(state: &State, swarm_id: &str, at: Stamp) -> Result<Decision, CoreError> {
    let mut swarm = state
        .swarms
        .get(swarm_id)
        .ok_or_else(|| invalid("No swarm has that ID."))?
        .clone();
    let mut events = Vec::new();
    if !swarm.stopped {
        let reason = SwarmExitReason::ServerGone;
        for m in &swarm.members {
            if m.state != SwarmMemberState::Exited {
                events.push(Event::SwarmMemberExited {
                    notify_lead: false,
                    swarm_id: swarm_id.into(),
                    member: m.reservation.name.clone(),
                    reason: Some(reason),
                });
            }
        }
        if swarm.ended.is_none() {
            events.push(Event::SwarmEnded {
                swarm_id: swarm_id.into(),
                end: SwarmEnd {
                    reason: SwarmExitReason::ServerGone,
                    at,
                    summary: None,
                },
            });
        }
        for event in &events {
            transition(&mut swarm, state, event)?;
        }
    }
    Ok(Decision {
        events,
        outcome: Outcome::Swarm {
            swarm: Box::new(swarm.roster()),
        },
    })
}

fn get(
    state: &State,
    workspace_id: &WorkspaceId,
    swarm_id: Option<&str>,
) -> Result<Decision, CoreError> {
    let workspace_id = workspace_id.as_str();
    validate_known_workspace(state, workspace_id)?;
    let swarm = match swarm_id {
        Some(id) => state
            .swarms
            .get(id)
            .filter(|s| !s.stopped && s.workspace_id == workspace_id),
        None => live_in(state, workspace_id),
    }
    .ok_or_else(|| match swarm_id {
        Some(id) => invalid(&format!(
            "No running or ended swarm named {id} in this workspace."
        )),
        None => invalid("No swarm is running in this workspace."),
    })?;
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Swarm {
            swarm: Box::new(swarm.roster()),
        },
    })
}

fn wall_time(state: &State, at: Stamp) -> Option<u64> {
    state
        .clock_anchor
        .filter(|a| a.generation == at.generation)
        .map(|a| a.wall(at.at_ms))
}

pub(crate) fn decide_swarm(
    state: &State,
    command: &Command,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let at = Stamp {
        at_ms: now_ms,
        generation: state.generation,
    };
    let event = match command {
        Command::SwarmGet {
            workspace_id,
            swarm_id,
        } => {
            return get(state, workspace_id, swarm_id.as_deref());
        }
        Command::SwarmEnd {
            swarm_id,
            by,
            confirmed,
            summary,
        } => {
            let swarm = state
                .swarms
                .get(swarm_id)
                .ok_or_else(|| invalid("No swarm has that ID."))?;
            swarm.end_request(state, by.as_ref(), *confirmed, summary.clone(), at)?
        }
        Command::SwarmAdd {
            swarm_id,
            by,
            host,
            session_id,
        } => Event::SwarmMemberRequested {
            swarm_id: swarm_id.clone(),
            by: by.clone(),
            host: host.clone(),
            session_id: session_id.as_str().into(),
            at,
            wall_ms: wall_time(state, at),
        },
        Command::SwarmHeadless { session_id, start } => {
            headless::event(state, session_id, start.as_deref(), at)?
        }
        Command::SwarmStart {
            swarm_id,
            workspace_id,
            members,
        } => Event::SwarmStarted {
            swarm_id: swarm_id.clone(),
            workspace_id: workspace_id.clone(),
            members: members.clone(),
            at,
        },
        Command::SwarmAttach {
            swarm_id,
            session_id,
            member,
            pane_id,
            join_event,
        } => rebind::attach(
            state,
            swarm_id,
            session_id,
            member.as_deref(),
            pane_id.as_deref(),
            join_event.as_deref(),
        )?,
        Command::ObserveSwarm { swarm_id, step } => match step {
            SwarmStep::PaneClosed { member }
                if state.swarms.get(swarm_id).is_some_and(|s| {
                    s.members.iter().any(|m| {
                        m.reservation.name == *member && m.state == SwarmMemberState::Exited
                    })
                }) =>
            {
                Event::SwarmPaneClosed {
                    swarm_id: swarm_id.clone(),
                    member: member.clone(),
                }
            }
            SwarmStep::PaneClosed { member } => Event::SwarmMemberExited {
                notify_lead: false,
                swarm_id: swarm_id.clone(),
                member: member.clone(),
                reason: Some(SwarmExitReason::PaneClosed),
            },
            SwarmStep::Unstarted { member, reason } => Event::SwarmMemberUnstarted {
                swarm_id: swarm_id.clone(),
                member: member.clone(),
                reason: reason.clone(),
            },
            SwarmStep::Opened { terminal } => Event::SwarmOpened {
                swarm_id: swarm_id.clone(),
                terminal: terminal.clone(),
            },
            SwarmStep::ServerGone => return server_gone(state, swarm_id, at),
            SwarmStep::Started {
                member,
                pane_id,
                pid,
            } => Event::SwarmMemberStarted {
                swarm_id: swarm_id.clone(),
                member: member.clone(),
                pane: SwarmPane {
                    pane_id: pane_id.clone(),
                    pid: *pid,
                    started: at,
                    started_wall_ms: wall_time(state, at),
                },
            },
            SwarmStep::Exited { member } => Event::SwarmMemberExited {
                notify_lead: false,
                reason: None,
                swarm_id: swarm_id.clone(),
                member: member.clone(),
            },
        },
        Command::ObserveSessionWaiting {
            session_id,
            waiting,
            wait_source,
        } => {
            let session = current_session(state, session_id)?;
            let swarm = live_in(state, &session.workspace_id)
                .ok_or_else(|| invalid("This workspace has no running swarm."))?;
            Event::SessionWaitingObserved {
                swarm_id: swarm.swarm_id.clone(),
                session_id: session_id.clone(),
                waiting: *waiting,
                wait_source: wait_source.clone(),
                at,
            }
        }
        Command::SwarmStop { swarm_id } => Event::SwarmStopped {
            swarm_id: swarm_id.clone(),
        },
        _ => return Err(error("invalid_command", "Expected a swarm command.")),
    };
    member_decision(state, command, event, at)
}

fn member_decision(
    state: &State,
    command: &Command,
    event: Event,
    at: Stamp,
) -> Result<Decision, CoreError> {
    let mut after = next(state, &event)?;
    let changed = state.swarms.get(&after.swarm_id) != Some(&after);
    let newly_held =
        permission_leases(state, &event).any(|id| !state.permission_holds.contains_key(id));
    let mut events: Vec<_> = (changed || newly_held)
        .then_some(event)
        .into_iter()
        .collect();
    if changed
        && let Command::SwarmAttach {
            swarm_id,
            session_id,
            join_event: Some(host_event),
            ..
        } = command
    {
        let observed = Event::SwarmJoinObserved {
            swarm_id: swarm_id.clone(),
            session_id: session_id.as_str().into(),
            host_event: host_event.clone(),
            at,
        };
        transition(&mut after, state, &observed)?;
        events.push(observed);
    }
    if changed && let Some(event) = after.all_left(at) {
        transition(&mut after, state, &event)?;
        events.push(event);
    }
    Ok(Decision {
        events,
        outcome: Outcome::Swarm {
            swarm: Box::new(after.roster()),
        },
    })
}

fn permission_leases<'a>(state: &'a State, event: &'a Event) -> impl Iterator<Item = &'a String> {
    let prompt = match event {
        Event::SessionWaitingObserved {
            session_id,
            waiting: Some(WaitKind::Permission),
            wait_source: None,
            at,
            ..
        } => Some((session_id, at)),
        _ => None,
    };
    prompt.into_iter().flat_map(|(session_id, at)| {
        state
            .leases
            .values()
            .filter(move |lease| {
                lease.session_id == *session_id
                    && lease.operation.is_some()
                    && lease.status == LeaseStatus::Active
                    && lease.generation == at.generation
                    && lease.expires_at_ms > at.at_ms
            })
            .map(|lease| &lease.lease_id)
    })
}

pub(crate) fn apply_swarm(state: &mut State, event: &Event) -> Result<(), CoreError> {
    let after = next(state, event)?;
    state.permission_holds.retain(|id, swarm_id| {
        *swarm_id != after.swarm_id
            || state.leases.get(id).is_some_and(|lease| {
                after.running()
                    && after.members.iter().any(|member| {
                        member.reservation.session_id == lease.session_id
                            && matches!(
                                member.waiting,
                                Some(SwarmWait {
                                    kind: WaitKind::Permission,
                                    wait_source: WaitSource::Hooks,
                                    ..
                                })
                            )
                    })
            })
    });
    let held: Vec<_> = permission_leases(state, event).cloned().collect();
    state
        .permission_holds
        .extend(held.into_iter().map(|id| (id, after.swarm_id.clone())));
    if let Event::SwarmMemberRebound { from, to, .. } = event
        && from != to
    {
        let old = SessionId::from(from.as_str());
        state.invalidate_session_leases(&old);
        state
            .replaced_sessions
            .insert(old, after.workspace_id.as_str().into());
    }
    state.swarms.insert(after.swarm_id.clone(), after);
    Ok(())
}

/// SessionEnd already identifies the registered member and its workspace.
pub(crate) fn session_exit(state: &State, session: &Session, now: u64) -> Vec<Event> {
    session_exits(state, now, |workspace, id| {
        workspace == session.workspace_id && id == session.session_id
    })
}

pub(crate) fn session_exits(
    state: &State,
    now: u64,
    ended: impl Fn(&str, &str) -> bool,
) -> Vec<Event> {
    let mut events = Vec::new();
    for swarm in state.swarms.values().filter(|s| !s.stopped) {
        let mut count = 0;
        for member in swarm
            .members
            .iter()
            .filter(|m| m.live() && ended(&swarm.workspace_id, &m.reservation.session_id))
        {
            count += 1;
            events.push(Event::SwarmMemberExited {
                notify_lead: swarm.running() && !member.reservation.lead,
                reason: Some(SwarmExitReason::SessionEnded),
                swarm_id: swarm.swarm_id.clone(),
                member: member.reservation.name.clone(),
            });
        }
        if count > 0
            && swarm.running()
            && swarm.members.iter().filter(|m| m.live()).count() == count
        {
            events.push(swarm.ended_event(
                SwarmExitReason::AllLeft,
                Stamp {
                    generation: state.generation,
                    at_ms: now,
                },
                None,
            ));
        }
    }
    events
}

pub(crate) fn brief(state: &State, session: &Session) -> Option<SwarmBrief> {
    let swarm = live_in(state, &session.workspace_id)?;
    let me = swarm.members.iter().find(|m| {
        m.state == SwarmMemberState::Joined && m.reservation.session_id == session.session_id
    })?;
    let lead = swarm.members.iter().find(|m| m.reservation.lead)?;
    Some(SwarmBrief {
        notices: if me.reservation.lead {
            swarm.pending_notices.iter().take(8).cloned().collect()
        } else {
            Vec::new()
        },
        swarm_id: swarm.swarm_id.clone(),
        members: swarm
            .members
            .iter()
            .filter(|m| m.live())
            .map(|m| m.reservation.clone())
            .collect(),
        is_lead: me.reservation.lead,
        lead: lead.reservation.session_id.clone(),
        max_members: MAX_SWARM,
    })
}

impl Stamp {
    /// How long ago this was; after a restart, since the coordinator is back.
    fn age(self, state: &State, now: u64) -> Option<u64> {
        let from = match self.generation == state.generation {
            true => self.at_ms,
            false => state.clock_anchor?.clock_ms,
        };
        Some(now.saturating_sub(from))
    }
}

impl SwarmMember {
    fn observe_join(
        &mut self,
        generation: u64,
        host_event: &str,
        at: Stamp,
    ) -> Result<(), CoreError> {
        if self.state != SwarmMemberState::Joined
            || self.joined.is_some()
            || at.generation != generation
            || !matches!(
                (self.reservation.host.as_str(), host_event),
                (
                    CLAUDE_CODE_HOST | CODEX_HOST | ANTIGRAVITY_HOST | GROK_HOST,
                    "SessionStart"
                ) | (ANTIGRAVITY_HOST, "PreInvocation")
            )
        {
            return Err(invalid("Expected the joined session's first start hook."));
        }
        self.joined = Some(SwarmJoin {
            at,
            event: host_event.into(),
        });
        Ok(())
    }

    fn observe_wait(
        &mut self,
        waiting: Option<WaitKind>,
        source: Option<&str>,
        at: Stamp,
    ) -> Result<(), CoreError> {
        if self.state != SwarmMemberState::Joined || waiting == Some(WaitKind::NotJoined) {
            return Err(invalid(
                "Only a joined session can report a permission prompt, question or idle pane.",
            ));
        }
        let source = match source {
            None => hooks(),
            Some("inferred") if matches!(waiting, None | Some(WaitKind::Permission)) => {
                WaitSource::Inferred
            }
            _ => return Err(invalid("Only a permission wait can be inferred.")),
        };
        if self.waiting.map(|w| (w.kind, w.wait_source)) != waiting.map(|kind| (kind, source)) {
            self.waiting = waiting.map(|kind| SwarmWait {
                kind,
                since: at,
                wait_source: source,
            });
        }
        Ok(())
    }

    fn dashboard_bytes(&self, waiting: Option<SwarmWait>) -> usize {
        let decimal = |n: u64| n.checked_ilog10().unwrap_or(0) as usize + 1;
        let stamp = |at: Stamp| 24 + decimal(at.generation) + decimal(at.at_ms);
        let pane = self.pane.as_ref().map_or(0, |p| {
            42 + p.pane_id.len()
                + decimal(p.pid.into())
                + stamp(p.started)
                + p.started_wall_ms.map_or(0, |ms| 20 + decimal(ms))
        });
        let fields = 72
            + pane
            + waiting.map_or(0, |w| 67 + stamp(w.since))
            + self.joined.as_ref().map_or(0, |j| 41 + stamp(j.at))
            + self.exit_reason.map_or(0, |_| 32);
        fields.max(345)
            + self
                .unstarted_reason
                .as_ref()
                .map_or(0, |r| 24 + 6 * r.len())
            + self.requested.map_or(0, |at| 14 + stamp(at))
            + self.requested_wall_ms.map_or(0, |ms| 22 + decimal(ms))
            + self.reservation.name.len()
            + self.reservation.session_id.len()
            + self.reservation.host.len()
    }

    fn departed_lead(&self) -> bool {
        self.reservation.lead && self.exit_reason == Some(SwarmExitReason::PaneClosed)
    }

    /// Silence is all there is to see where a tool reports no end of a reply
    /// (Antigravity), or none that failed (Codex): the member may be idle, or
    /// at one long command.
    fn silent(&self, state: &State, now: u64) -> Option<SwarmWait> {
        let limit = match self.reservation.host == crate::ANTIGRAVITY_HOST {
            true => SILENT_MS,
            false => STILL_MS,
        };
        let seen = state.activity.get(&self.reservation.session_id)?;
        let since = Stamp {
            at_ms: seen.last_seen_ms(),
            generation: seen.generation,
        };
        (since.age(state, now)? >= limit).then_some(SwarmWait {
            kind: WaitKind::Idle,
            wait_source: WaitSource::Unknown,
            since,
        })
    }

    pub(crate) fn wait(&self, state: &State, now: u64, swarm: &Swarm) -> Option<SwarmWait> {
        if !swarm.running() {
            return None;
        }
        if self.departed_lead() {
            return Some(SwarmWait {
                kind: WaitKind::Question,
                wait_source: WaitSource::Unknown,
                since: self.pane.as_ref()?.started,
            });
        }
        let never_opened = SwarmWait {
            kind: WaitKind::NotJoined,
            wait_source: WaitSource::Unknown,
            since: swarm.started,
        };
        match self.state {
            SwarmMemberState::Joined => {
                let ends = self.reservation.host != crate::ANTIGRAVITY_HOST;
                let told = self.waiting.filter(|w| ends || w.kind != WaitKind::Idle);
                return told.or_else(|| self.silent(state, now));
            }
            SwarmMemberState::Reserved => {
                let age = swarm.started.age(state, now)?;
                return (age > OPEN_WAIT_MS).then_some(never_opened);
            }
            SwarmMemberState::Started => {}
            _ => return self.waiting,
        }
        let pane = self.pane.as_ref()?;
        let started = pane.started;
        let age = if started.generation == state.generation {
            now.saturating_sub(started.at_ms)
        } else {
            let anchor = state
                .clock_anchor
                .filter(|a| a.generation == state.generation)?;
            pane.started_wall_ms.map_or_else(
                || now.saturating_sub(anchor.clock_ms),
                |start| anchor.wall(now).saturating_sub(start),
            )
        };
        (age > JOIN_WAIT_MS).then_some(SwarmWait {
            kind: WaitKind::NotJoined,
            wait_source: WaitSource::Unknown,
            since: started,
        })
    }
}

pub(crate) fn views(state: &State, now: u64) -> (Vec<SwarmView>, u32) {
    let mut live: Vec<_> = state
        .swarms
        .values()
        .filter(|s| {
            !s.stopped
                && s.ended
                    .as_ref()
                    .is_none_or(|e| e.reason != SwarmExitReason::ServerGone)
        })
        .collect();
    live.sort_by_key(|s| {
        let at = s.ended.as_ref().map_or(s.started, |e| e.at);
        (
            s.ended.is_some(),
            u64::MAX - at.generation,
            u64::MAX - at.at_ms,
        )
    });
    let (kept, omitted) = crate::dashboard::section(live, |s| {
        390 + s
            .ended
            .as_ref()
            .map_or(0, |e| 100 + e.summary.as_ref().map_or(0, |s| 6 * s.len()))
            + s.terminal
                .as_ref()
                .map_or(0, |t| 360 + 2 * t.socket_path.len() + s.swarm_id.len())
            + s.swarm_id.len()
            + s.workspace_id.len()
            + (s.members.iter())
                .map(|m| match s.lists(m) {
                    true => {
                        m.dashboard_bytes(m.wait(state, now, s)) + m.reservation.name.len() + 48
                    }
                    false => m.reservation.name.len() + 3,
                })
                .sum::<usize>()
    });
    let views = kept
        .into_iter()
        .map(|swarm| {
            let waiting = swarm
                .members
                .iter()
                .filter_map(|m| {
                    let w = m.wait(state, now, swarm)?;
                    let priority = match w.kind {
                        WaitKind::Permission => 0,
                        WaitKind::Question => 1,
                        WaitKind::NotJoined => 2,
                        WaitKind::Idle if m.reservation.lead => 3,
                        WaitKind::Idle => 4,
                    };
                    Some(((priority, w.since.generation, w.since.at_ms), m, w.kind))
                })
                .min_by_key(|(rank, _, _)| *rank)
                .map(|(_, m, kind)| SwarmWaitingMember {
                    session_id: m.reservation.session_id.clone(),
                    kind,
                });
            let mut roster = swarm.roster();
            let (listed, left) = (roster.members.into_iter()).partition(|m| swarm.lists(m));
            roster.members = listed;
            let left: Vec<SwarmMember> = left;
            for member in &mut roster.members {
                member.waiting = member.wait(state, now, swarm);
            }
            let failed = |m: &SwarmMember| {
                let failure = state
                    .activity
                    .get(&m.reservation.session_id)?
                    .failed
                    .clone()?;
                let idle = m.waiting.is_some_and(|w| w.kind == WaitKind::Idle);
                idle.then(|| (m.reservation.name.clone(), failure))
            };
            SwarmView {
                failures: roster.members.iter().filter_map(failed).collect(),
                notice_count: if swarm.running() {
                    swarm.pending_notices.len() as u32
                } else {
                    0
                },
                swarm: roster,
                left: left.into_iter().map(|m| m.reservation.name).collect(),
                waiting,
            }
        })
        .collect();
    (views, omitted)
}
