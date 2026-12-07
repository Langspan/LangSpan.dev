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
        // Not StopFailure: a failed reply is not the session waiting.
        ("Stop", _) => Some(WaitKind::Idle),
        ("UserPromptSubmit" | "PostToolBatch", _) => None,
        _ => return None,
    })
}

/// Report what `event` says of the session's waiting, for a swarm member
/// of a host swarms are offered for. A subagent's events are its parent's
/// session, which does not wait on them. Every outcome is ignored.
pub(crate) fn observe(
    state_dir: &Path,
    source: &str,
    host_session: &str,
    subagent: bool,
    (event, detail): (&str, Option<&str>),
    deadline: Instant,
    after_output: Option<&mut Vec<OutputConfirmation>>,
) {
    if swarm_id().is_none()
        || subagent
        || !Vendor::from_name(source).is_some_and(Vendor::supports_swarm)
        || !valid_host_id(host_session)
        || Instant::now() >= deadline
    {
        return;
    }
    let Some(waiting) = change(event, detail) else {
        return;
    };
    let session_id = format!("{source}.{host_session}");
    let command = Command::ObserveSessionWaiting {
        session_id: session_id.clone(),
        waiting,
        wait_source: None,
    };
    // A slow report can consume the entire deadline. If the reply carries
    // a message, let the host write and acknowledge it first.
    if let Some(output) = after_output
        && let Some((_, lock)) = output.last()
    {
        output.push((command, lock.clone()));
        return;
    }
    // Each report is its own request: the core records only a change.
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let request = Request::new(wire_id("waiting", &[&session_id, event, &nonce]), command);
    let _stale_flag_at_worst = client::call_until(state_dir, &request, deadline);
}

pub(super) fn join_event<'a>(
    kind: &LifecycleKind,
    source: &str,
    event_name: &'a str,
) -> Option<&'a str> {
    match kind {
        LifecycleKind::Start => Some("SessionStart"),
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
                            eprintln!(
                                "{}",
                                serde_json::json!({"event":"swarm_attach_refused","detail":reason})
                            );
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
            ("StopFailure", None, None),
            ("UserPromptSubmit", None, Some(None)),
            ("PostToolBatch", None, Some(None)),
            ("SessionEnd", None, None),
        ];
        for (event, detail, expected) in cases {
            assert_eq!(change(event, detail), expected, "{event} {detail:?}");
        }
    }
}
