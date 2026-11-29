//! Wake as people read it (ADR 0049): the setting after `wake enable` or
//! `wake disable`, and the one line `status` shows for the last wake.

use langspan_core::{WakeEnded, WakeFailure, WakeResult, WakeStep, WakeWorkspace};

/// What `wake enable` and `wake disable` print.
pub(super) fn print_setting(workspace_id: &str, wake: &WakeWorkspace) {
    match &wake.setting {
        Some(setting) => println!(
            "Wake is on for workspace {workspace_id}: {} ({}) starts headless in a Git worktree of its own for an owner message nobody has taken for {} s, once no session there is live; at most {} a day, each stopped after {} s. It gets only what that host's own settings allow unattended.",
            setting.host, setting.path, setting.after_s, setting.max_per_day, setting.run_limit_s
        ),
        None => println!("Wake is off for workspace {workspace_id}."),
    }
    if let Some(line) = status_line(wake) {
        println!("{line}");
    }
}

/// `status`'s line for each workspace's running or last wake.
pub(super) fn print_lines(state: &langspan_core::State) {
    for (workspace_id, wake) in state.wakes() {
        if let Some(line) = status_line(wake) {
            println!("Workspace {workspace_id} {line}");
        }
    }
}

/// The `wake:` line for the running wake or, without one, the last.
pub(super) fn status_line(wake: &WakeWorkspace) -> Option<String> {
    if let Some(run) = &wake.running {
        return Some(format!(
            "wake: {} started for {} (pid {})",
            run.host, run.message_id, run.pid
        ));
    }
    let ended = wake.last.as_ref()?;
    Some(format!(
        "wake: {} {} for {} ({})",
        ended.host,
        verb(ended),
        ended.message_id,
        detail(ended)
    ))
}

fn verb(ended: &WakeEnded) -> &'static str {
    match &ended.step {
        WakeStep::Failed { .. } => "failed",
        _ => "finished",
    }
}

fn detail(ended: &WakeEnded) -> String {
    let mut parts = Vec::new();
    match &ended.step {
        WakeStep::Finished {
            result,
            exit_code,
            signal,
        } => {
            parts.push(
                match result {
                    WakeResult::Exited => "exited",
                    WakeResult::StoppedAtLimit => "stopped at its limit",
                    WakeResult::Interrupted => "interrupted",
                }
                .to_owned(),
            );
            parts.extend(exit_code.map(|code| format!("exit {code}")));
            parts.extend(signal.map(|signal| format!("signal {signal}")));
        }
        WakeStep::Failed {
            reason,
            os_error,
            exit_code,
            ..
        } => {
            parts.push(
                match reason {
                    WakeFailure::HostMissing => "host_missing",
                    WakeFailure::WorktreeFailed => "worktree_failed",
                    WakeFailure::SpawnFailed => "spawn_failed",
                    WakeFailure::NoSession => "no_session",
                }
                .to_owned(),
            );
            parts.extend(os_error.map(|code| format!("os error {code}")));
            parts.extend(exit_code.map(|code| format!("exit {code}")));
        }
        WakeStep::Started { .. } => {}
    }
    if let Some(ms) = ended.duration_ms {
        parts.push(format!("{} min", ms / 60_000));
    }
    parts.join(", ")
}
