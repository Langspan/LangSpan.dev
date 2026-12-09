use crate::ownership::journal::{Entry, written_lines};
use crate::regions::line_diff::joined;
use langspan_core::{LINE_HORIZON_MS, LineRange, MAX_WRITTEN, WrittenLines};
use std::collections::BTreeMap;

/// Lines of `base` that `changed` (`None`: any) removes/replaces and another
/// session's journaled write added within `LINE_HORIZON_MS` of `now_ms`,
/// newest writer first. A writer with unknown lines is named empty if any
/// line changes.
pub(crate) fn overwritten(
    entries: &[Entry],
    session_id: &str,
    path: &str,
    base: &[u8],
    changed: Option<&[LineRange]>,
    now_ms: u64,
) -> Vec<WrittenLines> {
    let recent: Vec<Entry> = entries
        .iter()
        .filter(|e| {
            e.path == path
                && e.session_id != session_id
                && now_ms.saturating_sub(e.at_ms) <= LINE_HORIZON_MS
        })
        .cloned()
        .collect();
    let lines: Vec<&[u8]> = base.split_inclusive(|&b| b == b'\n').collect();
    let changes = |line: usize| {
        changed.is_none_or(|ranges| {
            ranges
                .iter()
                .any(|r| r.start_line as usize <= line && line <= r.end_line as usize)
        })
    };
    let mut found: BTreeMap<String, (Vec<LineRange>, u64)> = BTreeMap::new();
    for written in written_lines(&recent, path, base) {
        let trivial = written
            .line
            .checked_sub(1)
            .and_then(|i| lines.get(i))
            .is_none_or(|line| line.iter().filter(|b| b.is_ascii_alphanumeric()).count() < 3);
        if !changes(written.line) || trivial {
            continue;
        }
        let number = u32::try_from(written.line).unwrap_or(u32::MAX);
        let slot = found.entry(written.session_id).or_default();
        slot.0.push(LineRange {
            start_line: number,
            end_line: number,
        });
        slot.1 = slot.1.max(written.at_ms);
    }
    if (1..=lines.len()).any(changes) {
        for entry in recent.iter().filter(|e| e.lines.is_none()) {
            let slot = found.entry(entry.session_id.clone()).or_default();
            slot.1 = slot.1.max(entry.at_ms);
        }
    }
    let mut out: Vec<WrittenLines> = found
        .into_iter()
        .map(|(session_id, (ranges, at))| WrittenLines {
            path: path.to_owned(),
            session_id,
            lines: joined(ranges),
            age_ms: now_ms.saturating_sub(at),
        })
        .collect();
    out.sort_by_key(|entry| entry.age_ms);
    out.truncate(MAX_WRITTEN);
    out
}
