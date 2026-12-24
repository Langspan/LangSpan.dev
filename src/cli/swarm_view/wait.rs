//! `swarm view --wait`: ends as soon as the person is needed or the run is
//! over, so that the tool that runs it in the background can tell them where
//! they are.
use super::{Dashboard, SwarmMemberState, SwarmView, WaitKind};
use crate::install::{quote, user_install::detect};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long the coordinator may be away, as while it restarts.
const AWAY: Duration = Duration::from_secs(60);

pub(in crate::cli) struct Need {
    pub(super) member: String,
    pub(super) key: String,
}

/// Every wait only the person can end, each under a key that a later wait of
/// the same member does not share. An idle member is none while another one
/// still works.
pub(super) fn needs(view: &SwarmView) -> Vec<Need> {
    let live = (view.swarm.members.iter()).filter(|m| {
        !matches!(
            m.state,
            SwarmMemberState::Exited | SwarmMemberState::Unstarted
        )
    });
    let all_idle = (live.clone()).all(|m| m.waiting.is_some_and(|w| w.kind == WaitKind::Idle));
    let person = |m: &&super::SwarmMember| match m.waiting.map(|w| w.kind) {
        Some(WaitKind::Idle) => all_idle && m.reservation.lead,
        waiting => waiting.is_some(),
    };
    let mut needs: Vec<_> = (view.swarm.members.iter())
        .filter(person)
        .filter_map(|m| {
            let since = m.waiting?.since;
            let member = crate::text::clean(&m.reservation.name, 120);
            let key = format!("{member}:{}.{}", since.generation, since.at_ms);
            Some(Need { member, key })
        })
        .collect();
    needs.sort_by(|a, b| a.key.cmp(&b.key));
    needs
}

pub(in crate::cli) fn command(
    state: &Path,
    id: &str,
    seen: &[Need],
) -> Result<String, crate::Error> {
    let keys: Vec<_> = seen.iter().map(|need| need.key.as_str()).collect();
    let seen = match keys.is_empty() {
        true => String::new(),
        false => format!(" --seen {}", quote(&keys.join(","))),
    };
    scoped(state, &format!("langspan swarm view {id} --wait{seen}"))
}

fn scoped(state: &Path, command: &str) -> Result<String, crate::Error> {
    let scope = detect::scope(&detect::UserHome::new(None)?, state);
    Ok(detect::program_in(&format!("{command}{scope}")))
}

fn go_there(
    state: &Path,
    id: &str,
    member: &str,
    root: &Path,
) -> Result<Vec<String>, crate::Error> {
    let attach = scoped(
        state,
        &format!("langspan swarm attach {id} --member {member}"),
    )?;
    let mut lines = vec![format!("Go to {member}: {attach}")];
    #[cfg(unix)]
    if let Some(open) = crate::swarm::requirements::window(&attach, root) {
        lines.push(format!("Or open it in a new window: {open}"));
    }
    #[cfg(not(unix))]
    let _ = root;
    Ok(lines)
}

fn report(
    state: &Path,
    dashboard: &Dashboard,
    view: &SwarmView,
    root: &Path,
) -> Result<String, crate::Error> {
    let id = &view.swarm.swarm_id;
    let mut text = super::render(dashboard, Some(id), |swarm| super::tasks(state, swarm));
    if view.swarm.ended.is_some() {
        return Ok(text);
    }
    let needs = needs(view);
    for need in &needs {
        for line in go_there(state, id, &need.member, root)? {
            text.push_str(&format!("{line}\n"));
        }
    }
    text.push_str(&format!("Keep watching: {}\n", command(state, id, &needs)?));
    Ok(text)
}

pub(super) fn run(state: &Path, id: Option<&str>, seen: &str) -> Result<u8, crate::Error> {
    let here = super::super::swarm_workspace(state)?;
    let seen: BTreeSet<&str> = seen.split(',').collect();
    let mut id = id.map(str::to_owned);
    let mut answered: Option<Instant> = None;
    loop {
        let next = Instant::now() + super::REFRESH;
        match super::dashboard(state) {
            Ok(dashboard) => {
                answered = Some(Instant::now());
                let view = match super::swarm(&dashboard, &here.workspace_id, id.as_deref()) {
                    Ok(view) => view,
                    Err(error) if id.is_none() => return Err(error),
                    Err(_) => {
                        println!("The swarm was stopped or is gone.");
                        return Ok(0);
                    }
                };
                let new = needs(view)
                    .iter()
                    .any(|need| !seen.contains(need.key.as_str()));
                if new || view.swarm.ended.is_some() {
                    print!("{}", report(state, &dashboard, view, &here.root)?);
                    return Ok(0);
                }
                id = Some(view.swarm.swarm_id.clone());
            }
            Err(error) if answered.is_none_or(|at| at.elapsed() > AWAY) => return Err(error),
            Err(_) => {}
        }
        crate::process::bounded::wait_for_deadline(next);
    }
}
