//! A swarm member's hooks ([ADR 0063](../../docs/adr/0063-start-a-crew-from-langspan.md)):
//! joining the swarm at its start, and telling the coordinator when the
//! session waits on the owner. The launcher sets `LANGSPAN_SWARM` in each
//! pane; a session started by hand has no such variable, and nothing here
//! makes a call for it.
//!
//! Waiting reports are bookkeeping for the run view. A report that fails
//! leaves the flag stale; it never changes the host's reply.
use super::*;
use langspan_core::WaitKind;
mod lead_write;
pub(super) use lead_write::{LeadWrite, deny_lead, git_ignored};

#[cfg(unix)]
pub(super) use crate::fs::swarm_call::Step;

#[cfg(unix)]
pub(super) fn record(state: &Path, swarm: &str, session: &str, event: Step, deadline: Instant) {
    let _ = crate::process::bounded::poll_until(deadline, Duration::from_millis(2), || {
        let result = crate::fs::swarm_call::record(state, swarm, session, event);
        let busy = result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<std::io::Error>())
            .is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock);
        Ok((!busy).then_some(()))
    });
}

/// The variable the launcher sets in each pane: the swarm's ID.
pub(crate) const SWARM_ENV: &str = "LANGSPAN_SWARM";

/// This process's swarm ID, when it is a well-formed one. Anything else is
/// ignored, as if the variable were unset.
pub(crate) fn swarm_id() -> Option<String> {
    std::env::var(SWARM_ENV).ok().filter(|id| {
        (1..=128).contains(&id.len())
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    })
}

/// The waiting state a host event sets, by event name and its detail
/// (`notification_type` for a Notification, `tool_name` for the tool
/// events). `Some(None)` clears it; `None` leaves it as it is.
///
/// Claude Code 2.1.336 (`fixtures/claude-code-2.1.336-swarm`) shows an
/// AskUserQuestion dialog with PreToolUse, then PermissionRequest naming
/// that tool, then about 6 s later a `permission_prompt` Notification.
pub(crate) fn change(event: &str, detail: Option<&str>) -> Option<Option<WaitKind>> {
    Some(match (event, detail) {
        ("Notification", Some("permission_prompt")) => Some(WaitKind::Permission),
        ("Notification", Some("elicitation_dialog")) => Some(WaitKind::Question),
        ("Notification", Some("idle_prompt")) => Some(WaitKind::Idle),
        ("PreToolUse" | "PermissionRequest", Some("AskUserQuestion")) => Some(WaitKind::Question),
        ("PermissionRequest", Some(_)) => Some(WaitKind::Permission),
        ("Stop" | "StopFailure" | "Interrupt", _) => Some(WaitKind::Idle),
        ("UserPromptSubmit" | "PostToolBatch", _) => None,
        _ => return None,
    })
}

pub(crate) enum WaitingAction {
    None,
    SendNow {
        session_id: String,
        command: Command,
    },
    Defer(OutputConfirmation),
}

pub(crate) fn plan_observation(
    source: &str,
    host_session: &str,
    subagent: bool,
    (event, detail): (&str, Option<&str>),
    pending_output: &[OutputConfirmation],
) -> WaitingAction {
    if subagent
        || !Vendor::from_name(source).is_some_and(Vendor::supports_swarm)
        || !valid_host_id(host_session)
    {
        return WaitingAction::None;
    }
    let Some(waiting) = change(event, detail) else {
        return WaitingAction::None;
    };
    let session_id = format!("{source}.{host_session}");
    let command = Command::ObserveSessionWaiting {
        session_id: session_id.clone(),
        waiting,
        wait_source: None,
    };
    if let Some((_, lock)) = pending_output.last() {
        return WaitingAction::Defer((command, lock.clone()));
    }
    WaitingAction::SendNow {
        session_id,
        command,
    }
}

/// Report what `event` says of the session's waiting, for a swarm member
/// of a host swarms are offered for. A subagent's events are its parent's
/// session, which does not wait on them. Every outcome is ignored.
pub(crate) fn observe_now(
    state_dir: &Path,
    source: &str,
    host_session: &str,
    subagent: bool,
    (event, detail): (&str, Option<&str>),
    deadline: Instant,
) {
    if swarm_id().is_none() || Instant::now() >= deadline {
        return;
    }
    if let WaitingAction::SendNow {
        session_id,
        command,
    } = plan_observation(source, host_session, subagent, (event, detail), &[])
    {
        send_waiting(state_dir, &session_id, event, command, deadline);
    }
}

pub(crate) fn observe_for_reply(
    state_dir: &Path,
    source: &str,
    host_session: &str,
    subagent: bool,
    (event, detail): (&str, Option<&str>),
    deadline: Instant,
    reply_output: &mut Vec<OutputConfirmation>,
) {
    if swarm_id().is_none() || Instant::now() >= deadline {
        return;
    }
    match plan_observation(
        source,
        host_session,
        subagent,
        (event, detail),
        reply_output,
    ) {
        WaitingAction::None => {}
        WaitingAction::Defer(confirmation) => reply_output.push(confirmation),
        WaitingAction::SendNow {
            session_id,
            command,
        } => send_waiting(state_dir, &session_id, event, command, deadline),
    }
}

fn send_waiting(
    state_dir: &Path,
    session_id: &str,
    event: &str,
    command: Command,
    deadline: Instant,
) {
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let request = Request::new(wire_id("waiting", &[session_id, event, &nonce]), command);
    let _stale_flag_at_worst = client::call_until(state_dir, &request, deadline);
}

pub(super) fn join_event<'a>(
    kind: &LifecycleKind,
    source: &str,
    event_name: &'a str,
) -> Option<&'a str> {
    match kind {
        LifecycleKind::Start => (event_name != "SubagentStart").then_some("SessionStart"),
        LifecycleKind::Prompt {
            prompt: Some(_prompt_text_comes_only_with_its_first_model_call),
        } if Vendor::from_name(source).is_some_and(Vendor::joins_swarm_at_first_prompt) => {
            Some(event_name)
        }
        _ => None,
    }
}

/// At a join hook in a swarm pane, join the swarm the launcher reserved this
/// session in. True when the coordinator accepted it, so the briefing makes
/// room for the brief, which comes first; the rest shares what is left. A
/// session the swarm did not reserve, or a swarm that stopped, is refused
/// and goes on as any other.
pub(super) fn attach<T>(
    step: &impl Fn(&str, Command) -> Result<T, Failure>,
    join_event: Option<&str>,
    source: &str,
    session_id: &str,
) -> (bool, usize) {
    let joined = join_event.is_some_and(|join_event| {
        swarm_id()
            .filter(|_| Vendor::from_name(source).is_some_and(Vendor::joins_swarm_on_start))
            .is_some_and(|swarm_id| {
                let member = std::env::var("LANGSPAN_SWARM_MEMBER").ok();
                let refusal_worth_reporting = member.is_some() && join_event == "SessionStart";
                let join = Command::SwarmAttach {
                    join_event: Some(join_event.into()),
                    swarm_id,
                    member,
                    pane_id: std::env::var("TMUX_PANE").ok(),
                    session_id: session_id.into(),
                };
                step("swarm-attach", join)
                    .inspect_err(|failure| {
                        if refusal_worth_reporting && let Failure::Rejected(reason) = failure {
                            crate::text::log_line::log_json(&serde_json::json!({"event":"swarm_attach_refused","detail":reason}));
                        }
                    })
                    .is_ok()
            })
    });
    (joined, if joined { context::SWARM_BRIEF_ROOM } else { 0 })
}

/// The start context: the session's own ID line, then a joined member's
/// brief, then `context`. Also whether `context` or the brief had anything
/// (the ID line alone is not a briefing) and whether the brief was placed.
/// The brief is fixed text around the roster's IDs: nothing a peer or the
/// repository wrote is in it (ADR 0063 item 6).
pub(crate) fn open(
    own_id: Option<String>,
    context: Option<String>,
    in_swarm: bool,
    roster: impl FnOnce() -> Option<langspan_core::SwarmBrief>,
    ids: &Identities,
    config: &Config,
) -> (Option<String>, bool, bool) {
    let brief = in_swarm
        .then(roster)
        .flatten()
        .map(|swarm| context::render_swarm_brief(&swarm, &ids.session_id, &config.workspace_id));
    let told = brief.is_some();
    let context = super::lifecycle::joined(brief, context);
    let briefed = context.is_some();
    (super::lifecycle::joined(own_id, context), briefed, told)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table of the plan for slice 2 (section 2.3), plus PermissionRequest.
    #[test]
    fn each_host_event_sets_the_waiting_state_the_table_gives() {
        use WaitKind::*;
        let cases: [(_, _, Option<Option<WaitKind>>); 14] = [
            (
                "Notification",
                Some("permission_prompt"),
                Some(Some(Permission)),
            ),
            (
                "Notification",
                Some("elicitation_dialog"),
                Some(Some(Question)),
            ),
            ("Notification", Some("idle_prompt"), Some(Some(Idle))),
            ("Notification", Some("auth_success"), None),
            ("Notification", None, None),
            ("PreToolUse", Some("AskUserQuestion"), Some(Some(Question))),
            ("PreToolUse", Some("Bash"), None),
            (
                "PermissionRequest",
                Some("AskUserQuestion"),
                Some(Some(Question)),
            ),
            ("PermissionRequest", Some("Bash"), Some(Some(Permission))),
            ("Stop", None, Some(Some(Idle))),
            ("StopFailure", None, Some(Some(Idle))),
            ("UserPromptSubmit", None, Some(None)),
            ("PostToolBatch", None, Some(None)),
            ("SessionEnd", None, None),
        ];
        for (event, detail, expected) in cases {
            assert_eq!(change(event, detail), expected, "{event} {detail:?}");
        }
    }

    #[test]
    fn plan_observation_defers_when_reply_carries_pending_output() {
        let send_now = plan_observation("claude-code", "s1", false, ("Stop", None), &[]);
        assert!(matches!(
            send_now,
            WaitingAction::SendNow { ref session_id, .. } if session_id == "claude-code.s1"
        ));
        let path = std::env::temp_dir().join(format!("ls-swarm-defer-{}", std::process::id()));
        let file = std::sync::Arc::new(
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&path)
                .unwrap(),
        );
        let dummy_confirm = (
            Command::ObserveSessionWaiting {
                session_id: "claude-code.s1".into(),
                waiting: None,
                wait_source: None,
            },
            std::sync::Arc::clone(&file),
        );
        let deferred =
            plan_observation("claude-code", "s1", false, ("Stop", None), &[dummy_confirm]);
        let _ = std::fs::remove_file(&path);
        assert!(matches!(
            deferred,
            WaitingAction::Defer((
                Command::ObserveSessionWaiting {
                    waiting: Some(WaitKind::Idle),
                    ..
                },
                ref lock
            )) if std::sync::Arc::ptr_eq(lock, &file)
        ));
    }
}
