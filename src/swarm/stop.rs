use super::{
    Stopped,
    unix::{kill, target_gone},
};
use crate::process::{bounded, group::RecordedGroup};
use crate::tmux::{Tmux, TmuxError};
use langspan_core::{ProcessIdentity, Swarm, SwarmMemberState, SwarmPane};
use std::path::Path;
use std::time::{Duration, Instant};

const STOP_GRACE: Duration = Duration::from_secs(5);

pub(super) fn stop_lock_wait() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = crate::text::test_setting::var("LANGSPAN_TEST_STOP_LOCK_WAIT_MS")
        .ok()
        .and_then(|value| value.trim().parse().ok())
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(5)
}

pub(super) fn lock_panes(
    state: &Path,
    swarm: &str,
    role: &str,
    wait: Duration,
) -> Result<std::fs::File, crate::Error> {
    let dir = state.join("swarm").join("panes");
    crate::fs::local::private_directory(&dir)?;
    let path = dir.join(crate::ids::wire_id("pane-lock", &[swarm]));
    let file = crate::fs::local::private_file(&path, true)?;
    let mut waiting = false;
    let mut attempt = || match file.try_lock() {
        Ok(()) => Ok(Some(())),
        Err(std::fs::TryLockError::WouldBlock) => {
            if !std::mem::replace(&mut waiting, true) {
                announce_wait_to_test();
            }
            Ok(None)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    };
    let failed = |e: std::io::Error| {
        format!(
            "Cannot change panes for swarm {swarm} ({e}). Retry after its pane operation finishes."
        )
    };
    let deadline = Instant::now() + wait;
    if bounded::poll_until(deadline, Duration::from_millis(25), &mut attempt)
        .map_err(failed)?
        .is_none()
    {
        let holder = holder_while_locked(&path);
        if attempt().map_err(failed)?.is_none() {
            return Err(format!(
                "Cannot change panes for swarm {swarm}: {holder}. Retry after its pane operation finishes."
            )
            .into());
        }
    }
    let _unrecorded_holder_reads_as_unknown = record_holder(&file, role);
    Ok(file)
}

fn record_holder(file: &std::fs::File, role: &str) -> Result<(), crate::Error> {
    use std::os::unix::fs::FileExt;
    file.set_len(0)?;
    let record = serde_json::json!({
        "identity": crate::process::identify(std::process::id())?,
        "role": role,
        "since_ms": crate::store::wall_now_ms(),
    });
    file.write_all_at(&serde_json::to_vec(&record)?, 0)?;
    Ok(())
}

fn holder_while_locked(path: &Path) -> String {
    let record = crate::fs::local::read_private(path, 4096)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let field = |name: &str| record.as_ref().and_then(|r| r.get(name));
    let identity = field("identity")
        .and_then(|i| serde_json::from_value::<ProcessIdentity>(i.clone()).ok())
        .filter(|i| crate::process::probe(i) == langspan_core::LivenessStatus::Alive);
    let role = field("role").and_then(serde_json::Value::as_str);
    let since = field("since_ms").and_then(serde_json::Value::as_u64);
    match (role, identity, since) {
        (Some(role), Some(identity), Some(since)) => {
            let held = Duration::from_millis(crate::store::wall_now_ms().saturating_sub(since));
            format!(
                "the {role} process (pid {}) has held its pane lock for {} s",
                identity.pid,
                held.as_secs()
            )
        }
        _ => "an unknown process holds its pane lock".into(),
    }
}

fn announce_wait_to_test() {
    #[cfg(debug_assertions)]
    if let Some(path) = crate::text::test_setting::var_os("LANGSPAN_TEST_PANE_LOCK_WAITING") {
        let _ = std::fs::write(path, b"");
    }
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
    let grace = Instant::now()
        + crate::text::test_setting::at_most("LANGSPAN_TEST_STOP_GRACE_MS", STOP_GRACE);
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
#[path = "../../tests/properties/terminal/pane_lock.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_agent_has_five_seconds_to_end_by_itself() {
        assert_eq!(STOP_GRACE, Duration::from_secs(5));
    }

    fn lock_state(name: &str) -> std::path::PathBuf {
        let state =
            std::env::temp_dir().join(format!("ls-pane-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        crate::fs::local::private_directory(&state).unwrap();
        state
    }

    #[test]
    fn a_held_pane_lock_refusal_names_the_holder_role_and_pid() {
        let state = lock_state("held");
        let held = lock_panes(&state, "s", "stop", Duration::ZERO).unwrap();
        let refusal = lock_panes(&state, "s", "control pane", Duration::from_millis(30))
            .unwrap_err()
            .to_string();
        assert_eq!(
            refusal,
            format!(
                "Cannot change panes for swarm s: the stop process (pid {}) has held its pane lock for 0 s. Retry after its pane operation finishes.",
                std::process::id()
            )
        );
        drop(held);
        lock_panes(&state, "s", "control pane", Duration::ZERO).unwrap();
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_pane_lock_held_without_a_record_has_an_unknown_holder() {
        let state = lock_state("unknown");
        let dir = state.join("swarm").join("panes");
        crate::fs::local::private_directory(&dir).unwrap();
        let path = dir.join(crate::ids::wire_id("pane-lock", &["s"]));
        let older = crate::fs::local::private_file(&path, true).unwrap();
        older.try_lock().unwrap();
        assert_eq!(
            lock_panes(&state, "s", "stop", Duration::ZERO)
                .unwrap_err()
                .to_string(),
            "Cannot change panes for swarm s: an unknown process holds its pane lock. Retry after its pane operation finishes."
        );
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn a_pane_lock_whose_recorded_holder_is_gone_has_an_unknown_holder() {
        use std::os::unix::fs::FileExt;
        let state = lock_state("gone");
        let dir = state.join("swarm").join("panes");
        crate::fs::local::private_directory(&dir).unwrap();
        let path = dir.join(crate::ids::wire_id("pane-lock", &["s"]));
        let held = crate::fs::local::private_file(&path, true).unwrap();
        held.try_lock().unwrap();
        let gone = serde_json::json!({
            "identity": {"pid": std::process::id(), "start_token": "an earlier process"},
            "role": "control pane",
            "since_ms": 0,
        });
        held.write_all_at(&serde_json::to_vec(&gone).unwrap(), 0)
            .unwrap();
        assert_eq!(
            lock_panes(&state, "s", "stop", Duration::ZERO)
                .unwrap_err()
                .to_string(),
            "Cannot change panes for swarm s: an unknown process holds its pane lock. Retry after its pane operation finishes."
        );
        std::fs::remove_dir_all(state).unwrap();
    }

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
