use crate::{ids::is_own, ownership::journal, regions::line_keys::Lines};
use langspan_core::{LineRange, MAX_TRAIL_FACTS, TRAIL_FILES, TRAIL_RANGES, TrailFacts, TrailFile};
use std::{collections::BTreeSet, path::Path, time::Instant};

pub(crate) fn trail_facts(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    deadline: Instant,
) -> TrailFacts {
    let mut facts = TrailFacts::default();
    let (entries, complete) = journal::entries_until(state_dir, root, deadline);
    facts.partial = !complete;
    let entries: Vec<journal::Entry> = entries
        .into_iter()
        .filter(|entry| is_own(session_id, &entry.session_id))
        .collect();
    // Files by newest own write, newest first.
    let mut paths: Vec<(u64, &str)> = Vec::new();
    for entry in &entries {
        match paths.iter_mut().find(|(_, path)| *path == entry.path) {
            Some(found) => found.0 = found.0.max(entry.at_ms),
            None => paths.push((entry.at_ms, &entry.path)),
        }
    }
    paths.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    paths.truncate(MAX_TRAIL_FACTS);
    if paths.is_empty() {
        return facts;
    }
    let head = crate::git::output(
        root,
        &["rev-parse", "--verify", "-q", "HEAD"],
        deadline,
        256,
    )
    .ok()
    .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
    .filter(|head| !head.is_empty());
    for (index, (_, path)) in paths.iter().enumerate() {
        if Instant::now() >= deadline {
            facts.partial = true;
            break;
        }
        let own: Vec<&journal::Entry> = entries.iter().filter(|e| e.path == *path).collect();
        let lines = (index < TRAIL_FILES)
            .then(|| journal::read_file(root, path).flatten())
            .flatten()
            .map(|content| {
                let numbers: BTreeSet<usize> = journal::written_lines(&entries, path, &content)
                    .into_iter()
                    .filter(|line| is_own(session_id, &line.session_id))
                    .map(|line| line.line)
                    .collect();
                ranges(&numbers)
            })
            .unwrap_or_default();
        let more_lines = lines.len() > TRAIL_RANGES;
        facts.edited.push(TrailFile {
            path: (*path).to_owned(),
            lines: lines.into_iter().take(TRAIL_RANGES).collect(),
            more_lines,
        });
        let changed = journal::uncommitted_lines(root, path, head.as_deref(), deadline);
        if left_uncommitted(&own, changed.as_ref()) {
            facts.uncommitted.push((*path).to_owned());
        }
    }
    facts
}

/// Consecutive line numbers as one-based ranges.
pub(crate) fn ranges(numbers: &BTreeSet<usize>) -> Vec<LineRange> {
    let mut out: Vec<LineRange> = Vec::new();
    for &number in numbers {
        let Ok(line) = u32::try_from(number) else {
            break;
        };
        match out.last_mut() {
            Some(range) if range.end_line + 1 == line => range.end_line = line,
            _ => out.push(LineRange {
                start_line: line,
                end_line: line,
            }),
        }
    }
    out
}

/// Whether own writes may still be among `changed` (`None`: unknown, so yes).
fn left_uncommitted(own: &[&journal::Entry], changed: Option<&Lines>) -> bool {
    let Some(changed) = changed else {
        return true;
    };
    if changed.added.is_empty() && changed.removed.is_empty() {
        return false;
    }
    own.iter().any(|entry| match &entry.lines {
        None => true,
        Some(lines) => {
            lines.added.iter().any(|k| changed.added.contains(k))
                || lines.removed.iter().any(|k| changed.removed.contains(k))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_whose_deadline_passes_before_the_journal_is_read_sends_partial_facts() {
        let base = std::env::temp_dir().join(format!("ls-trail-deadline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (state, root) = (base.join("state"), base.join("root"));
        std::fs::create_dir_all(&root).unwrap();
        crate::fs::local::private_directory(&state).unwrap();
        for index in 0..200 {
            let path = format!("src/m{index}.rs");
            journal::write_for_test(&state, &root, &format!("op-{index}"), "a", &path);
        }
        journal::entry_reads();
        let facts = trail_facts(&state, &root, "a", Instant::now());
        let reads = journal::entry_reads();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(reads, 0, "no entry is read past the deadline");
        assert!(facts.partial);
        assert!(facts.edited.is_empty() && facts.uncommitted.is_empty());
    }
}
