use std::collections::BTreeSet;

use crate::state::Shared;
use crate::*;

pub(crate) fn known_version<'a>(
    state: &'a State,
    session_id: &str,
    path: &str,
) -> Option<&'a KnownVersion> {
    state.activity.get(session_id)?.known.get(path)
}

/// The other session in `workspace_id` that most recently reported a
/// successful edit of `path` after `after_ms`, with the time it did.
pub(crate) fn last_peer_edit<'a>(
    state: &'a State,
    session_id: &SessionId,
    workspace_id: &WorkspaceId,
    path: &str,
    after_ms: u64,
) -> Option<(&'a str, u64)> {
    state
        .activity
        .values()
        .filter(|activity| {
            activity.session_id != session_id.as_str()
                && activity.generation == state.generation
                && state
                    .sessions
                    .get(&activity.session_id)
                    .is_some_and(|peer| peer.workspace_id == workspace_id.as_str())
        })
        .filter_map(|activity| {
            activity
                .touched
                .iter()
                .find(|touch| touch.path == path && touch.at_ms >= after_ms)
                .map(|touch| (activity.session_id.as_str(), touch.at_ms))
        })
        .max_by_key(|(id, at)| (*at, smallest_id_first(id)))
}

pub(crate) fn editing_paths(state: &State, id: &str, now_ms: u64) -> Vec<String> {
    state
        .leases
        .values()
        .filter(|lease| lease.session_id == id && live_lease(state, lease, now_ms))
        .flat_map(|lease| lease.paths.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// What session `id` works on: the paths its live leases hold, the files it
/// touched within the briefing horizon (with their ages), and those with the
/// paths of its declared intent.
pub(crate) fn work_paths(
    state: &State,
    id: &str,
    now_ms: u64,
) -> (Vec<String>, Vec<RecentPath>, BTreeSet<String>) {
    let editing = editing_paths(state, id, now_ms);
    let recent: Vec<RecentPath> = state
        .activity
        .get(id)
        .filter(|activity| activity.generation == state.generation)
        .map(|activity| {
            activity
                .touched
                .iter()
                .filter(|touch| now_ms.saturating_sub(touch.at_ms) <= BRIEF_HORIZON_MS)
                .map(|touch| RecentPath {
                    path: touch.path.clone(),
                    age_ms: now_ms.saturating_sub(touch.at_ms),
                    elsewhere: false,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut all: BTreeSet<String> = editing.iter().cloned().collect();
    all.extend(recent.iter().map(|recent| recent.path.clone()));
    if let Some(intent) = state
        .intents
        .get(id)
        .filter(|intent| intent.generation == state.generation && intent.unexpired(now_ms))
    {
        all.extend(intent.paths.iter().cloned());
    }
    (editing, recent, all)
}

/// What session `me` works on, seen from its own side: its `work_paths`
/// and every file it wrote in this generation
/// however long ago. In a shared checkout those writes stay uncommitted in
/// its tree, so a peer's later edit of one is news to it (issue #686); a
/// peer is still shown only what it did within the horizon.
pub(crate) fn own_paths(state: &State, me: &Session, now_ms: u64) -> BTreeSet<String> {
    let (_, _, mut own) = work_paths(state, &me.session_id, now_ms);
    own.extend(
        state
            .activity
            .get(&me.session_id)
            .filter(|activity| activity.generation == state.generation)
            .into_iter()
            .flat_map(|activity| activity.touched.iter().map(|touch| touch.path.clone())),
    );
    own
}

/// The files a session works on or has read: a changed interface could break them.
#[derive(Debug, Default)]
pub struct Concern<'a> {
    pub(crate) own: BTreeSet<String>,
    pub(crate) read: Option<&'a KnownVersions>,
}

impl Concern<'_> {
    pub fn contains(&self, path: &str) -> bool {
        self.own.contains(path) || self.read.is_some_and(|read| read.get(path).is_some())
    }

    /// Every path once, in order.
    pub fn paths(&self) -> impl Iterator<Item = &String> {
        let read = self.read.into_iter().flat_map(KnownVersions::iter);
        let mut read = read.map(|version| &version.path).peekable();
        let mut own = self.own.iter().peekable();
        core::iter::from_fn(move || {
            let next = own.peek().into_iter().chain(read.peek()).min().copied()?;
            own.next_if_eq(&next);
            read.next_if_eq(&next);
            Some(next)
        })
    }
}

impl From<BTreeSet<String>> for Concern<'_> {
    fn from(own: BTreeSet<String>) -> Self {
        Self { own, read: None }
    }
}

pub(crate) fn concern<'a>(state: &'a State, me: &Session, now_ms: u64) -> Concern<'a> {
    Concern {
        own: own_paths(state, me, now_ms),
        read: (state.activity.get(&me.session_id)).map(|activity| &activity.known),
    }
}

pub(crate) fn kept_prompt<'a>(
    activity: Option<&'a SessionActivity>,
    summary: &'a String,
    digests: &'a Vec<String>,
) -> Result<(&'a String, &'a Vec<String>), CoreError> {
    if let Some(kept) = activity
        && let (true, Some(task)) = (summary.is_empty(), &kept.summary)
    {
        return Ok((task, &kept.line_digests));
    }
    validate_prompt_summary(summary)?;
    Ok((summary, digests))
}

pub(crate) fn validate_prompt_summary(summary: &str) -> Result<(), CoreError> {
    if summary.is_empty()
        || summary.len() > MAX_PROMPT_SUMMARY_BYTES
        || summary.chars().any(char::is_control)
    {
        return Err(error(
            "invalid_summary",
            &format!(
                "A prompt summary is one line of 1 to {MAX_PROMPT_SUMMARY_BYTES} UTF-8 bytes without control characters"
            ),
        ));
    }
    Ok(())
}

pub(crate) fn activity_mut<'a>(state: &'a mut State, session_id: &str) -> &'a mut SessionActivity {
    let generation = state.generation;
    let activity = state
        .activity
        .entry(session_id.to_owned())
        .or_insert_with(|| {
            Shared::from(SessionActivity {
                session_id: session_id.to_owned(),
                generation,
                edits_observed_unadmitted: Some(0),
                ..SessionActivity::default()
            })
        });
    if activity.generation != generation {
        let mut known = take_all(&mut activity.known);
        known.of_an_earlier_generation();
        *activity = Shared::from(SessionActivity {
            session_id: session_id.to_owned(),
            generation,
            edits_observed_unadmitted: Some(0),
            known,
            forgot: activity.forgot,
            ..SessionActivity::default()
        });
    }
    activity.ended = false;
    activity
}
