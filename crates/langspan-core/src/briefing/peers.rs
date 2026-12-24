//! Which other sessions a briefing names: every one whose work touches the
//! asking session's files, then a few of the rest.

use std::collections::BTreeSet;

use crate::*;

/// The peers of a briefing and how many it leaves out.
pub(super) struct Peers {
    pub(super) named: Vec<PeerWork>,
    pub(super) omitted: u32,
}

/// One session's current work, read in place: a crowd of agents costs one
/// lookup per file each, and only those named are copied out.
struct Work<'a> {
    session: &'a Session,
    activity: Option<&'a SessionActivity>,
    /// It was active within the horizon and its activity says something.
    fresh: bool,
    editing: BTreeSet<&'a str>,
    recent: Vec<&'a TouchedPath>,
    intent: Option<&'a Intent>,
    targets: BTreeSet<&'a str>,
    looking: Vec<PresencePath>,
}

impl<'a> Work<'a> {
    fn of(
        state: &'a State,
        session: &'a Session,
        editing: BTreeSet<&'a str>,
        window_ms: u64,
        now_ms: u64,
    ) -> Self {
        let id = &session.session_id;
        let current = |at_ms: u64| now_ms.saturating_sub(at_ms) <= BRIEF_HORIZON_MS;
        let activity = (state.activity.get(id)).filter(|a| a.generation == state.generation);
        let recent: Vec<&TouchedPath> = activity
            .into_iter()
            .flat_map(|activity| &activity.touched)
            .filter(|touch| current(touch.at_ms))
            .collect();
        let running = activity.filter(|activity| !activity.ended);
        let targets = running
            .and_then(|activity| activity.prompt_targets.as_ref())
            .filter(|targets| current(targets.at_ms))
            .into_iter()
            .flat_map(|targets| targets.paths.iter().map(String::as_str))
            .collect();
        let edited =
            |path: &str| editing.contains(path) || recent.iter().any(|touch| touch.path == path);
        let looking = running
            .filter(|_| presence_setting(state, id).shown)
            .into_iter()
            .flat_map(|activity| &activity.looking)
            .filter(|looked| {
                now_ms.saturating_sub(looked.at_ms) <= window_ms && !edited(&looked.path)
            })
            .take(PRESENCE_PATHS)
            .map(|looked| PresencePath {
                path: looked.path.clone(),
                kind: looked.kind,
                age_s: now_ms.saturating_sub(looked.at_ms) / 1000,
            })
            .collect();
        Work {
            session,
            activity,
            fresh: activity.is_some_and(|activity| {
                (activity.summary.is_some() || !activity.touched.is_empty())
                    && current(activity.last_seen_ms())
            }),
            editing,
            recent,
            intent: (state.intents.get(id))
                .filter(|i| i.generation == state.generation && i.unexpired(now_ms)),
            targets,
            looking,
        }
    }

    fn ended(&self) -> bool {
        self.activity.is_some_and(|activity| activity.ended)
    }

    /// Whether there is anything to say of it.
    fn shows(&self, task_known: bool) -> bool {
        if self.ended() || task_known {
            return !self.editing.is_empty() || !self.recent.is_empty();
        }
        !self.editing.is_empty()
            || self.intent.is_some()
            || self.fresh
            || !self.targets.is_empty()
            || !self.looking.is_empty()
    }

    /// The files it edits, edited or declared that are in `mine`.
    fn overlap(&self, mine: &BTreeSet<String>) -> BTreeSet<&'a str> {
        let declared = self.intent.into_iter().flat_map(|intent| &intent.paths);
        (self.editing.iter().copied())
            .chain(self.recent.iter().map(|touch| touch.path.as_str()))
            .chain(declared.map(String::as_str))
            .filter(|path| mine.contains(*path))
            .collect()
    }
}

impl Work<'_> {
    /// What a briefing of `me` says of this session.
    fn named(
        self,
        state: &State,
        me: &Session,
        mine: &Work,
        overlap: BTreeSet<&str>,
        targeted: Vec<&str>,
        now_ms: u64,
    ) -> PeerWork {
        let owned = |paths: &mut dyn Iterator<Item = &str>| paths.map(str::to_owned).collect();
        let peer = self.session;
        let relation = super::relation(me, peer);
        let task_known = relation == Some(PeerRelation::Subagent);
        let git = state.workspace_git.get(&peer.workspace_id);
        // Every held file that is shared is named, beside a few others.
        let shared = (self.editing.iter()).filter(|path| overlap.contains(*path));
        let mut room = BRIEF_PATHS.saturating_sub(shared.count());
        let editing = self.editing.iter().copied().filter(|path| {
            overlap.contains(path) || {
                let fits = room > 0;
                room = room.saturating_sub(1);
                fits
            }
        });
        let editing: Vec<&str> = editing.collect();
        let same_task = super::same_task::same_task(
            (&mine.targets, &mine.editing),
            (&self.targets, &self.editing),
        );
        PeerWork {
            session_id: peer.session_id.clone(),
            workspace_id: peer.workspace_id.clone(),
            workspace_root: (state.workspaces.get(&peer.workspace_id))
                .map_or_else(String::new, |workspace| workspace.root.clone()),
            same_workspace: peer.workspace_id == me.workspace_id,
            branch_ref: git.and_then(|git| git.branch_ref.clone()),
            liveness: (state.session_liveness.get(&peer.session_id)).map(|l| l.status),
            ended: self.ended(),
            summary: (self.activity)
                .filter(|activity| self.fresh && !activity.ended && !task_known)
                .filter(|_| self.intent.is_none_or(|intent| intent.summary.is_empty()))
                .and_then(|activity| activity.summary.clone()),
            intent: (self.intent.filter(|_| !task_known)).map(|intent| intent.summary.clone()),
            editing: owned(&mut editing.into_iter()),
            recent: (self.recent.iter().take(BRIEF_PATHS))
                .map(|touch| RecentPath {
                    path: touch.path.clone(),
                    age_ms: now_ms.saturating_sub(touch.at_ms),
                })
                .collect(),
            overlap: owned(&mut overlap.into_iter()),
            target_overlap: owned(&mut targeted.into_iter()),
            more_shared: 0,
            same_task: same_task && !task_known && !self.ended(),
            relation,
            looking: self.looking,
            place_told: false,
            limited: self.activity.and_then(|activity| activity.limited.clone()),
        }
    }
}

/// Every session of the repository whose work touches a file `me` works on
/// or its prompt points at, then others until `max_peers` are named. The
/// first have no limit here: what a delivery has no room for is cut after
/// what was told is taken out (`super::fit`), so the next one carries it.
/// In a larger crowd than `max_peers`, news of the others is their number.
pub(super) fn peers(
    state: &State,
    me: &Session,
    max_peers: u32,
    changes_only: bool,
    now_ms: u64,
) -> Peers {
    let mut held = held_paths(state, now_ms);
    let window_ms = presence_setting(state, &me.session_id).window_ms;
    let git = |workspace: &str| state.workspace_git.get(workspace);
    let repository = git(&me.workspace_id).map(|git| git.repository_id.as_str());
    let my_claims = held.remove(me.session_id.as_str()).unwrap_or_default();
    let my_work = Work::of(state, me, my_claims, window_ms, now_ms);
    let mut mine = own_paths(state, me, now_ms);
    mine.extend(my_work.targets.iter().map(|path| (*path).to_owned()));
    let mut found = Vec::new();
    for peer in state.sessions.values() {
        let related = peer.workspace_id == me.workspace_id
            || repository.is_some()
                && git(&peer.workspace_id).map(|git| git.repository_id.as_str()) == repository;
        let exited = (state.session_liveness.get(&peer.session_id))
            .is_some_and(|liveness| liveness.status == LivenessStatus::Exited);
        if peer.session_id == me.session_id
            || peer.generation != state.generation
            || me.parent.as_deref() == Some(peer.session_id.as_str())
            || !related
            || exited
            || !state.workspaces.contains_key(&peer.workspace_id)
        {
            continue;
        }
        let editing = held.remove(peer.session_id.as_str()).unwrap_or_default();
        let work = Work::of(state, peer, editing, window_ms, now_ms);
        let task_known = super::relation(me, peer) == Some(PeerRelation::Subagent);
        if !work.shows(task_known) {
            continue;
        }
        let overlap = work.overlap(&mine);
        let targeted: Vec<&str> = (work.targets.iter().copied())
            .filter(|path| !task_known && mine.contains(*path) && !overlap.contains(path))
            .collect();
        let no_work = work.editing.is_empty()
            && work.recent.is_empty()
            && work.intent.is_none()
            && work.targets.is_empty();
        let says = work
            .activity
            .is_some_and(|a| work.fresh && a.summary.is_some());
        let rank = (
            overlap.is_empty() && targeted.is_empty(),
            work.editing.is_empty(),
            no_work,
            no_work && !says && !work.looking.is_empty(),
            u64::MAX - work.activity.map_or(0, SessionActivity::last_seen_ms),
            &peer.session_id,
        );
        found.push((rank, work, overlap, targeted));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let touching = found.partition_point(|((apart, ..), ..)| !apart);
    let total = found.len();
    let others = if changes_only && total > max_peers as usize {
        0
    } else {
        max_peers as usize
    };
    found.truncate(touching.max(others));
    Peers {
        omitted: u32::try_from(total - found.len()).unwrap_or(u32::MAX),
        named: (found.into_iter())
            .map(|(_, work, overlap, targeted)| {
                work.named(state, me, &my_work, overlap, targeted, now_ms)
            })
            .collect(),
    }
}
