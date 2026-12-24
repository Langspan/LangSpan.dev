use std::collections::BTreeSet;

use crate::*;

pub(crate) fn known_versions<'a>(state: &'a State, session_id: &str) -> &'a [KnownVersion] {
    state
        .activity
        .get(session_id)
        .map(|activity| activity.known.as_slice())
        .unwrap_or(&[])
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

/// Whether the session wrote a file since its last tool batch or stop.
pub(crate) fn wrote_since_boundary(state: &State, session_id: &str) -> bool {
    state
        .activity
        .get(session_id)
        .is_some_and(|activity| activity.wrote_since_boundary)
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
/// and every file it wrote in this generation (the newest `MAX_TOUCHED`),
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

/// Files session `me` works on or has read: what a changed interface could
/// break for it.
pub(crate) fn concerned_paths(state: &State, me: &Session, now_ms: u64) -> BTreeSet<String> {
    let mut concerned = own_paths(state, me, now_ms);
    concerned.extend(
        known_versions(state, &me.session_id)
            .iter()
            .map(|version| version.path.clone()),
    );
    concerned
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
        .or_insert_with(|| SessionActivity {
            session_id: session_id.to_owned(),
            generation,
            edits_observed_unadmitted: Some(0),
            ..SessionActivity::default()
        });
    if activity.generation != generation {
        let mut known = take_all(&mut activity.known);
        for version in &mut known {
            version.at_ms = 0;
        }
        *activity = SessionActivity {
            session_id: session_id.to_owned(),
            generation,
            edits_observed_unadmitted: Some(0),
            known,
            ..SessionActivity::default()
        };
    }
    activity.ended = false;
    activity
}

/// A session's presence setting: its own, or the default.
pub(crate) fn presence_setting(state: &State, session_id: &str) -> PresenceSetting {
    state.presence.get(session_id).copied().unwrap_or_default()
}

/// Record that a session looked at `paths`: newest first, one entry per path.
pub(crate) fn look(
    activity: &mut SessionActivity,
    kind: PresenceKind,
    paths: &[String],
    at_ms: u64,
) {
    for path in paths.iter().rev() {
        activity.looking.retain(|looked| looked.path != *path);
        activity.looking.insert(
            0,
            LookedPath {
                path: path.clone(),
                kind,
                at_ms,
            },
        );
    }
    activity.looking.truncate(MAX_LOOKING);
}

pub(crate) fn apply_session_limited(
    state: &mut State,
    session_id: &String,
    kind: &LimitKind,
    resets_at_ms: &Option<u64>,
    at_ms: &u64,
    generation: &u64,
) -> Result<(), CoreError> {
    current_session(state, session_id)?;
    if *generation != state.generation {
        return Err(error(
            "invalid_event",
            "A limit record must belong to the current daemon generation",
        ));
    }
    let activity = activity_mut(state, session_id);
    activity.limited = Some(Limited {
        kind: *kind,
        resets_at_ms: *resets_at_ms,
        at_ms: *at_ms,
    });
    activity.last_ms = activity.last_ms.max(*at_ms);
    Ok(())
}
