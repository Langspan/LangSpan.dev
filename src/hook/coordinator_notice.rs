use crate::{
    install::{binary_version, service, user_install::detect::UserHome},
    ipc::client,
    protocol::Request,
};
use langspan_core::{Command, Outcome};
use std::{path::Path, time::Instant};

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
