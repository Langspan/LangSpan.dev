use crate::summary::{Doing, doing, editing};
use crate::{Session, State, agent};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) type AtWork = (String, String, Option<String>, Option<String>, u64, u32);

const NAMED: usize = 12;
const TASK_CHARS: usize = 160;
const MAX_DEPTH: usize = 8;

fn started_by_a_person<'a>(state: &'a State, session: &'a Session) -> &'a str {
    let mut at = session;
    for _ in 0..MAX_DEPTH {
        let Some(parent) = at.parent.as_deref().and_then(|id| state.sessions.get(id)) else {
            break;
        };
        if parent.generation != state.generation
            || crate::sessions::finished(state, &parent.session_id)
        {
            break;
        }
        at = parent;
    }
    agent(&at.session_id)
}

#[derive(Default)]
struct Group<'a> {
    last_ms: u64,
    own: Option<(u64, &'a Session)>,
    working: Option<&'a Session>,
    subagents: BTreeSet<&'a str>,
    task: Option<(u64, &'a str)>,
}

pub(crate) fn overview(state: &State, now_ms: u64) -> (Vec<AtWork>, u32, u32) {
    let editing = editing(state, now_ms);
    let mut groups: BTreeMap<&str, Group> = BTreeMap::new();
    for session in state.sessions.values() {
        let id = session.session_id.as_str();
        let doing = match doing(state, session, now_ms, editing.contains(id)) {
            None | Some(Doing::Over) => continue,
            Some(doing) => doing,
        };
        let activity = (state.activity_of(id)).filter(|a| a.generation == state.generation);
        let seen = activity.map_or(0, |a| a.last_seen_ms());
        let person = started_by_a_person(state, session);
        let group = groups.entry(person).or_default();
        let subagent = agent(id) != person;
        if doing == Doing::Working {
            group.last_ms = group.last_ms.max(seen);
            group.working = group.working.or(Some(session));
            if subagent {
                group.subagents.insert(agent(id));
            }
        }
        if !subagent {
            if group.own.is_none_or(|(at, _)| at <= seen) {
                group.own = Some((seen, session));
            }
            let task = activity.and_then(|a| a.summary.as_deref());
            if let Some(task) = task.filter(|_| group.task.is_none_or(|(at, _)| at <= seen)) {
                group.task = Some((seen, task));
            }
        }
    }
    let (mut working, idle): (Vec<_>, Vec<_>) =
        (groups.into_iter()).partition(|(_, group)| group.working.is_some());
    working.sort_by_key(|(_, group)| core::cmp::Reverse(group.last_ms));
    let idle = u32::try_from(idle.len()).unwrap_or(u32::MAX);
    let more = u32::try_from(working.len().saturating_sub(NAMED)).unwrap_or(u32::MAX);
    let rows = (working.into_iter().take(NAMED))
        .filter_map(|(id, group)| {
            let place = group.own.map(|(_, session)| session).or(group.working)?;
            let id = if crate::sessions::finished(state, id) {
                &place.session_id
            } else {
                id
            };
            let root = &state.workspaces.get(&place.workspace_id)?.root;
            let folder = root.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/");
            let branch = state
                .workspace_git
                .get(&place.workspace_id)
                .and_then(|git| git.branch_ref.clone());
            let task = group
                .task
                .map(|(_, task)| task.chars().take(TASK_CHARS).collect());
            let age_ms = now_ms.saturating_sub(group.last_ms);
            let helpers = u32::try_from(group.subagents.len()).unwrap_or(u32::MAX);
            Some((
                id.to_owned(),
                folder.to_owned(),
                branch,
                task,
                age_ms,
                helpers,
            ))
        })
        .collect();
    (rows, more, idle)
}
