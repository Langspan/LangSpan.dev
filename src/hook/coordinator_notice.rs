use super::{Operation, Phase, ToolResult, held_once, tool_call};
use crate::{
    fs::local,
    hosts::port::{Config, Reply},
    install::{binary_version, service, user_install::detect::UserHome},
    ipc::client,
    protocol::Request,
};
use langspan_core::{Command, Outcome};
use std::{fs, io::ErrorKind, path::Path, time::Instant};

const AWAY: &str = "LangSpan is not answering, so your edits are not coordinated with other agents. Keep working, but read each file again right before you edit it. If this goes on, run `langspan doctor`. You will hear when it is back.";
const BACK: &str = "LangSpan is back and coordinates your edits again. Other agents may have changed files in the meantime: read a file again before you edit it.";

pub(super) fn execute(operation: Operation, config: &Config, deadline: Instant) -> Reply {
    let (event, heard) = match operation.phase {
        Phase::Pre | Phase::ShellPre { .. } => (
            "PreToolUse",
            operation.pre_tool_context && !config.native_grok,
        ),
        Phase::Post(ToolResult::Succeeded) | Phase::ShellPost { ran: true, .. } => (
            "PostToolUse",
            operation.mid_turn_context && config.native_grok,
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
        let _ = local::private_directory(&dir);
        super::wait::prune(&dir);
        let marked = local::new_private_file(&told);
        if marked.is_err_and(|error| error.kind() == ErrorKind::AlreadyExists) {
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

pub(crate) fn older(state_dir: &Path, deadline: Instant) -> Option<String> {
    let asked = Request::new("read", Command::Version);
    let answer = client::call_until(state_dir, &asked, deadline).ok()?;
    let Outcome::Version { version, pid } = answer.outcome else {
        return None;
    };
    let installed = binary_version::VERSION;
    if binary_version::order(&version, installed)? != std::cmp::Ordering::Less {
        return None;
    }
    let restart = service::restart_command(&UserHome::new(None).ok()?, state_dir)
        .unwrap_or_else(|| format!("`kill {pid}`: the next agent step starts the new one"));
    Some(format!(
        "LangSpan {installed} is installed, but its coordinator still runs {version}. When no agent is editing, run {restart}."
    ))
}
