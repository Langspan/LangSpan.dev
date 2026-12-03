//! The command palette: every section, action and row, found by typing a
//! few of its letters in order.

use crossterm::event::KeyCode;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Section(usize),
    /// A row of a section, by its key.
    Row(usize, String),
    /// The same as pressing this key in the list.
    Key(KeyCode),
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) label: String,
    /// Where it is or the key that does it, shown on the right.
    pub(super) hint: String,
    pub(super) action: Action,
}

/// How well `query` matches `label`, and which characters matched: every
/// query character must appear in order. Matches at the start of a word and
/// runs of matches score higher; a shorter label wins a tie.
pub(super) fn score(query: &str, label: &str) -> Option<(i64, Vec<usize>)> {
    let mut hits = Vec::new();
    let mut total = 0i64;
    let mut wanted = query.chars().flat_map(char::to_lowercase).peekable();
    let mut previous: Option<char> = None;
    let mut last_hit: Option<usize> = None;
    for (i, c) in label.chars().enumerate() {
        let Some(want) = wanted.peek() else { break };
        if c.to_lowercase().eq(std::iter::once(*want)) {
            let start = previous.is_none_or(|p| !p.is_alphanumeric());
            total += 1
                + if start { 8 } else { 0 }
                + if last_hit.is_some_and(|h| h + 1 == i) {
                    5
                } else {
                    0
                };
            hits.push(i);
            last_hit = Some(i);
            wanted.next();
        }
        previous = Some(c);
    }
    if wanted.peek().is_some() {
        return None;
    }
    let length = i64::try_from(label.chars().count()).unwrap_or(i64::MAX);
    Some((total * 100 - length, hits))
}

/// The entries matching `query`, best first; all of them, in order, when it is empty.
pub(super) fn find<'a>(entries: &'a [Entry], query: &str) -> Vec<(&'a Entry, Vec<usize>)> {
    if query.trim().is_empty() {
        return entries.iter().map(|e| (e, Vec::new())).collect();
    }
    let mut found: Vec<(i64, usize, &Entry, Vec<usize>)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| score(query.trim(), &e.label).map(|(s, hits)| (s, i, e, hits)))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.into_iter().map(|(_, _, e, hits)| (e, hits)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(label: &str) -> Entry {
        Entry {
            label: label.into(),
            hint: String::new(),
            action: Action::Key(KeyCode::Null),
        }
    }

    #[test]
    fn letters_in_order_find_and_rank_entries() {
        assert!(score("qu", "Go to Queue").is_some());
        assert!(score("uq", "Go to Queue").is_none());
        let entries = [
            entry("Go to Queue"),
            entry("Quit"),
            entry("src/queue.rs held by codex"),
        ];
        let labels: Vec<&str> = find(&entries, "qu")
            .iter()
            .map(|(e, _)| e.label.as_str())
            .collect();
        assert_eq!(labels.first(), Some(&"Quit"));
        assert_eq!(labels.len(), 3);
        assert_eq!(find(&entries, "").len(), 3);
        assert_eq!(score("gq", "Go to Queue").map(|(_, h)| h), Some(vec![0, 6]));
    }
}
