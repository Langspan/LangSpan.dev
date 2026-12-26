use std::collections::{BTreeMap, BTreeSet};

use crate::*;

pub type Mentioned = BTreeMap<String, BTreeSet<String>>;
pub const MENTIONED_FILES: usize = BRIEF_PATHS + 1;

pub(crate) fn inflight_key(item: &InflightSymbol) -> String {
    fingerprint(&format!(
        "{}\n{}\n{}\n{}\n{}",
        item.workspace_id, item.path, item.kind, item.name, item.signature
    ))
}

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
            !notice.changes.is_empty()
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
            names: BTreeSet::new(),
            via: NoticeVia::Briefing,
        });
    }
    events
}

pub(crate) fn validate_notice(notice: &InterfaceNotice) -> Result<(), CoreError> {
    validate_request_id(&notice.notice_id)?;
    validate_relative_path(&notice.path)?;
    if notice.changes.is_empty() {
        return Err(error(
            "invalid_notice",
            "An interface notice names at least one change",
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

pub(crate) fn interface_change_author(
    state: &State,
    workspace_id: &WorkspaceId,
    path: &str,
    now_ms: u64,
) -> Option<String> {
    let mut holders = state
        .leases
        .on_path(workspace_id.as_str(), path)
        .filter(|lease| live_and_given_since_the_start(state, lease, now_ms))
        .map(|lease| lease.session_id.as_str());
    if let Some(first) = holders.next()
        && holders.all(|other| other == first)
    {
        return Some(first.to_owned());
    }
    last_peer_edit(state, &SessionId::default(), workspace_id, path, 0)
        .map(|(session, _)| session.to_owned())
}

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
            now_ms.saturating_sub(notice.at_ms) <= BRIEF_HORIZON_MS
                && notice.by_session.as_deref() != Some(me.session_id.as_str())
        })
}

pub fn names_changed_for(
    state: &State,
    session_id: &str,
    files: &Concern<'_>,
    now_ms: u64,
) -> BTreeSet<String> {
    let Ok(me) = current_session(state, session_id) else {
        return BTreeSet::new();
    };
    notices_for(state, me, now_ms)
        .filter(|notice| files.paths().any(|file| *file != notice.path))
        .flat_map(|notice| &notice.changes)
        .map(|change| change.name.clone())
        .collect()
}

const SHOWN_BYTES: usize = 2048;

fn names_function(task: &str, name: &str) -> bool {
    let word = |c: char| c == '_' || c.is_alphanumeric();
    let distinctive = name.chars().count() >= 4 && !name.chars().skip(1).all(char::is_lowercase);
    task.match_indices(name).any(|(at, _)| {
        let (before, rest) = task.split_at(at);
        let (_, after) = rest.split_at(name.len());
        !before.ends_with(word)
            && !after.starts_with(word)
            && (distinctive
                || after.starts_with('(')
                || before.ends_with('`') && after.starts_with('`'))
    })
}

fn task_rename(
    state: &State,
    me: &Session,
    notice: &InterfaceNotice,
    change: &InterfaceChange,
    now_ms: u64,
) -> bool {
    let id = &me.session_id;
    let summary = || state.activity.get(id).and_then(|a| a.summary.as_deref());
    change
        .after_name
        .as_ref()
        .is_some_and(|to| *to != change.name)
        && matches!(change.kind.as_str(), "function" | "method")
        && (me.parent.is_none() || me.parent != notice.by_session)
        && !told_notices(state, id).any(|t| t.tells(notice, change))
        && live_session(state, id)
        && current_task(state, id, summary(), now_ms)
            .is_some_and(|task| names_function(task, &change.name))
}

pub(crate) fn interface_impacts<'a>(
    state: &'a State,
    me: &'a Session,
    (concerned, mentioned, called): (&'a Concern<'a>, &'a Mentioned, &'a [String]),
    holds: bool,
    now_ms: u64,
) -> impl Iterator<Item = (String, BTreeSet<String>, InterfaceImpact)> + 'a {
    let called: BTreeSet<&String> = called.iter().collect();
    let told: Vec<&ToldNotice> = told_notices(state, &me.session_id)
        .filter(|told| holds || told.via == NoticeVia::Admission)
        .collect();
    notices_for(state, me, now_ms).filter_map(move |notice| {
        let mut affected: BTreeSet<&String> = BTreeSet::new();
        let mut used = Vec::new();
        for change in &notice.changes {
            if told.iter().any(|told| told.tells(notice, change)) {
                continue;
            }
            let files = mentioned.get(&change.name).into_iter().flatten();
            let files: Vec<&String> = files
                .filter(|path| **path != notice.path && concerned.contains(path))
                .collect();
            if called.contains(&change.name) {
                affected.extend(concerned.paths());
            } else if files.is_empty() && (holds || !task_rename(state, me, notice, change, now_ms))
            {
                continue;
            }
            affected.extend(files);
            used.push(change);
        }
        if used.is_empty() {
            return None;
        }
        let mut bytes = 0;
        let shown: Vec<InterfaceChange> = (used.iter())
            .take_while(|change| {
                let first = bytes == 0;
                bytes += shown_bytes(change);
                first || bytes <= SHOWN_BYTES
            })
            .map(|change| (*change).clone())
            .collect();
        let impact = InterfaceImpact {
            path: notice.path.clone(),
            by_session: notice.by_session.clone(),
            more: u32::try_from(notice.changes.len() - shown.len()).unwrap_or(u32::MAX),
            changes: shown,
            affected: affected.into_iter().take(BRIEF_PATHS).cloned().collect(),
            age_ms: now_ms.saturating_sub(notice.at_ms),
        };
        let names = used.iter().map(|change| change.name.clone()).collect();
        Some((notice.notice_id.clone(), names, impact))
    })
}

fn shown_bytes(change: &InterfaceChange) -> usize {
    let texts = [&change.before, &change.after, &change.after_name];
    let texts = texts.into_iter().chain([&change.before_path]).flatten();
    128 + change.name.len() + texts.map(String::len).sum::<usize>()
}

impl ToldNotice {
    pub(super) fn tells(&self, notice: &InterfaceNotice, change: &InterfaceChange) -> bool {
        self.notice_id == notice.notice_id
            && (self.names.is_empty() || self.names.contains(&change.name))
    }
}

pub(crate) fn untold(
    state: &State,
    session_id: &str,
    notice_ids: &[String],
    names: &BTreeSet<String>,
) -> Vec<String> {
    let known = |id: &String| {
        told_notices(state, session_id).any(|told| {
            told.notice_id == *id
                && (told.names.is_empty() || !names.is_empty() && names.is_subset(&told.names))
        })
    };
    (notice_ids.iter().filter(|id| !known(id)).cloned()).collect()
}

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

pub(crate) fn interface_hold(
    state: &State,
    me: &Session,
    paths: &[String],
    called: Option<&[String]>,
    now_ms: u64,
) -> Option<Decision> {
    let called = called?;
    let written = Concern::from(paths.iter().cloned().collect::<BTreeSet<_>>());
    let nowhere = Mentioned::new();
    let (mut notice_ids, mut names, mut changes) = (Vec::new(), BTreeSet::new(), Vec::new());
    for (id, told, impact) in
        interface_impacts(state, me, (&written, &nowhere, called), true, now_ms)
            .take(BRIEF_INTERFACE_NOTICES)
    {
        notice_ids.push(id);
        names.extend(told);
        changes.push(impact);
    }
    (!changes.is_empty()).then(|| Decision {
        events: vec![Event::InterfaceNoticesTold {
            session_id: me.session_id.clone(),
            notice_ids,
            names,
            via: NoticeVia::Admission,
        }],
        outcome: Outcome::InterfaceHeld { changes },
    })
}

pub(crate) fn told_by_briefing(
    state: &State,
    session_id: &str,
    ids: &[String],
    names: &BTreeSet<String>,
) -> Option<Event> {
    let newly_told = untold(state, session_id, ids, names);
    (!newly_told.is_empty()).then(|| Event::InterfaceNoticesTold {
        session_id: session_id.to_owned(),
        notice_ids: newly_told,
        names: names.clone(),
        via: NoticeVia::Briefing,
    })
}
