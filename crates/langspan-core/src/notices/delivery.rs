use std::collections::{BTreeMap, BTreeSet};

use crate::*;

/// Names the index was asked about, each with the asked files that mention it.
pub type Mentioned = BTreeMap<String, BTreeSet<String>>;

/// One in-flight signature, as remembered once told to a session: a change
/// of signature is a new key, so it is told again.
pub(crate) fn inflight_key(item: &InflightSymbol) -> String {
    fingerprint(&format!(
        "{}\n{}\n{}\n{}\n{}",
        item.workspace_id, item.path, item.kind, item.name, item.signature
    ))
}

/// The events of a briefing delivering the in-flight lines `keys` to
/// `session_id`, none when there is none: their delivery, and the telling of
/// the interface notices of this generation whose every change those lines
/// show by its new name and signature. Such a line tells what the notice
/// tells, so the hold does not tell it again (issue #917). Notices told
/// before are left out; at most `BRIEF_INTERFACE_NOTICES`.
pub fn in_flight_delivered(state: &State, session_id: &SessionId, keys: Vec<String>) -> Vec<Event> {
    if keys.is_empty() {
        return Vec::new();
    }
    let shown = |notice: &InterfaceNotice, change: &crate::InterfaceChange| {
        change.after.as_ref().is_some_and(|after| {
            keys.contains(&inflight_key(&InflightSymbol {
                workspace_id: notice.workspace_id.clone(),
                path: notice.path.clone(),
                name: change
                    .after_name
                    .clone()
                    .unwrap_or_else(|| change.name.clone()),
                kind: change.kind.clone(),
                signature: after.clone(),
                mentioned_in: Vec::new(),
                renamed_from: None,
            }))
        })
    };
    let notice_ids: Vec<String> = state
        .interface_notices
        .values()
        .flatten()
        .filter(|notice| {
            notice.generation == state.generation
                && !notice.changes.is_empty()
                && notice.changes.iter().all(|change| shown(notice, change))
                && !told_notices(state, session_id.as_str())
                    .any(|told| told.notice_id == notice.notice_id)
        })
        .map(|notice| notice.notice_id.clone())
        .take(BRIEF_INTERFACE_NOTICES)
        .collect();
    let mut events = vec![Event::InflightDelivered {
        session_id: session_id.as_str().to_owned(),
        keys,
    }];
    if !notice_ids.is_empty() {
        events.push(Event::InterfaceNoticesTold {
            session_id: session_id.as_str().to_owned(),
            notice_ids,
            via: NoticeVia::Briefing,
        });
    }
    events
}

pub(crate) fn validate_notice(notice: &InterfaceNotice) -> Result<(), CoreError> {
    validate_request_id(&notice.notice_id)?;
    validate_relative_path(&notice.path)?;
    if notice.changes.is_empty() || notice.changes.len() > NOTICE_CHANGES {
        return Err(error(
            "invalid_notice",
            "An interface notice names 1 to 16 changes",
        ));
    }
    for change in &notice.changes {
        change
            .before_arity
            .iter()
            .chain(&change.after_arity)
            .try_for_each(validate_arity)?;
        let texts = [
            Some(&change.name),
            change.before.as_ref(),
            change.after.as_ref(),
            change.after_name.as_ref(),
        ];
        validate_rename_record(notice, change)?;
        let counts = match (change.before_count, change.after_count) {
            (Some(before), Some(after)) => Some((before, after)),
            (None, None) => None,
            _ => Some((0, 0)),
        };
        let renamed = change.change == "renamed";
        let moved = change.evidence.as_deref() == Some(FILE_MOVED);
        let named = match &change.after_name {
            Some(to) => {
                renamed && !to.is_empty() && to.len() <= 128 && ((*to == change.name) == moved)
            }
            None => !renamed,
        };
        let shaped = named
            && match (change.change.as_str(), counts) {
                ("removed" | "signature_changed", None) => true,
                ("renamed", None) => change.before.is_some() && change.after.is_some(),
                ("added", None) => {
                    change.before.is_none()
                        && change.after.is_some()
                        && change.before_arity.is_none()
                        && change.after_arity.is_none()
                }
                ("definition_added", Some((before, after))) => {
                    before >= 1
                        && before < after
                        && after <= MAX_DEFINITION_COUNT
                        && change.before.is_none()
                        && change.after.is_some()
                }
                ("definition_removed", Some((before, after))) => {
                    after >= 1
                        && after < before
                        && before <= MAX_DEFINITION_COUNT
                        && change.before.is_some()
                        && change.after.is_none()
                }
                _ => false,
            };
        if change.name.is_empty()
            || change.name.len() > 128
            || !shaped
            || change.kind.len() > 16
            || texts
                .into_iter()
                .flatten()
                .any(|text| text.len() > 256 || text.chars().any(char::is_control))
        {
            return Err(error(
                "invalid_notice",
                "An interface change has a name, a kind, `added`, `removed`, `signature_changed`, `renamed` with a different `after_name` of at most 128 bytes, or `definition_added` or `definition_removed` with both counts, and single-line signatures of at most 256 bytes",
            ));
        }
    }
    Ok(())
}

/// The session to correlate an observed interface change on `path` with:
/// a unique live admission holder when the scan beats the post-tool hook,
/// otherwise the last session that reported editing `path`.
pub(crate) fn interface_change_author(
    state: &State,
    workspace_id: &WorkspaceId,
    path: &str,
    now_ms: u64,
) -> Option<String> {
    let mut holders = state
        .leases
        .values()
        .filter(|lease| {
            live_lease(state, lease, now_ms)
                && lease.workspace_id == workspace_id.as_str()
                && lease.paths.iter().any(|held| held == path)
        })
        .map(|lease| lease.session_id.as_str());
    if let Some(first) = holders.next()
        && holders.all(|other| other == first)
    {
        return Some(first.to_owned());
    }
    last_peer_edit(state, &SessionId::default(), workspace_id, path, 0)
        .map(|(session, _)| session.to_owned())
}

/// The interface notices other sessions caused in `me`'s workspace and in
/// the other worktrees of its repository, within the briefing horizon, in the
/// order they are held.
fn notices_for<'a>(
    state: &'a State,
    me: &'a Session,
    now_ms: u64,
) -> impl Iterator<Item = &'a InterfaceNotice> {
    let own = state.interface_notices.get(&me.workspace_id);
    let others = state
        .interface_notices
        .iter()
        .filter(|(workspace_id, _)| {
            **workspace_id != me.workspace_id
                && related_workspace(state, &me.workspace_id, workspace_id)
        })
        .map(|(_, notices)| notices);
    own.into_iter()
        .chain(others)
        .flatten()
        .filter(move |notice| {
            notice.generation == state.generation
                && now_ms.saturating_sub(notice.at_ms) <= BRIEF_HORIZON_MS
                && notice.by_session.as_deref() != Some(me.session_id.as_str())
        })
}

/// The names other sessions changed that may be used in `files`, for the
/// index to look up there: not one changed only in the one file asked about.
pub fn names_changed_for<'a>(
    state: &State,
    session_id: &str,
    files: impl Iterator<Item = &'a String> + Clone,
    now_ms: u64,
) -> BTreeSet<String> {
    let Ok(me) = current_session(state, session_id) else {
        return BTreeSet::new();
    };
    notices_for(state, me, now_ms)
        .filter(|notice| files.clone().any(|file| *file != notice.path))
        .flat_map(|notice| &notice.changes)
        .map(|change| change.name.clone())
        .collect()
}

/// The interface notices that touch `concerned` (the files `me` works on or
/// has read), by what the index finds each name `mentioned` in: each
/// notice's ID and what a briefing shows of it. One rule for the briefing
/// and for the hold (issue #214). A notice that changed one of the `called`
/// names touches all of `concerned` (issue #917).
pub(crate) fn interface_impacts<'a>(
    state: &'a State,
    me: &'a Session,
    concerned: &'a BTreeSet<String>,
    mentioned: &'a Mentioned,
    called: &'a [String],
    now_ms: u64,
) -> impl Iterator<Item = (String, InterfaceImpact)> + 'a {
    notices_for(state, me, now_ms).filter_map(move |notice| {
        let names = || notice.changes.iter().map(|change| &change.name);
        let affected: BTreeSet<&String> = if names().any(|name| called.contains(name)) {
            concerned.iter().collect()
        } else {
            names()
                .filter_map(|name| mentioned.get(name))
                .flatten()
                .filter(|path| **path != notice.path && concerned.contains(*path))
                .collect()
        };
        (!affected.is_empty()).then(|| {
            (
                notice.notice_id.clone(),
                InterfaceImpact {
                    path: notice.path.clone(),
                    by_session: notice.by_session.clone(),
                    changes: notice.changes.clone(),
                    affected: affected.into_iter().take(BRIEF_PATHS).cloned().collect(),
                    age_ms: now_ms.saturating_sub(notice.at_ms),
                },
            )
        })
    })
}

/// The interface notices told to `session_id` in this generation (issue
/// #214), newest first.
pub(crate) fn told_notices<'a>(
    state: &'a State,
    session_id: &str,
) -> impl Iterator<Item = &'a ToldNotice> {
    state
        .activity
        .get(session_id)
        .filter(|activity| activity.generation == state.generation)
        .into_iter()
        .flat_map(|activity| &activity.notices_told)
}

/// Whether `session_id` was told interface notice `notice_id` in this
/// generation: by a briefing, a hold, or a write's alert.
pub(crate) fn told_of(state: &State, session_id: &str, notice_id: &str) -> bool {
    told_notices(state, session_id).any(|told| told.notice_id == notice_id)
        || state
            .activity
            .get(session_id)
            .filter(|activity| activity.generation == state.generation)
            .is_some_and(|activity| activity.alerted.iter().any(|id| id == notice_id))
}

/// The interface hold (issue #881): a host's write to a file that mentions a
/// name another session changed, or whose text calls that name (both in
/// `called`, issue #917), from a session not yet told of that change, is refused, and
/// the refusal tells it. So no such write is admitted before its session was
/// told; the retry is admitted.
pub(crate) fn interface_hold(
    state: &State,
    me: &Session,
    paths: &[String],
    called: Option<&[String]>,
    now_ms: u64,
) -> Option<Decision> {
    let called = called?;
    let written: BTreeSet<String> = paths.iter().cloned().collect();
    let (notice_ids, changes): (Vec<String>, Vec<InterfaceImpact>) =
        interface_impacts(state, me, &written, &Mentioned::new(), called, now_ms)
            .filter(|(id, _)| !told_of(state, &me.session_id, id))
            .take(BRIEF_INTERFACE_NOTICES)
            .unzip();
    (!changes.is_empty()).then(|| Decision {
        events: vec![Event::InterfaceNoticesTold {
            session_id: me.session_id.clone(),
            notice_ids,
            via: NoticeVia::Admission,
        }],
        outcome: Outcome::InterfaceHeld { changes },
    })
}

pub(super) fn validate_told(notice_ids: &[String]) -> Result<(), CoreError> {
    if notice_ids.is_empty() || notice_ids.len() > BRIEF_INTERFACE_NOTICES {
        return Err(error(
            "invalid_told",
            "A delivery tells 1 to 4 interface notices",
        ));
    }
    notice_ids.iter().try_for_each(|id| validate_request_id(id))
}
