use super::{
    Stopped,
    unix::{kill, target_gone},
};
use crate::process::{bounded, group::RecordedGroup};
use crate::tmux::{Tmux, TmuxError};
use langspan_core::{ProcessIdentity, Swarm, SwarmPane};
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

pub(super) fn leads_group(pid: u32) -> bool {
    RecordedGroup::from_pid(pid).is_some_and(RecordedGroup::has_leader)
}

enum Pane {
    Live(RecordedGroup),
    Dead,
    Skip,
    Gone,
}

fn group_finished(group: RecordedGroup, _pid: u32, _deadline: Instant) -> bool {
    match group.exists() {
        Ok(false) => true,
        #[cfg(target_os = "linux")]
        Ok(true) => only_zombies(_pid, _deadline) || matches!(group.exists(), Ok(false)),
        _ => false,
    }
}

#[cfg(target_os = "linux")]
fn only_zombies(pgid: u32, deadline: Instant) -> bool {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else {
        return false;
    };
    let mut proc_mounts = mounts.lines().filter_map(|line| {
        let mut fields = line.split_ascii_whitespace().skip(1);
        (fields.next() == Some("/proc")).then(|| (fields.next(), fields.next()))
    });
    let (Some((Some("proc"), Some(options))), None) = (proc_mounts.next(), proc_mounts.next())
    else {
        return false;
    };
    if options.split(',').any(|opt| opt.starts_with("hidepid=")) {
        return false;
    }
    let Ok(bounded::BoundedOutput::Exited { status, stdout, .. }) = bounded::run_program(
        "/bin/ps",
        &["-eL", "-o", "pgid=,state="],
        bounded::Environment {
            clear: true,
            set: &[],
        },
        deadline,
        bounded::Capture::Complete(1024 * 1024),
        bounded::Capture::Prefix(0),
    ) else {
        return false;
    };
    let Ok(listing) = std::str::from_utf8(&stdout) else {
        return false;
    };
    let mut found = false;
    for row in listing.lines() {
        let mut fields = row.split_ascii_whitespace();
        let Some(group) = fields.next().and_then(|p| p.parse::<u32>().ok()) else {
            return false;
        };
        if group == pgid {
            if fields.next() != Some("Z") {
                return false;
            }
            found = true;
        }
    }
    status.success() && found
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
    let Some(group) = RecordedGroup::from_pid(pane.pid) else {
        return Ok(Pane::Skip);
    };
    let process = match tmux.member_process(&pane.pane_id) {
        Err(e) if target_gone(&e) => return Ok(Pane::Gone),
        result => result?,
    };
    match process {
        (false, Some(pid))
            if pid == pane.pid
                && group.has_leader()
                && crate::process::identify(pid).as_ref().ok() == Some(identity) =>
        {
            Ok(Pane::Live(group))
        }
        (true, _)
            if group_finished(group, pane.pid, Instant::now() + crate::tmux::CALL_TIMEOUT) =>
        {
            Ok(Pane::Dead)
        }
        (true, _) if children.iter().any(|child| group.contains(child)) => Ok(Pane::Live(group)),
        _ => Ok(Pane::Skip),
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
                let witnesses = group.members()?;
                match inspect(tmux, &swarm.swarm_id, pane, &identity, &[])? {
                    Pane::Live(group) => {
                        group.terminate()?;
                        pending.push((pane, group, identity, witnesses));
                    }
                    Pane::Dead => close.push((pane, identity)),
                    Pane::Skip => stopped.left.push(pane.pane_id.clone()),
                    Pane::Gone => {}
                }
            }
            Pane::Dead => close.push((pane, identity)),
            Pane::Skip => stopped.left.push(pane.pane_id.clone()),
            Pane::Gone => {}
        }
    }
    let grace = Instant::now() + Duration::from_secs(5);
    while pending
        .iter()
        .any(|(_, group, _, _)| matches!(group.exists(), Ok(true)))
        && Instant::now() < grace
    {
        crate::process::bounded::wait_for_deadline(
            grace.min(Instant::now() + Duration::from_millis(50)),
        );
    }
    for (pane, _, identity, witnesses) in pending {
        match inspect(tmux, &swarm.swarm_id, pane, &identity, &witnesses)? {
            Pane::Live(group) => {
                group.kill()?;
                let deadline = Instant::now() + crate::tmux::CALL_TIMEOUT;
                let gone = bounded::poll_until(deadline, Duration::from_millis(25), || {
                    Ok(group_finished(group, pane.pid, deadline).then_some(()))
                })?;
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
            match tmux.member_process(pane) {
                Err(error) if target_gone(&error) => {}
                Err(error) => return Err(error.into()),
                Ok((true, _)) => kill(tmux, pane, stopped)?,
                Ok((false, Some(live))) if crate::process::identify(live).ok() == original => {
                    kill(tmux, pane, stopped)?
                }
                Ok(_) => stopped.left.push(pane.to_owned()),
            }
        }
        Ok(_) => stopped.left.push(pane.to_owned()),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_group_finishes_when_its_last_process_exits_before_reaping() {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    use std::os::unix::process::CommandExt;

    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let group = RecordedGroup::from_pid(child.id()).unwrap();
    let mut sibling = std::process::Command::new("sleep")
        .arg("60")
        .process_group(child.id().try_into().unwrap())
        .spawn()
        .unwrap();
    let pid = child.id();
    let finished = || group_finished(group, pid, Instant::now() + crate::tmux::CALL_TIMEOUT);
    let leader_running = !finished();
    child.kill().unwrap();
    waitid(
        WaitId::Pid(Pid::from_child(&child)),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    )
    .unwrap();
    let still_running = !finished();
    sibling.kill().unwrap();
    sibling.wait().unwrap();
    let finished = finished();
    child.wait().unwrap();
    assert!(leader_running);
    assert!(still_running, "another process in the group is running");
    assert!(finished, "the group contains only an unreaped process");
}
