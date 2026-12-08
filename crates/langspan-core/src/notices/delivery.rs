use std::collections::BTreeSet;

use crate::*;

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
    if notice.changes.is_empty()
        || notice.changes.len() > NOTICE_CHANGES
        || notice.dependents.len() > NOTICE_DEPENDENTS
        || notice.elsewhere.len() > NOTICE_DEPENDENTS
    {
        return Err(error(
            "invalid_notice",
            "An interface notice names 1 to 16 changes and at most 32 dependent files in its own worktree and 32 in others",
        ));
    }
    for path in notice
        .dependents
        .iter()
        .chain(notice.elsewhere.iter().map(|file| &file.path))
    {
        validate_relative_path(path)?;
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
        // Only a rename has a new name, other than the old one, and both
        // signatures. A count change names its counts, in the direction it
        // says, and carries the signatures that came or went; nothing else
        // has counts.
        // A definition moved with its file keeps its name (roadmap D7).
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
                // A new export: its signature, and no parameter counts.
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

/// The interface notices of `me`'s workspace, in the order they are held, that touch
/// `concerned` (the files `me` works on or has read), within the briefing
/// horizon and not of `me`'s own making: each notice's ID and what a
/// briefing shows of it. One rule for the briefing and for between-step
/// delivery (issue #214). A notice that changed one of the `called` names
/// touches all of `concerned`, listed or not (issue #917).
pub(crate) fn interface_impacts<'a>(
    state: &'a State,
    me: &'a Session,
    concerned: &'a BTreeSet<String>,
    called: &'a [String],
    now_ms: u64,
) -> impl Iterator<Item = (String, InterfaceImpact)> + 'a {
    // A change made in another worktree of the repository reaches this
    // session through the files of its worktree that the notice lists as
    // `elsewhere`, so it is told once it reads or edits one, before it
    // writes a caller (issue #881).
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
        .filter_map(move |notice| {
            let here: Vec<&String> = if notice.workspace_id == me.workspace_id {
                notice.dependents.iter().collect()
            } else {
                notice
                    .elsewhere
                    .iter()
                    .filter(|file| file.workspace_id == me.workspace_id)
                    .map(|file| &file.path)
                    .collect()
            };
            let mut affected: Vec<String> = here
                .into_iter()
                .filter(|path| concerned.contains(*path))
                .take(BRIEF_PATHS)
                .cloned()
                .collect();
            // A write calling a changed name depends on it before any scan
            // has listed its file.
            if affected.is_empty() && notice.changes.iter().any(|c| called.contains(&c.name)) {
                affected = concerned.iter().take(BRIEF_PATHS).cloned().collect();
            }
            (!affected.is_empty()).then(|| {
                (
                    notice.notice_id.clone(),
                    InterfaceImpact {
                        path: notice.path.clone(),
                        by_session: notice.by_session.clone(),
                        changes: notice.changes.clone(),
                        affected,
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
/// generation: by a briefing, between steps, a hold, or a write's alert.
pub(crate) fn told_of(state: &State, session_id: &str, notice_id: &str) -> bool {
    told_notices(state, session_id).any(|told| told.notice_id == notice_id)
        || state
            .activity
            .get(session_id)
            .filter(|activity| activity.generation == state.generation)
            .is_some_and(|activity| activity.alerted.iter().any(|id| id == notice_id))
}

/// The interface hold (issue #881): a host's write to a file that mentions a
/// name another session changed, or whose text calls that name (`called`,
/// issue #917), from a session not yet told of that change, is refused, and
/// the refusal tells it. So no such write is admitted before its session was
/// told; the retry is admitted.
pub(crate) fn interface_hold(
    state: &State,
    me: &Session,
    paths: &[String],
    called: &[String],
    now_ms: u64,
) -> Option<Decision> {
    let written: BTreeSet<String> = paths.iter().cloned().collect();
    let (notice_ids, changes): (Vec<String>, Vec<InterfaceImpact>) =
        interface_impacts(state, me, &written, called, now_ms)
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
