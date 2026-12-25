//! Which other sessions a briefing names: every one whose work touches the
//! asking session's files, then a few of the rest.

use std::collections::{BTreeMap, BTreeSet};

use crate::*;

pub(super) struct Peers<'a> {
    pub(super) named: Vec<PeerWork>,
    pub(super) omitted: u32,
    /// Sessions of the repository with nothing current to show.
    pub(super) gone: Vec<&'a Session>,
    pub(super) at_work: Vec<&'a Session>,
}

fn is_current(at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(at_ms) <= BRIEF_HORIZON_MS
}

/// One session's current work, read in place.
struct Work<'a> {
    session: &'a Session,
    activity: Option<&'a SessionActivity>,
    fresh: bool,
    editing: BTreeSet<&'a str>,
    recent: Vec<&'a TouchedPath>,
    intent: Option<&'a Intent>,
    targets: BTreeSet<&'a str>,
}

impl<'a> Work<'a> {
    fn of(state: &'a State, session: &'a Session, editing: BTreeSet<&'a str>, now_ms: u64) -> Self {
        let id = &session.session_id;
        let current = |at_ms: u64| is_current(at_ms, now_ms);
        let activity = (state.activity_of(id)).filter(|a| a.generation == state.generation);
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
        }
    }

    fn ended(&self) -> bool {
        self.activity.is_some_and(|activity| activity.ended)
    }

    fn shows(&self, task_known: bool) -> bool {
        if self.ended() || task_known {
            return !self.editing.is_empty() || !self.recent.is_empty();
        }
        !self.editing.is_empty() || self.intent.is_some() || self.fresh || !self.targets.is_empty()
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
    fn named(
        self,
        state: &State,
        me: &Session,
        overlap: BTreeSet<&str>,
        targeted: Vec<&str>,
        now_ms: u64,
    ) -> PeerWork {
        let owned = |paths: &mut dyn Iterator<Item = &str>| paths.map(str::to_owned).collect();
        let peer = self.session;
        let relation = super::relation(me, peer);
        let task_known = relation == Some(PeerRelation::Subagent);
        let git = state.workspace_git.get(&peer.workspace_id);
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
                    elsewhere: false,
                })
                .collect(),
            overlap: owned(&mut overlap.into_iter()),
            target_overlap: owned(&mut targeted.into_iter()),
            more_shared: 0,
            relation,
            place_told: false,
        }
    }
}

/// Every session of the repository whose work touches a file `me` works on
/// or its prompt points at, then others until `max_peers` are named. The
/// first have no limit here: what a delivery has no room for is cut after
/// what was told is taken out (`super::fit`), so the next one carries it.
/// In a larger crowd than `max_peers`, news of the others is their number.
pub(super) fn peers<'a>(
    state: &'a State,
    me: &Session,
    max_peers: u32,
    changes_only: bool,
    now_ms: u64,
) -> Peers<'a> {
    let held = |id: &str| -> BTreeSet<&str> {
        let live = (state.leases.of_session(id)).filter(|lease| live_lease(state, lease, now_ms));
        live.flat_map(|lease| lease.paths.iter().map(String::as_str))
            .collect()
    };
    let git = |workspace: &str| state.workspace_git.get(workspace);
    let repository = git(&me.workspace_id).map(|git| git.repository_id.as_str());
    let my_work = Work::of(state, me, held(&me.session_id), now_ms);
    let mut mine = own_paths(state, me, now_ms);
    mine.extend(my_work.targets.iter().map(|path| (*path).to_owned()));
    let mut found = Vec::new();
    let (mut gone, mut at_work) = (Vec::new(), Vec::new());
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
            || !state.workspaces.contains_key(&peer.workspace_id)
        {
            continue;
        }
        let work = Work::of(state, peer, held(&peer.session_id), now_ms);
        let task_known = super::relation(me, peer) == Some(PeerRelation::Subagent);
        if exited || !work.shows(task_known) {
            if !task_known {
                gone.push(peer);
            }
            continue;
        }
        at_work.push(peer);
        let overlap = work.overlap(&mine);
        let targeted: Vec<&str> = (work.targets.iter().copied())
            .filter(|path| !task_known && mine.contains(*path) && !overlap.contains(path))
            .collect();
        let no_work = work.editing.is_empty()
            && work.recent.is_empty()
            && work.intent.is_none()
            && work.targets.is_empty();
        let rank = (
            overlap.is_empty() && targeted.is_empty(),
            work.editing.is_empty(),
            no_work,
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
        gone,
        at_work,
        omitted: u32::try_from(total - found.len()).unwrap_or(u32::MAX),
        named: (found.into_iter())
            .map(|(_, work, overlap, targeted)| work.named(state, me, overlap, targeted, now_ms))
            .collect(),
    }
}

/// What other sessions changed within `RECENT_WINDOW_MS` and no peer's line
/// says: of those at work, only this session's files. A delivered briefing names this session's files and counts the rest; a look at one
/// (`every`) names the newest of the others too.
pub(super) fn recent(
    state: &State,
    me: &Session,
    peers: &Peers<'_>,
    concerned: &Concern<'_>,
    every: bool,
    now_ms: u64,
) -> Option<RecentChanges> {
    let since = now_ms.saturating_sub(RECENT_WINDOW_MS);
    let mut files: BTreeMap<&str, (u64, bool)> = BTreeMap::new();
    let gone = peers.gone.iter().map(|session| (session, true));
    for (session, gone) in gone.chain(peers.at_work.iter().map(|session| (session, false))) {
        let elsewhere = session.workspace_id != me.workspace_id;
        let touched = (state.activity_of(&session.session_id))
            .filter(|activity| activity.generation == state.generation)
            .into_iter()
            .flat_map(|activity| &activity.touched)
            .filter(|touch| touch.at_ms >= since)
            .filter(|touch| gone || !is_current(touch.at_ms, now_ms))
            .filter(|touch| gone || concerned.contains(&touch.path));
        for touch in touched {
            let last = files.entry(&touch.path).or_default();
            *last = (*last).max((touch.at_ms, elsewhere));
        }
    }
    let total = files.len();
    let mut paths: Vec<(bool, RecentPath)> = (files.into_iter())
        .map(|(path, (at_ms, elsewhere))| {
            let path = RecentPath {
                path: path.to_owned(),
                age_ms: now_ms.saturating_sub(at_ms),
                elsewhere,
            };
            (!concerned.contains(&path.path), path)
        })
        .filter(|(other, _)| every || !other)
        .collect();
    paths.sort_by_key(|(other, path)| (*other, path.age_ms));
    paths.truncate(BRIEF_PATHS);
    (total > 0).then(|| RecentChanges {
        others: u32::try_from(total - paths.len()).unwrap_or(u32::MAX),
        paths: paths.into_iter().map(|(_, path)| path).collect(),
    })
}
