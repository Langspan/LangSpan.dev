use super::{Operation, Phase, ToolResult, TurnNews, held_once, tool_call};
use crate::{
    fs::local,
    hook_workspace::{GIT_FAILED, GIT_SLOW},
    hosts::port::{Config, Reply},
    install::binary_version,
    ipc::client,
};
use std::{
    fs,
    io::ErrorKind,
    path::Path,
    time::{Duration, Instant, UNIX_EPOCH},
};

const AWAY: &str = "LangSpan is not answering, so your edits are not coordinated with other agents. Keep working, but read each file again right before you edit it. If this goes on, run `langspan doctor`. You will hear when it is back.";
const BACK: &str = "LangSpan is back and coordinates your edits again. Other agents may have changed files in the meantime: read a file again before you edit it.";
const ASK_AGAIN: &str = "LangSpan is busy and has not answered yet, so make the same edit again.";
const SLOW: &str = "LangSpan did not check this step against other agents' work, because Git took too long to answer. It tries again by itself at your next step. For now, read each file again right before you edit it.";
const LONGEST_HOLD: Duration = Duration::from_secs(30);
const LONG_PAST: Duration = Duration::from_secs(10 * 60);

pub(super) fn held_unanswered(reply: Reply, state_dir: &Path, session: &str) -> Reply {
    let outages = state_dir.join("outages");
    let clock = held_once::mark_path(&outages, &format!("unanswered {session}"));
    if !matches!(reply.coverage, "timeout" | "unavailable") {
        let _ = fs::remove_file(clock);
        return reply;
    }
    let runs = reply.coverage == "timeout"
        && matches!(client::running(state_dir), Ok(true))
        && local::check_endpoint(state_dir).is_ok();
    if !runs {
        return reply;
    }
    let since_the_first = || {
        let first = fs::symlink_metadata(&clock).and_then(|clock| clock.modified());
        first.ok()?.elapsed().ok()
    };
    if since_the_first().is_some_and(|waited| waited >= LONG_PAST) {
        let _ = fs::remove_file(&clock);
    }
    let _ = local::private_directory(&outages);
    let _ = local::new_private_file(&clock);
    if since_the_first().is_some_and(|waited| waited < LONGEST_HOLD) {
        return Reply::deny("denied_unanswered", (ASK_AGAIN, ""), reply.detail);
    }
    let goes_on = UNIX_EPOCH + Duration::from_millis(crate::store::wall_now_ms()) - LONGEST_HOLD;
    let _ = fs::File::options()
        .write(true)
        .open(clock)
        .and_then(|clock| clock.set_modified(goes_on));
    reply
}

pub(super) fn execute(operation: Operation, config: &Config, deadline: Instant) -> Reply {
    let (event, heard) = match operation.phase {
        Phase::Pre | Phase::ShellPre { .. } => (
            "PreToolUse",
            operation.pre_tool_context && !config.native_grok,
        ),
        Phase::Post(ToolResult::Succeeded) | Phase::ShellPost { ran: true, .. } => (
            "PostToolUse",
            operation.turn_news == TurnNews::All && config.native_grok,
        ),
        _ => ("", false),
    };
    let host_session = &operation.host_session;
    let started_as = crate::ids::derived_from(host_session).unwrap_or(host_session);
    let session = format!("{}.{started_as}", operation.source);
    let reply = tool_call::execute(operation, config, deadline);
    if !heard {
        return reply;
    }
    once_per_outage(reply, event, &session, &config.state_dir)
}

pub(super) fn once_per_outage(reply: Reply, event: &str, session: &str, state_dir: &Path) -> Reply {
    let dir = state_dir.join("outages");
    let away = matches!(reply.coverage, "unavailable" | "timeout");
    let back = matches!(
        reply.coverage,
        "admitted" | "observed" | "read_recorded" | "no_briefing"
    );
    if !reply.stdout.is_empty() || !(away || back) {
        return reply;
    }
    let told = held_once::mark_path(&dir, session);
    let notice = if away {
        if !first_time(&dir, session) {
            return reply;
        }
        AWAY
    } else if fs::remove_file(&told).is_ok() {
        BACK
    } else {
        return reply;
    };
    Reply {
        stdout: Reply::told(event, notice),
        ..reply
    }
}

pub(super) fn without_git(reply: Reply, event: &str, session: &str, state_dir: &Path) -> Reply {
    let (marks, notice) = match reply.coverage {
        GIT_FAILED => (
            "git-failed",
            format!(
                "LangSpan does not coordinate your edits in this folder with other agents, because Git fails here. Run `git status` here to see it, and tell the person: the repair is theirs. Until it works, read each file again right before you edit it. {}",
                reply.detail
            ),
        ),
        GIT_SLOW => ("git-slow", SLOW.to_owned()),
        _ => return reply,
    };
    if !first_time(&state_dir.join(marks), session) {
        return reply;
    }
    Reply {
        stdout: Reply::told(event, &notice),
        ..reply
    }
}

fn first_time(dir: &Path, session: &str) -> bool {
    let _ = local::private_directory(dir);
    super::wait::prune(dir);
    let marked = local::new_private_file(&held_once::mark_path(dir, session));
    marked
        .err()
        .is_none_or(|error| error.kind() != ErrorKind::AlreadyExists)
}

pub(crate) fn older(state_dir: &Path, deadline: Instant) -> Option<String> {
    let (version, pid) = client::who_runs(state_dir, deadline).ok()?;
    let installed = binary_version::VERSION;
    if binary_version::order(&version, installed)? != std::cmp::Ordering::Less {
        return None;
    }
    Some(format!(
        "LangSpan {installed} is installed, but its coordinator still runs {version}. When no agent is editing, run `kill {pid}`: the next agent step starts the new one."
    ))
}
