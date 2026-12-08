//! Byte budget and selection for grouped in-flight notices (issue #952, ADR 0008).

use crate::{INFLIGHT_BYTES, INFLIGHT_LINES, INFLIGHT_MENTIONS, InflightNotice};
use std::collections::BTreeSet;

/// What a symbol's in-flight line costs of `INFLIGHT_BYTES`: at least what
/// an adapter renders for it, quoting included, and never more than the
/// whole share, so the first line always fits.
pub fn inflight_cost(notice: &InflightNotice) -> usize {
    let quoted = |text: &str| text.len() + text.matches(['"', '\\']).count() + 4;
    let raw = [
        &notice.path,
        &notice.worktree,
        &notice.name,
        &notice.kind,
        &notice.signature,
    ]
    .into_iter()
    .map(|text| quoted(text))
    .sum::<usize>()
        + notice.session.as_deref().map_or(0, quoted)
        + notice
            .renamed_from
            .as_deref()
            .map_or(0, |from| quoted(from) + 16)
        + notice
            .mentioned_in
            .iter()
            .map(|path| quoted(path))
            .sum::<usize>();
    (200 + raw).min(INFLIGHT_BYTES)
}

/// Select the leading owed in-flight notices that fit `INFLIGHT_LINES` and
/// `INFLIGHT_BYTES` once notices from the same worktree are grouped into one
/// rendered line (issue #952).
pub(crate) fn select_inflight(
    owed: &[(String, InflightNotice)],
    quiet: bool,
) -> (Vec<String>, Vec<InflightNotice>) {
    let mut keys = Vec::new();
    let mut notices = Vec::new();
    if !quiet {
        return (keys, notices);
    }
    for (key, notice) in owed {
        if notices.len() == INFLIGHT_LINES {
            break;
        }
        notices.push(notice.clone());
        if inflight_notices_cost(&notices) > INFLIGHT_BYTES {
            notices.pop();
            break;
        }
        keys.push(key.clone());
    }
    (keys, notices)
}

/// Byte cost of `notices` against `INFLIGHT_BYTES` once notices from the same
/// worktree are grouped into one line (issue #952).
pub(crate) fn inflight_notices_cost(notices: &[InflightNotice]) -> usize {
    let mut groups: Vec<(&str, Vec<&InflightNotice>)> = Vec::new();
    for notice in notices {
        if let Some((_, group)) = groups.iter_mut().find(|(wt, _)| *wt == notice.worktree) {
            group.push(notice);
        } else {
            groups.push((&notice.worktree, vec![notice]));
        }
    }
    groups
        .into_iter()
        .map(|(_, group)| inflight_group_cost(&group))
        .sum()
}

fn inflight_group_cost(group: &[&InflightNotice]) -> usize {
    match group {
        [] => 0,
        [single] => inflight_cost(single),
        many => {
            let quoted = |text: &str| text.len() + text.matches(['"', '\\']).count() + 4;
            let worktree = many.first().map_or(0, |n| quoted(&n.worktree));
            let session = many
                .iter()
                .filter_map(|n| n.session.as_deref())
                .map(quoted)
                .max()
                .unwrap_or(0);
            let mentioned: usize = many
                .iter()
                .flat_map(|n| n.mentioned_in.iter().map(String::as_str))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .take(INFLIGHT_MENTIONS)
                .map(quoted)
                .sum();
            let items: usize = many
                .iter()
                .map(|n| {
                    quoted(&n.kind)
                        + quoted(&n.name)
                        + quoted(&n.path)
                        + quoted(&n.signature)
                        + n.renamed_from
                            .as_deref()
                            .map_or(0, |from| quoted(from) + 16)
                })
                .sum();
            (200 + worktree + session + mentioned + items).min(INFLIGHT_BYTES)
        }
    }
}
