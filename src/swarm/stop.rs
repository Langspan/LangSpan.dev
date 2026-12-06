use super::{
    Stopped,
    unix::{kill, target_gone},
};
use crate::process::bounded::{self, BoundedOutput, Capture, Environment};
use crate::tmux::{Tmux, TmuxError};
use langspan_core::{ProcessIdentity, Swarm, SwarmPane};
use rustix::process::{Pid, Signal, getpgid, kill_process_group, test_kill_process_group};
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) fn lock_panes(state: &Path, swarm: &str) -> Result<std::fs::File, crate::Error> {
    let dir = state.join("swarm").join("panes");
    crate::fs::local::private_directory(&dir)?;
    let file = crate::fs::local::private_file(
        &dir.join(crate::ids::wire_id("pane-lock", &[swarm])),
        true,
    )?;
    file.try_lock().map_err(|e| {
        format!(
            "Cannot change panes for swarm {swarm} ({e}). Retry after its pane operation finishes."
        )
    })?;
    Ok(file)
}

fn record_path(state: &Path, swarm: &str, pane: &str, member: &str) -> std::path::PathBuf {
    let key = crate::ids::wire_id("pane", &[swarm, pane, member]);
    state.join("swarm").join("panes").join(key)
}

pub(super) fn record(
    state: &Path,
    swarm: &str,
    pane: &crate::tmux::CreatedPane,
    member: &str,
) -> Result<(), crate::Error> {
    let file = record_path(state, swarm, &pane.pane_id, member);
    let identity = crate::process::identify(pane.pid)?;
    crate::fs::local::replace_file(&file, &serde_json::to_vec(&identity)?, true)?;
    Ok(())
}

pub(super) fn original(
    state: &Path,
    swarm: &str,
    pane: &str,
    member: &str,
) -> Result<Option<ProcessIdentity>, crate::Error> {
    let file = record_path(state, swarm, pane, member);
    Ok(crate::fs::local::read_private(&file, 256)?
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()?)
}

fn recorded_group(pid: u32) -> Option<Pid> {
    i32::try_from(pid)
        .ok()
        .filter(|id| *id > 1)
        .and_then(Pid::from_raw)
}

pub(super) fn leads_group(pid: u32) -> bool {
    recorded_group(pid).is_some_and(|group| getpgid(Some(group)) == Ok(group))
}

enum Pane {
    Live(Pid),
    Dead,
    Skip,
    Gone,
}

fn inspect(
    tmux: &Tmux,
    swarm: &str,
    pane: &SwarmPane,
    identity: &ProcessIdentity,
    children: &[ProcessIdentity],
) -> Result<Pane, TmuxError> {
    let tag = match tmux.pane_swarm_tag(&pane.pane_id) {
        Err(e) if target_gone(&e) => return Ok(Pane::Gone),
        other => other?,
    };
    if tag.as_deref() != Some(swarm) {
        return Ok(Pane::Skip);
    }
    let Some(group) = recorded_group(pane.pid) else {
        return Ok(Pane::Skip);
    };
    let process = match tmux.member_process(&pane.pane_id) {
        Err(e) if target_gone(&e) => return Ok(Pane::Gone),
        result => result?,
    };
    match process {
        (false, Some(pid))
            if pid == pane.pid
                && leads_group(pane.pid)
                && crate::process::identify(pid).as_ref().ok() == Some(identity) =>
        {
            Ok(Pane::Live(group))
        }
        (true, _) if children.iter().any(|child| still_in_group(child, group)) => {
            Ok(Pane::Live(group))
        }
        (true, _) if test_kill_process_group(group) == Err(rustix::io::Errno::SRCH) => {
            Ok(Pane::Dead)
        }
        _ => Ok(Pane::Skip),
    }
}

fn children(group: Pid) -> Result<Vec<ProcessIdentity>, crate::Error> {
    let deadline = Instant::now() + crate::tmux::CALL_TIMEOUT;
    let output = bounded::run_program(
        "/bin/ps",
        &["-A", "-o", "pid=,pgid="],
        Environment {
            clear: true,
            ..Environment::default()
        },
        deadline,
        Capture::Complete(1024 * 1024),
        Capture::Prefix(512),
    )
    .map_err(std::io::Error::from)?;
    let BoundedOutput::Exited { status, stdout, .. } = output else {
        return Err("Timed out reading swarm process groups.".into());
    };
    if !status.success() {
        return Err("Could not read swarm process groups.".into());
    }
    let mut children = Vec::new();
    for row in std::str::from_utf8(&stdout)?.lines() {
        let mut fields = row.split_whitespace();
        let pid: u32 = fields.next().ok_or("Missing process ID.")?.parse()?;
        let pgid: i32 = fields.next().ok_or("Missing process group.")?.parse()?;
        if pgid == group.as_raw_pid() && pid != pgid as u32 {
            if Instant::now() >= deadline {
                return Err("Timed out identifying swarm processes.".into());
            }
            if let Ok(identity) = crate::process::identify(pid)
                && still_in_group(&identity, group)
            {
                children.push(identity);
            }
        }
    }
    Ok(children)
}

fn still_in_group(identity: &ProcessIdentity, group: Pid) -> bool {
    recorded_group(identity.pid).is_some_and(|pid| {
        getpgid(Some(pid)) == Ok(group)
            && rustix::process::getsid(Some(pid)) == Ok(group)
            && crate::process::identify(identity.pid).as_ref().ok() == Some(identity)
    })
}

fn signal(group: Pid, sig: Signal) -> Result<(), rustix::io::Errno> {
    match kill_process_group(group, sig) {
        Err(rustix::io::Errno::SRCH) => Ok(()),
        other => other,
    }
}

pub(super) fn members(
    state: &std::path::Path,
    tmux: &Tmux,
    swarm: &Swarm,
    stopped: &mut Stopped,
) -> Result<(), crate::Error> {
    let mut pending = Vec::new();
    let mut close = Vec::new();
    for member in &swarm.members {
        let Some(pane) = &member.pane else { continue };
        let Some(identity) = original(
            state,
            &swarm.swarm_id,
            &pane.pane_id,
            &member.reservation.name,
        )?
        .filter(|i| i.pid == pane.pid) else {
            stopped.left.push(pane.pane_id.clone());
            continue;
        };
        match inspect(tmux, &swarm.swarm_id, pane, &identity, &[])? {
            Pane::Live(group) => {
                let witnesses = children(group)?;
                if !matches!(
                    inspect(tmux, &swarm.swarm_id, pane, &identity, &[])?,
                    Pane::Live(_)
                ) {
                    stopped.left.push(pane.pane_id.clone());
                    continue;
                }
                signal(group, Signal::TERM)?;
                pending.push((pane, group, identity, witnesses));
            }
            Pane::Dead => close.push((pane, identity)),
            Pane::Skip => stopped.left.push(pane.pane_id.clone()),
            Pane::Gone => {}
        }
    }
    let grace = Instant::now() + Duration::from_secs(5);
    while pending
        .iter()
        .any(|(_, group, _, _)| test_kill_process_group(*group).is_ok())
        && Instant::now() < grace
    {
        crate::process::bounded::wait_for_deadline(
            grace.min(Instant::now() + Duration::from_millis(50)),
        );
    }
    for (pane, _, identity, witnesses) in pending {
        match inspect(tmux, &swarm.swarm_id, pane, &identity, &witnesses)? {
            Pane::Live(group) => {
                signal(group, Signal::KILL)?;
                let gone = bounded::poll_until(
                    Instant::now() + crate::tmux::CALL_TIMEOUT,
                    Duration::from_millis(25),
                    || {
                        Ok(
                            (test_kill_process_group(group) == Err(rustix::io::Errno::SRCH))
                                .then_some(()),
                        )
                    },
                )?;
                if gone.is_none() {
                    return Err(format!(
                        "Process group for pane {} is still present after SIGKILL.",
                        pane.pane_id
                    )
                    .into());
                }

                close.push((pane, identity));
            }
            Pane::Dead => close.push((pane, identity)),
            Pane::Skip => stopped.left.push(pane.pane_id.clone()),
            Pane::Gone => {}
        }
    }
    for (pane, identity) in close {
        match inspect(tmux, &swarm.swarm_id, pane, &identity, &[])? {
            Pane::Live(_) | Pane::Dead => kill(tmux, &pane.pane_id, stopped)?,
            Pane::Skip => stopped.left.push(pane.pane_id.clone()),
            Pane::Gone => {}
        }
    }
    Ok(())
}

pub(super) fn close_control(
    state_dir: &Path,
    tmux: &Tmux,
    pane: &str,
    stopped: &mut Stopped,
) -> Result<(), crate::Error> {
    let original = original(state_dir, &stopped.swarm_id, pane, "control")?;
    match tmux.pane_swarm_tag(pane) {
        Err(error) if target_gone(&error) => {}
        Ok(Some(tag)) if tag == stopped.swarm_id && original.is_some() => {
            match tmux.member_process(pane)? {
                (true, _) => kill(tmux, pane, stopped)?,
                (false, Some(live)) if crate::process::identify(live).ok() == original => {
                    kill(tmux, pane, stopped)?
                }
                _ => stopped.left.push(pane.to_owned()),
            }
        }
        Ok(_) => stopped.left.push(pane.to_owned()),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
