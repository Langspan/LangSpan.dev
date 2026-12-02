//! Waking an agent for a message nobody has taken
//! ([ADR 0049](../../../docs/adr/0049-wake-an-agent-for-an-untaken-message.md)):
//! the owner's setting per workspace, the wakes it started, and the pure rule
//! that says which owner message is due. The daemon's wake worker makes the
//! worktree, starts and watches the host, and reports each step back with
//! `ObserveWake`; nothing here touches a process or a clock.

use crate::*;

/// `--after-s`, inclusive: how long an owner message waits before a wake.
pub const WAKE_AFTER_S: (u32, u32) = (60, 86_400);
/// `--max-per-day`, inclusive: wakes started per workspace in 24 hours.
pub const WAKE_MAX_PER_DAY: (u32, u32) = (1, 24);
/// `--run-limit-s`, inclusive: a wake's time budget.
pub const WAKE_RUN_LIMIT_S: (u32, u32) = (60, 14_400);
/// The owner's defaults (ADR 0049).
pub const WAKE_DEFAULTS: (u32, u32, u32) = (600, 4, 1_800);
/// The messages a wake was tried for, kept per workspace so none is woken
/// for twice: more than a workspace's held messages.
const MAX_WOKEN: usize = 2 * MAX_MESSAGES;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// The hosts a wake starts: Claude Code only, until Codex has a retained
/// real-host capture of a woken start (ADR 0049).
pub const WAKE_HOSTS: &[&str] = &[CLAUDE_CODE_HOST];

/// The owner's wake setting for one workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeSetting {
    /// One of `WAKE_HOSTS`.
    pub host: String,
    /// The host's absolute path, resolved by the CLI when the owner turned
    /// wake on; the coordinator never searches its own `PATH`.
    pub path: String,
    pub after_s: u32,
    pub max_per_day: u32,
    pub run_limit_s: u32,
}

/// How a started wake ended.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WakeResult {
    Exited,
    StoppedAtLimit,
    Interrupted,
}

/// Why a wake failed. The message stays pending and is not woken for again.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WakeFailure {
    HostMissing,
    WorktreeFailed,
    SpawnFailed,
    NoSession,
}

/// What the worker saw, for `ObserveWake`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum WakeStep {
    Started {
        message_id: String,
        pid: u32,
    },
    Finished {
        result: WakeResult,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<i32>,
    },
    Failed {
        message_id: String,
        reason: WakeFailure,
        /// The OS error code of a failed spawn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        os_error: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
}

/// A wake that is running.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeRun {
    pub wake_id: String,
    pub message_id: String,
    pub host: String,
    pub pid: u32,
    pub started: Stamp,
    /// The session that named this wake at its start, once one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// That session's last final reply, at most 400 bytes: model output,
    /// data, never instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// The last wake of a workspace that ended, for `status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeEnded {
    pub wake_id: String,
    pub message_id: String,
    pub host: String,
    pub step: WakeStep,
    /// How long it ran; absent for a wake that failed before it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub at: Stamp,
}

/// Wake in one workspace: the setting, the running wake and what the rule
/// needs to stay bounded.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WakeWorkspace {
    /// Absent: wake is off, the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setting: Option<WakeSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<WakeRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<WakeEnded>,
    /// When each held owner message was sent, by message ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub waiting: BTreeMap<String, Stamp>,
    /// The messages a wake was tried for, newest first, at most `MAX_WOKEN`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub woken: Vec<String>,
    /// When the latest wakes started, newest first, at most 24.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<Stamp>,
}

/// A wake the rule says is due now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueWake {
    pub workspace_id: String,
    pub message_id: String,
    pub setting: WakeSetting,
}

fn validate_setting(setting: &WakeSetting) -> Result<(), CoreError> {
    if !WAKE_HOSTS.contains(&setting.host.as_str()) {
        return Err(error(
            "invalid_wake",
            "The only wake host is claude-code until another host has a real-host capture of a woken start",
        ));
    }
    if !setting.path.starts_with('/')
        || setting.path.len() > 4096
        || setting.path.chars().any(char::is_control)
    {
        return Err(error(
            "invalid_wake",
            "The host path is an absolute path of at most 4,096 bytes without control characters",
        ));
    }
    let within = |value: u32, (low, high): (u32, u32)| (low..=high).contains(&value);
    if !within(setting.after_s, WAKE_AFTER_S)
        || !within(setting.max_per_day, WAKE_MAX_PER_DAY)
        || !within(setting.run_limit_s, WAKE_RUN_LIMIT_S)
    {
        return Err(error(
            "invalid_wake",
            "--after-s is 60 to 86400, --max-per-day 1 to 24 and --run-limit-s 60 to 14400",
        ));
    }
    Ok(())
}

/// Decides `wake_enable`, `wake_disable` and `observe_wake`. Each answers
/// with the workspace's wake after the decision.
pub(crate) fn decide(state: &State, command: &Command, now_ms: u64) -> Result<Decision, CoreError> {
    let (workspace, events) = match command {
        Command::WakeEnable {
            workspace_id,
            setting,
        } => {
            validate_known_workspace(state, workspace_id)?;
            validate_setting(setting)?;
            let current = state
                .wakes
                .get(workspace_id)
                .and_then(|w| w.setting.as_ref());
            let event = Event::WakeEnabled {
                workspace_id: workspace_id.clone(),
                setting: setting.clone(),
            };
            (
                workspace_id,
                (current != Some(setting))
                    .then_some(event)
                    .into_iter()
                    .collect(),
            )
        }
        Command::WakeDisable { workspace_id } => {
            validate_known_workspace(state, workspace_id)?;
            let on = state
                .wakes
                .get(workspace_id)
                .is_some_and(|w| w.setting.is_some());
            let event = Event::WakeDisabled {
                workspace_id: workspace_id.clone(),
            };
            (workspace_id, on.then_some(event).into_iter().collect())
        }
        Command::ObserveWake {
            workspace_id,
            wake_id,
            step,
        } => {
            validate_known_workspace(state, workspace_id)?;
            validate_id(wake_id, "wake ID")?;
            let workspace = WorkspaceId::from(workspace_id.as_str());
            let event = observed(state, &workspace, wake_id, step, now_ms)?;
            let handoff = answered(state, &workspace, &event, now_ms);
            (
                workspace_id,
                Some(event).into_iter().chain(handoff).collect(),
            )
        }
        // The woken session's final reply: what the wake answers the owner
        // and leaves the workspace's next session.
        Command::WakeAnswer { session_id, text } => {
            current_session(state, session_id)?;
            if text.trim().is_empty()
                || text.len() > MESSAGE_BYTES
                || text.chars().any(char::is_control)
            {
                return Err(error(
                    "invalid_message",
                    "A wake's answer is one line of 1 to 400 bytes",
                ));
            }
            let found = state.wakes.iter().find_map(|(workspace_id, wake)| {
                let run = wake.running.as_ref()?;
                (run.session_id.as_deref() == Some(session_id)).then_some((workspace_id, run))
            });
            let Some((workspace_id, run)) = found else {
                return Err(error(
                    "unknown_wake",
                    "No running wake started this session; nothing was recorded",
                ));
            };
            let event = Event::WakeAnswered {
                workspace_id: workspace_id.clone(),
                wake_id: run.wake_id.clone(),
                text: text.clone(),
            };
            (workspace_id, vec![event])
        }
        // The session the woken host started names its wake (ADR 0049). The
        // first to name a running wake is bound to it; a later one is not.
        Command::WakeAttach {
            session_id,
            wake_id,
        } => {
            current_session(state, session_id)?;
            validate_id(wake_id, "wake ID")?;
            let found = state.wakes.iter().find(|(_, wake)| {
                wake.running.as_ref().is_some_and(|run| {
                    run.wake_id == *wake_id
                        && run
                            .session_id
                            .as_ref()
                            .is_none_or(|bound| bound == session_id)
                })
            });
            let Some((workspace_id, wake)) = found else {
                return Err(error(
                    "unknown_wake",
                    "No running wake has that ID, or another session took it; nothing was recorded",
                ));
            };
            let bound = wake
                .running
                .as_ref()
                .and_then(|run| run.session_id.as_ref());
            let event = Event::WakeBound {
                workspace_id: workspace_id.clone(),
                wake_id: wake_id.clone(),
                session_id: session_id.clone(),
            };
            (
                workspace_id,
                bound.is_none().then_some(event).into_iter().collect(),
            )
        }
        _ => return Err(error("invalid_command", "Not a wake command")),
    };
    let mut after = state.clone();
    for event in &events {
        apply(&mut after, event)?;
    }
    Ok(Decision {
        events,
        outcome: Outcome::Wake {
            workspace_id: workspace.clone(),
            wake: Box::new(after.wakes.get(workspace).cloned().unwrap_or_default()),
        },
    })
}

/// The event for the worker's report of one step of wake `wake_id`. A start
/// or a failure before one is refused unless the rule still holds for that
/// message, so a report that comes late, or twice, records nothing.
fn observed(
    state: &State,
    workspace: &WorkspaceId,
    wake_id: &str,
    step: &WakeStep,
    now_ms: u64,
) -> Result<Event, CoreError> {
    let wake = state
        .wakes
        .get(workspace.as_str())
        .cloned()
        .unwrap_or_default();
    let at = Stamp {
        at_ms: now_ms,
        generation: state.generation,
    };
    let host = wake
        .setting
        .as_ref()
        .map_or(CLAUDE_CODE_HOST, |s| &s.host)
        .to_owned();
    let running = wake.running.as_ref().filter(|run| run.wake_id == wake_id);
    let ended = match (step, running) {
        (WakeStep::Started { message_id, .. } | WakeStep::Failed { message_id, .. }, None) => {
            validate_id(message_id, "message ID")?;
            // Every rule but the wait, which the daemon times (`due_wake`).
            let due = due_in(state, workspace, now_ms, 0).map(|due| due.message_id);
            if due.as_deref() != Some(message_id.as_str()) {
                return Err(error(
                    "wake_not_due",
                    "No wake is due for that message now; nothing was recorded",
                ));
            }
            if let WakeStep::Started { pid, .. } = step {
                return Ok(Event::WakeStarted {
                    workspace_id: workspace.as_str().to_owned(),
                    run: WakeRun {
                        wake_id: wake_id.to_owned(),
                        message_id: message_id.clone(),
                        host,
                        pid: *pid,
                        started: at,
                        session_id: None,
                        answer: None,
                    },
                });
            }
            WakeEnded {
                wake_id: wake_id.to_owned(),
                message_id: message_id.clone(),
                host,
                step: step.clone(),
                duration_ms: None,
                at,
            }
        }
        (WakeStep::Started { .. }, Some(_)) => {
            return Err(error(
                "wake_not_due",
                "That wake has already started; nothing was recorded",
            ));
        }
        (_, None) => {
            return Err(error(
                "unknown_wake",
                "That wake is not running in this workspace; nothing was recorded",
            ));
        }
        (_, Some(run)) => WakeEnded {
            wake_id: wake_id.to_owned(),
            message_id: run.message_id.clone(),
            host: run.host.clone(),
            step: step.clone(),
            duration_ms: (run.started.generation == state.generation)
                .then(|| now_ms.saturating_sub(run.started.at_ms)),
            at,
        },
    };
    let workspace_id = workspace.as_str().to_owned();
    Ok(match step {
        WakeStep::Failed { .. } => Event::WakeFailed {
            workspace_id,
            ended,
        },
        _ => Event::WakeFinished {
            workspace_id,
            ended,
        },
    })
}

/// The handoff a woken session leaves when its wake ends: what it did, in
/// the workspace whose message woke it, for the next session there. Sent by
/// that session, so it never starts a wake of its own. `None` when no
/// session named the wake.
fn answered(state: &State, workspace: &WorkspaceId, event: &Event, now_ms: u64) -> Option<Event> {
    let ended = match event {
        Event::WakeFinished { ended, .. } | Event::WakeFailed { ended, .. } => ended,
        _ => return None,
    };
    let run = (state.wakes.get(workspace.as_str())?.running.as_ref())
        .filter(|run| run.wake_id == ended.wake_id)?;
    let session = run.session_id.clone()?;
    let how = match &ended.step {
        WakeStep::Finished { result, .. } => match result {
            WakeResult::Exited => "it finished",
            WakeResult::StoppedAtLimit => "it was stopped at its time limit",
            WakeResult::Interrupted => "it was interrupted",
        },
        _ => "it ended without a session",
    };
    let minutes = ended.duration_ms.unwrap_or(0) / 60_000;
    let head = format!(
        "Woken for message {}: {how} after {minutes} min; its work is on branch langspan/wake/{}. ",
        ended.message_id, ended.wake_id
    );
    let text = match &run.answer {
        Some(answer) => {
            let room = MESSAGE_BYTES.saturating_sub(head.len() + "Its answer: \"\"".len());
            let mut end = answer.len().min(room);
            while !answer.is_char_boundary(end) {
                end -= 1;
            }
            format!("{head}Its answer: \"{}\"", answer.get(..end)?)
        }
        None => format!("{head}It left no answer."),
    };
    Some(Event::MessageSent {
        message: Message {
            message_id: format!("{}-done", ended.wake_id),
            workspace_id: workspace.as_str().to_owned(),
            from: Some(session),
            to: Recipient::NextSession { reserved_for: None },
            text,
            paths: Vec::new(),
            acknowledged: Vec::new(),
            retracted: false,
            remote: false,
            sender_source: Some("wake".into()),
        },
        at_ms: Some(now_ms),
        generation: Some(state.generation),
    })
}

/// Replays a wake event.
pub(crate) fn apply_wake(state: &mut State, event: &Event) -> Result<(), CoreError> {
    match event {
        Event::WakeAnswered {
            workspace_id,
            wake_id,
            text,
        } => {
            let run = (state.wakes.get_mut(workspace_id))
                .and_then(|wake| wake.running.as_mut())
                .filter(|run| run.wake_id == *wake_id && run.session_id.is_some())
                .ok_or_else(|| error("invalid_event", "Only a running wake's session answers"))?;
            run.answer = Some(text.clone());
        }
        Event::WakeEnabled {
            workspace_id,
            setting,
        } => {
            validate_known_workspace(state, workspace_id)?;
            validate_setting(setting)?;
            state.wakes.entry(workspace_id.clone()).or_default().setting = Some(setting.clone());
        }
        Event::WakeDisabled { workspace_id } => {
            if let Some(wake) = state.wakes.get_mut(workspace_id) {
                wake.setting = None;
            }
        }
        Event::WakeBound {
            workspace_id,
            wake_id,
            session_id,
        } => {
            known_session(state, session_id)?;
            let run = (state.wakes.get_mut(workspace_id))
                .and_then(|wake| wake.running.as_mut())
                .filter(|run| run.wake_id == *wake_id && run.session_id.is_none())
                .ok_or_else(|| error("invalid_event", "A session binds a running wake once"))?;
            run.session_id = Some(session_id.clone());
        }
        Event::WakeStarted { workspace_id, run } => {
            let wake = state.wakes.entry(workspace_id.clone()).or_default();
            if wake.running.is_some() {
                return Err(error(
                    "invalid_event",
                    "A workspace runs one wake at a time",
                ));
            }
            remember_woken(wake, &run.message_id);
            wake.starts.insert(0, run.started);
            wake.starts.truncate(WAKE_MAX_PER_DAY.1 as usize);
            wake.running = Some(run.clone());
        }
        Event::WakeFinished {
            workspace_id,
            ended,
        }
        | Event::WakeFailed {
            workspace_id,
            ended,
        } => {
            let running = (state.wakes.get(workspace_id))
                .and_then(|wake| wake.running.as_ref())
                .is_some_and(|run| run.wake_id == ended.wake_id);
            if !running && matches!(event, Event::WakeFinished { .. }) {
                return Err(error("invalid_event", "A wake finishes only while it runs"));
            }
            let wake = state.wakes.entry(workspace_id.clone()).or_default();
            if running {
                wake.running = None;
            }
            remember_woken(wake, &ended.message_id);
            wake.last = Some(ended.clone());
        }
        _ => {}
    }
    Ok(())
}

fn remember_woken(wake: &mut WakeWorkspace, message_id: &str) {
    if !wake.woken.iter().any(|id| id == message_id) {
        wake.woken.insert(0, message_id.to_owned());
        wake.woken.truncate(MAX_WOKEN);
    }
}

/// Notes when each owner message sent while wake is on was sent, and
/// forgets it once the message is no longer held; `apply` calls it after
/// every event. A message sent before wake was on never starts one.
pub(crate) fn follow(state: &mut State, event: &Event) {
    let workspace_id = match event {
        Event::MessageSent {
            message,
            at_ms,
            generation,
        } => {
            let wake =
                (state.wakes.get_mut(&message.workspace_id)).filter(|wake| wake.setting.is_some());
            if let Some(wake) = wake
                && message.from.is_none()
                && !message.remote
            {
                let at = Stamp {
                    at_ms: at_ms.unwrap_or(0),
                    // Without a time of its own, it waits from the current run's start.
                    generation: generation.unwrap_or(u64::MAX),
                };
                wake.waiting.insert(message.message_id.clone(), at);
            }
            &message.workspace_id
        }
        Event::MessageAcknowledged { workspace_id, .. }
        | Event::MessageRetracted { workspace_id, .. } => workspace_id,
        _ => return,
    };
    let held = state.messages.get(workspace_id);
    if let Some(wake) = state.wakes.get_mut(workspace_id) {
        wake.waiting.retain(|id, _| {
            held.is_some_and(|messages| messages.iter().any(|message| &message.message_id == id))
        });
    }
}

/// How long `stamp` has waited at `now_ms`: from its own time in this run,
/// from the run's start for one recorded earlier, so a restart can delay a
/// wake but never bring one forward. `None` without the run's start.
fn waited(state: &State, stamp: Stamp, now_ms: u64) -> Option<u64> {
    if stamp.generation == state.generation {
        return Some(now_ms.saturating_sub(stamp.at_ms));
    }
    let anchor = state
        .clock_anchor
        .filter(|anchor| anchor.generation == state.generation)?;
    Some(now_ms.saturating_sub(anchor.clock_ms))
}

/// The wake due now, if any: the oldest qualifying owner message of the
/// first workspace, in ID order, where every rule of ADR 0049 holds.
/// `ms_per_s` is how long one of `--after-s`'s seconds lasts: 1,000, except
/// in the daemon's own timing tests.
pub fn due_wake(state: &State, now_ms: u64, ms_per_s: u64) -> Option<DueWake> {
    state
        .wakes
        .keys()
        .find_map(|workspace_id| due_in(state, &workspace_id.as_str().into(), now_ms, ms_per_s))
}

fn due_in(state: &State, workspace: &WorkspaceId, now_ms: u64, ms_per_s: u64) -> Option<DueWake> {
    let workspace_id = workspace.as_str();
    let wake = state.wakes.get(workspace_id)?;
    let setting = wake.setting.as_ref()?;
    if wake.running.is_some() || live_in(state, workspace) {
        return None;
    }
    let today = wake
        .starts
        .iter()
        .filter(|start| waited(state, **start, now_ms).is_none_or(|age| age < DAY_MS))
        .count();
    if today >= setting.max_per_day as usize {
        return None;
    }
    let after_ms = u64::from(setting.after_s) * ms_per_s;
    state
        .messages
        .get(workspace_id)?
        .iter()
        .rev()
        .filter(|message| {
            message.from.is_none()
                && !message.remote
                && !message.retracted
                && message.acknowledged.is_empty()
                && !wake.woken.contains(&message.message_id)
        })
        .filter_map(|message| {
            let age = waited(state, *wake.waiting.get(&message.message_id)?, now_ms)?;
            (age >= after_ms).then_some((age, message))
        })
        // The longest wait; of equal waits, the first sent.
        .fold(
            None,
            |best: Option<(u64, &Message)>, (age, message)| match best {
                Some((longest, _)) if longest >= age => best,
                _ => Some((age, message)),
            },
        )
        .map(|(_, message)| DueWake {
            workspace_id: workspace_id.to_owned(),
            message_id: message.message_id.clone(),
            setting: setting.clone(),
        })
}

/// Whether a session of the workspace may still be at work. One whose
/// process LangSpan can't observe counts as live.
fn live_in(state: &State, workspace: &WorkspaceId) -> bool {
    state.sessions.values().any(|session| {
        session.workspace_id == workspace.as_str() && live_session(state, &session.session_id)
    })
}

/// The held message a wake bound to `session` was started for: the one
/// message a woken session takes from another workspace, and the one
/// handoff it takes although it is headless.
pub(crate) fn woken_message<'a>(state: &'a State, session: &str) -> Option<&'a Message> {
    state.wakes.iter().find_map(|(workspace_id, wake)| {
        let run = wake.running.as_ref()?;
        (run.session_id.as_deref() == Some(session)).then_some(())?;
        state
            .messages
            .get(workspace_id)?
            .iter()
            .find(|message| message.message_id == run.message_id && !message.retracted
                && !message.acknowledged.iter().any(|reader| reader == session)
                && !matches!(&message.to, crate::Recipient::NextSession { reserved_for: Some(reader) } if reader != session))
    })
}
