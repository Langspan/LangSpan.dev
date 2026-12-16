use crate::ids::sha256;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Line keys kept per side of one write; a write that changes more is
/// recorded with its lines unknown.
pub(crate) const MAX_KEYS: usize = 8192;

/// The key of one line, terminator included, so that a last line that gains
/// a newline is a changed line.
pub(crate) fn line_key(line: &[u8]) -> String {
    let mut hex = sha256::hex(&sha256::digest(line));
    hex.truncate(16);
    hex
}

/// The keys of a file's lines, in order.
pub(crate) fn line_keys(content: &[u8]) -> Vec<String> {
    content
        .split_inclusive(|byte| *byte == b'\n')
        .map(line_key)
        .collect()
}

/// The lines one write added and removed, by key, counted as multisets: a
/// line moved within the file is neither.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Lines {
    pub(crate) added: Vec<String>,
    pub(crate) removed: Vec<String>,
}

/// The lines `after` has that `before` does not, and the reverse.
pub(crate) fn diff_lines(before: &[u8], after: &[u8]) -> Option<Lines> {
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for line in before.split_inclusive(|byte| *byte == b'\n') {
        *counts.entry(line_key(line)).or_default() -= 1;
    }
    for line in after.split_inclusive(|byte| *byte == b'\n') {
        *counts.entry(line_key(line)).or_default() += 1;
    }
    let mut lines = Lines {
        added: Vec::new(),
        removed: Vec::new(),
    };
    for (key, count) in counts {
        let side = if count > 0 {
            &mut lines.added
        } else {
            &mut lines.removed
        };
        side.extend(std::iter::repeat_n(key, count.unsigned_abs() as usize));
    }
    (lines.added.len() <= MAX_KEYS && lines.removed.len() <= MAX_KEYS).then_some(lines)
}

pub(crate) fn journal_delta(
    before: &[u8],
    after: &[u8],
    edit: Option<&super::Edit>,
) -> (Option<Lines>, bool) {
    let Some(super::Edit::Replace(replacements)) = edit else {
        return (diff_lines(before, after), false);
    };
    let Some(expected) = std::str::from_utf8(before)
        .ok()
        .and_then(|text| super::replaced(text, replacements))
    else {
        return (diff_lines(before, after), false);
    };
    let has_bare_lf = |bytes: &[u8]| {
        bytes
            .split_inclusive(|byte| *byte == b'\n')
            .any(|line| line.ends_with(b"\n") && !line.ends_with(b"\r\n"))
    };
    let expected = if expected.as_bytes() != after
        && has_bare_lf(expected.as_bytes())
        && !has_bare_lf(before)
        && !has_bare_lf(after)
    {
        expected.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        expected
    };
    if expected.as_bytes() == after {
        return (diff_lines(before, after), false);
    }
    let includes = |seen: &[String], wanted: &[String]| {
        let mut seen = seen.iter();
        wanted.iter().all(|key| seen.any(|actual| actual == key))
    };
    let observed = diff_lines(before, after);
    if let Some(seen) = &observed
        && let Some(intended) = diff_lines(before, expected.as_bytes())
        && includes(&seen.added, &intended.added)
        && includes(&seen.removed, &intended.removed)
    {
        return (Some(intended), true);
    }
    (observed, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::{Edit, Replacement};

    #[test]
    fn crlf_replay_attributes_only_the_replacement_in_a_combined_delta() {
        let edit = Edit::Replace(vec![Replacement {
            old: "first".into(),
            new: "a\nb".into(),
            replace_all: false,
        }]);
        let before = b"first\r\nsecond\r\n";
        assert_eq!(
            journal_delta(before, b"a\r\nb\r\npeer\r\n", Some(&edit)),
            (diff_lines(before, b"a\r\nb\r\nsecond\r\n"), true)
        );
    }

    #[test]
    fn an_overlapping_replacement_needs_every_observed_copy() {
        let edit = Edit::Replace(vec![Replacement {
            old: "one".into(),
            new: "two".into(),
            replace_all: true,
        }]);
        assert_eq!(
            journal_delta(b"one\none\n", b"two\npeer\n", Some(&edit)),
            (diff_lines(b"one\none\n", b"two\npeer\n"), false)
        );
    }
}
