use super::{
    Stopped,
    unix::{kill, target_gone},
};
use crate::process::{bounded, group::RecordedGroup};
use crate::tmux::{Tmux, TmuxError};
use langspan_core::{ProcessIdentity, Swarm, SwarmMemberState, SwarmPane};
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
    crate::fs::local::read_private(&file, 256)?
        .map(|bytes| {
            serde_json::from_slice(&bytes).map_err(|error| {
                crate::text::newer_record(&file, &error)
                    .map_or_else(|| crate::Error::from(error), crate::Error::from)
            })
        })
        .transpose()
}

pub(super) fn leads_group(pid: u32, timeout: Duration) -> bool {
    RecordedGroup::from_pid(pid)
        .is_some_and(|group| group.wait_for_leader(Instant::now() + timeout))
}

enum Pane {
    Live(RecordedGroup),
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
            if matches!(
                group.has_live_members(Instant::now() + tmux.call_timeout()),
                Ok(false)
            ) =>
        {
            Ok(Pane::Dead)
        }
        (true, _) if children.iter().any(|child| group.contains(child)) => Ok(Pane::Live(group)),
        _ => Ok(Pane::Skip),
    }
}

pub(super) fn closed_live_members<'a>(
    swarm: &'a Swarm,
    stopped: &Stopped,
) -> impl Iterator<Item = &'a str> {
    swarm
        .members
        .iter()
        .filter(|m| {
            matches!(
                m.state,
                SwarmMemberState::Started | SwarmMemberState::Joined
            ) && m
                .pane
                .as_ref()
                .is_some_and(|p| !stopped.left.contains(&p.pane_id))
        })
        .map(|m| m.reservation.name.as_str())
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
        .any(|(_, group, _, _)| matches!(group.has_live_members(grace), Ok(true)))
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
                let deadline = Instant::now() + tmux.call_timeout();
                let gone = bounded::poll_until(deadline, Duration::from_millis(25), || {
                    Ok(matches!(group.has_live_members(deadline), Ok(false)).then_some(()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_record_from_a_newer_build_is_refused_naming_the_file() {
        let state =
            std::env::temp_dir().join(format!("ls-swarm-pane-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let path = record_path(&state, "s", "p", "m");
        crate::fs::local::replace_private(
            path.parent().unwrap(),
            path.file_name().unwrap().to_str().unwrap(),
            br#"{"pid":1,"start_token":"t","from_the_future":1}"#,
        )
        .unwrap();
        let (shown, unknown) = (path.display().to_string(), "from_the_future");
        assert_eq!(
            original(&state, "s", "p", "m").unwrap_err().to_string(),
            format!(
                "{shown} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {shown} aside"
            )
        );
        std::fs::remove_dir_all(state).unwrap();
    }
}
