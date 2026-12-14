//! The task ledger of a running swarm (ADR 0063). Decisions and event replay
//! both check membership and compute the next task before changing the ledger.
use crate::*;

const MAX_TASKS: usize = 64;
// Sixteen tasks fit a 64 KiB frame even if JSON escapes every text byte.
const PAGE_SIZE: usize = 16;
/// Maximum ledger tasks carried in one briefing; the rest are counted.
pub(crate) const BRIEF_TASKS: usize = 8;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskAction {
    Claim,
    Block,
    Verify,
    Done,
    Release,
    Reopen,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Open,
    Claimed,
    Blocked,
    Verified,
    Done,
}

impl TaskState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Claimed => "claimed",
            Self::Blocked => "blocked",
            Self::Verified => "verified",
            Self::Done => "done",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LedgerTask {
    pub task_id: String,
    pub title: String,
    pub state: TaskState,
    pub owner: Option<String>,
    pub evidence: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ClaimHistory {
    epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_claimer: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    taken_back_at_epoch: BTreeMap<String, u64>,
}

impl ClaimHistory {
    fn may_verify_late(&self, by: &str) -> bool {
        self.taken_back_at_epoch.get(by) == Some(&self.epoch)
    }

    fn later_claimer_than(&self, by: &str) -> Option<&str> {
        self.taken_back_at_epoch
            .get(by)
            .filter(|e| **e < self.epoch)
            .and(self.last_claimer.as_deref())
    }

    pub(crate) fn rebind(&mut self, from: &str, to: &str) {
        if self.last_claimer.as_deref() == Some(from) {
            self.last_claimer = Some(to.into());
        }
        if let Some(epoch) = self.taken_back_at_epoch.remove(from) {
            self.taken_back_at_epoch.insert(to.into(), epoch);
        }
    }

    fn record(&mut self, old: &LedgerTask, new: &LedgerTask, by: &str) {
        if new.state == TaskState::Claimed && old.state != TaskState::Claimed {
            self.epoch += 1;
            self.last_claimer.clone_from(&new.owner);
        }
        if new.state == TaskState::Open
            && old.state != TaskState::Open
            && let Some(owner) = &old.owner
        {
            let claim_taken_back =
                owner != by && matches!(old.state, TaskState::Claimed | TaskState::Blocked);
            if claim_taken_back {
                self.taken_back_at_epoch.insert(owner.clone(), self.epoch);
            } else {
                self.taken_back_at_epoch.remove(owner);
            }
        }
    }
}

fn invalid(message: &str) -> CoreError {
    error("invalid_task", message)
}

fn membership<'a>(state: &'a State, by: &str) -> Result<(&'a Swarm, bool), CoreError> {
    let outside = || {
        error(
            "not_swarm_member",
            "Join a running swarm before using its task ledger.",
        )
    };
    let session = current_session(state, by).map_err(|_| outside())?;
    if session.headless || state.activity.get(by).is_some_and(|a| a.ended) {
        return Err(outside());
    }
    let swarm = swarm::live_in(state, &session.workspace_id).ok_or_else(outside)?;
    let member = swarm
        .members
        .iter()
        .find(|m| m.state == SwarmMemberState::Joined && m.reservation.session_id == by)
        .ok_or_else(outside)?;
    Ok((swarm, member.reservation.lead))
}

fn missing_task() -> CoreError {
    invalid("No task in this swarm has that ID. List the tasks to find its ID.")
}

fn position(swarm: &Swarm, task_id: &str) -> Result<usize, CoreError> {
    swarm
        .ledger
        .iter()
        .position(|t| t.task_id == task_id)
        .ok_or_else(missing_task)
}

fn text_ok(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max
}

impl LedgerTask {
    pub(crate) fn release(&mut self, reason: &str) -> bool {
        if matches!(self.state, TaskState::Claimed | TaskState::Blocked) {
            self.state = TaskState::Open;
            self.owner = None;
            self.reason = Some(reason.into());
            return true;
        }
        false
    }

    fn add(swarm: &Swarm, title: &str) -> Result<Self, CoreError> {
        if !text_ok(title, 200) {
            return Err(invalid(
                "Give the task a nonempty title of at most 200 bytes.",
            ));
        }
        if swarm.ledger.len() >= MAX_TASKS {
            return Err(invalid("This swarm already has 64 tasks."));
        }
        Ok(Self {
            task_id: format!("t{}", swarm.ledger.len() + 1),
            title: title.into(),
            state: TaskState::Open,
            owner: None,
            evidence: None,
            reason: None,
        })
    }

    fn change(
        &self,
        by: &str,
        lead: bool,
        action: TaskAction,
        evidence: Option<&str>,
        reason: Option<&str>,
        claims: Option<&ClaimHistory>,
    ) -> Result<Self, CoreError> {
        let controls = lead || self.owner.as_deref() == Some(by);
        let lapsed = claims.is_some_and(|c| c.may_verify_late(by));
        let state = match (self.state, action) {
            (TaskState::Open, TaskAction::Claim) => TaskState::Claimed,
            (TaskState::Blocked, TaskAction::Claim) if controls => TaskState::Claimed,
            (TaskState::Claimed, TaskAction::Block) if controls => TaskState::Blocked,
            (TaskState::Claimed, TaskAction::Verify) if controls => TaskState::Verified,
            (TaskState::Open, TaskAction::Verify) if lapsed => TaskState::Verified,
            (TaskState::Blocked | TaskState::Claimed, TaskAction::Release) if controls => {
                TaskState::Open
            }
            (TaskState::Verified, TaskAction::Done) if lead => TaskState::Done,
            (_, TaskAction::Reopen) if lead => TaskState::Open,
            _ => {
                let refused_for_another_claim = matches!(
                    (self.state, action),
                    (
                        TaskState::Claimed | TaskState::Blocked,
                        TaskAction::Claim
                            | TaskAction::Block
                            | TaskAction::Verify
                            | TaskAction::Release
                    ) | (TaskState::Verified | TaskState::Done, TaskAction::Verify)
                );
                let holder = self.owner.as_deref().filter(|o| !lead && *o != by);
                if let Some(holder) = holder.filter(|_| refused_for_another_claim) {
                    let task = &self.task_id;
                    return Err(invalid(&if self.state == TaskState::Done {
                        format!(
                            "This member cannot make that change: {holder} completed task {task}."
                        )
                    } else {
                        format!(
                            "This member cannot make that change: {holder} holds task {task}, which is {}.",
                            self.state.as_str()
                        )
                    }));
                }
                let later = claims.and_then(|c| c.later_claimer_than(by));
                if let (TaskState::Open, TaskAction::Verify, Some(later)) =
                    (self.state, action, later)
                {
                    return Err(invalid(&format!(
                        "refused: {} was claimed by {later} after your claim and released; claim it again to verify",
                        self.task_id
                    )));
                }
                return Err(invalid(
                    "This member cannot make that change from the current task state. List the tasks to check the owner and state.",
                ));
            }
        };
        if (action == TaskAction::Block) != reason.is_some()
            || reason.is_some_and(|r| !text_ok(r, 200))
        {
            return Err(invalid(
                "Only blocking a task takes a reason. Give a nonempty reason of at most 200 bytes.",
            ));
        }
        if (action == TaskAction::Verify) != evidence.is_some()
            || evidence.is_some_and(|e| !text_ok(e, 400))
        {
            return Err(invalid(
                "Only verifying a task takes evidence. Give nonempty evidence of at most 400 bytes.",
            ));
        }
        let owner = match (self.state, state) {
            (_, TaskState::Open) => None,
            (TaskState::Open, TaskState::Claimed | TaskState::Verified) => Some(by.to_owned()),
            _ => self.owner.clone(),
        };
        Ok(Self {
            task_id: self.task_id.clone(),
            title: self.title.clone(),
            state,
            owner,
            reason: reason.map(str::to_owned),
            evidence: if state == TaskState::Done {
                self.evidence.clone()
            } else {
                evidence.map(str::to_owned)
            },
        })
    }

    fn changed_event(&self, swarm_id: &str, by: &str, at_ms: u64) -> Event {
        Event::TaskChanged {
            swarm_id: swarm_id.into(),
            task_id: self.task_id.clone(),
            to: self.state,
            owner: self.owner.clone(),
            evidence: self.evidence.clone(),
            reason: self.reason.clone(),
            by: by.into(),
            at_ms,
        }
    }
}

pub(crate) fn decide_task(
    state: &State,
    command: &Command,
    at_ms: u64,
) -> Result<Decision, CoreError> {
    let (task, event) = match command {
        Command::TaskAdd { session_id, title } => {
            let (swarm, _) = membership(state, session_id)?;
            let task = LedgerTask::add(swarm, title)?;
            let event = Event::TaskAdded {
                swarm_id: swarm.swarm_id.clone(),
                task_id: task.task_id.clone(),
                title: title.clone(),
                by: session_id.clone(),
                at_ms,
            };
            (task, Some(event))
        }
        Command::TaskUpdate {
            session_id,
            task_id,
            action,
            evidence,
            reason,
        } => {
            let (swarm, lead) = membership(state, session_id)?;
            let old = swarm
                .ledger
                .iter()
                .find(|t| t.task_id == *task_id)
                .ok_or_else(missing_task)?;
            let task = old.change(
                session_id,
                lead,
                *action,
                evidence.as_deref(),
                reason.as_deref(),
                swarm.claim_history(task_id),
            )?;
            let event =
                (&task != old).then(|| task.changed_event(&swarm.swarm_id, session_id, at_ms));
            (task, event)
        }
        Command::TaskList { session_id, after } => {
            let (swarm, _) = membership(state, session_id)?;
            let start = match after {
                Some(id) => position(swarm, id)? + 1,
                None => 0,
            };
            let tasks: Vec<_> = swarm
                .ledger
                .iter()
                .skip(start)
                .take(PAGE_SIZE)
                .cloned()
                .collect();
            let next = tasks
                .last()
                .filter(|_| start + tasks.len() < swarm.ledger.len())
                .map(|t| t.task_id.clone());
            return Ok(Decision {
                events: Vec::new(),
                outcome: Outcome::TaskLedger { tasks, next },
            });
        }
        _ => return Err(error("invalid_command", "Expected a task ledger command.")),
    };
    Ok(Decision {
        events: event.into_iter().collect(),
        outcome: Outcome::TaskLedger {
            tasks: vec![task],
            next: None,
        },
    })
}

pub(crate) fn apply_task(state: &mut State, event: &Event) -> Result<(), CoreError> {
    let (swarm_id, by) = match event {
        Event::TaskAdded { swarm_id, by, .. } | Event::TaskChanged { swarm_id, by, .. } => {
            (swarm_id, by)
        }
        _ => return Err(error("invalid_event", "Expected a task ledger event.")),
    };
    let (swarm, lead) = membership(state, by)?;
    if swarm.swarm_id != *swarm_id {
        return Err(error(
            "not_swarm_member",
            "The session belongs to another swarm.",
        ));
    }
    let swarm = state
        .swarms
        .get_mut(swarm_id)
        .ok_or_else(|| invalid("No swarm has that ID."))?;
    match event {
        Event::TaskAdded { task_id, title, .. } => {
            let task = LedgerTask::add(swarm, title)?;
            if task.task_id != *task_id {
                return Err(invalid("The added task needs the next task ID."));
            }
            swarm.ledger.push(task);
        }
        Event::TaskChanged {
            task_id,
            to,
            evidence,
            reason,
            at_ms,
            ..
        } => {
            let mut claims = swarm.claim_history(task_id).cloned().unwrap_or_default();
            let old = swarm
                .ledger
                .iter_mut()
                .find(|t| t.task_id == *task_id)
                .ok_or_else(missing_task)?;
            let action = match to {
                TaskState::Open if lead => TaskAction::Reopen,
                TaskState::Open => TaskAction::Release,
                TaskState::Claimed => TaskAction::Claim,
                TaskState::Blocked => TaskAction::Block,
                TaskState::Verified => TaskAction::Verify,
                TaskState::Done => TaskAction::Done,
            };
            let supplied = evidence.as_deref().filter(|_| *to != TaskState::Done);
            let task = old.change(by, lead, action, supplied, reason.as_deref(), Some(&claims))?;
            if task == *old || task.changed_event(swarm_id, by, *at_ms) != *event {
                return Err(invalid(
                    "The recorded task change does not match the transition.",
                ));
            }
            claims.record(old, &task, by);
            *old = task;
            if claims != ClaimHistory::default() {
                swarm.set_claim_history(task_id, claims);
            }
        }
        _ => return Err(error("invalid_event", "Expected a task ledger event.")),
    }
    Ok(())
}

/// Tasks for a joined swarm member's briefing: its own unfinished tasks first,
/// plus open tasks when starting or rejoining (`include_open`), capped at
/// `BRIEF_TASKS` with the rest counted. Non-members, ended sessions and stopped
/// swarms get none.
pub(crate) fn brief_tasks(
    state: &State,
    session: &Session,
    include_open: bool,
) -> (Vec<LedgerTask>, u32) {
    if session.headless
        || state
            .activity
            .get(&session.session_id)
            .is_some_and(|a| a.ended)
    {
        return (Vec::new(), 0);
    }
    let Some(swarm) = swarm::live_in(state, &session.workspace_id) else {
        return (Vec::new(), 0);
    };
    let joined = swarm.members.iter().any(|m| {
        m.state == SwarmMemberState::Joined && m.reservation.session_id == session.session_id
    });
    if !joined {
        return (Vec::new(), 0);
    }
    let mut selected: Vec<LedgerTask> = swarm
        .ledger
        .iter()
        .filter(|t| {
            t.state != TaskState::Done && t.owner.as_deref() == Some(session.session_id.as_str())
        })
        .cloned()
        .collect();
    if include_open {
        selected.extend(
            swarm
                .ledger
                .iter()
                .filter(|t| t.state == TaskState::Open)
                .cloned(),
        );
    }
    let omitted = selected.len().saturating_sub(BRIEF_TASKS);
    selected.truncate(BRIEF_TASKS);
    (selected, u32::try_from(omitted).unwrap_or(u32::MAX))
}

pub(crate) fn brief_tasks_signed(
    state: &State,
    session: &Session,
    signature: &mut String,
) -> (Vec<LedgerTask>, u32) {
    let (tasks, omitted) = brief_tasks(state, session, false);
    for task in &tasks {
        signature.push_str(&format!(
            "task|{}|{}|{}|{}|{}|{}\n",
            task.task_id,
            task.state.as_str(),
            task.owner.as_deref().unwrap_or(""),
            task.title,
            task.reason.as_deref().unwrap_or(""),
            task.evidence.as_deref().unwrap_or(""),
        ));
    }
    (tasks, omitted)
}

pub(crate) fn task_key(task: &LedgerTask) -> u64 {
    crate::briefing::item_key(&[
        "task",
        &task.task_id,
        task.state.as_str(),
        task.owner.as_deref().unwrap_or(""),
        &task.title,
        task.reason.as_deref().unwrap_or(""),
        task.evidence.as_deref().unwrap_or(""),
    ])
}

pub(crate) fn fill_rejoin_tasks(state: &State, session: &Session, briefing: &mut Briefing) {
    let (tasks, omitted) = brief_tasks(state, session, true);
    briefing.tasks = tasks;
    briefing.omitted_tasks = omitted;
}
