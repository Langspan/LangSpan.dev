//! `langspan collisions` as people read it (roadmap B19): one line per item.
//! Paths and session IDs are repository and peer text, so they are quoted
//! and cut like the rest of the CLI's output.

use langspan_core::{Collision, CollisionKind, CollisionList, CollisionState};

use crate::text::{clean, truncate};

/// How many paths one line names before it counts the rest.
const PATHS_SHOWN: usize = 3;

fn kind(kind: CollisionKind) -> &'static str {
    match kind {
        CollisionKind::Conflict => "conflict",
        CollisionKind::Stale => "stale",
        CollisionKind::UnreadLines => "unread_lines",
        CollisionKind::Commit => "commit",
        CollisionKind::Landing => "landing",
    }
}

fn state(state: CollisionState) -> &'static str {
    match state {
        CollisionState::Open => "open",
        CollisionState::Resolved => "resolved",
        CollisionState::Expired => "expired",
    }
}

fn age(ms: u64) -> String {
    match ms / 1000 {
        seconds @ 0..=89 => format!("{seconds}s ago"),
        seconds @ 90..=5399 => format!("{}m ago", seconds / 60),
        seconds @ 5400..=129_599 => format!("{}h ago", seconds / 3600),
        seconds => format!("{}d ago", seconds / 86_400),
    }
}

fn line(item: &Collision, now_ms: u64) -> String {
    let mut paths: Vec<String> = item
        .paths
        .iter()
        .take(PATHS_SHOWN)
        .map(|path| truncate(&clean(path, 120), 120))
        .collect();
    if item.paths.len() > PATHS_SHOWN {
        paths.push(format!("and {} more", item.paths.len() - PATHS_SHOWN));
    }
    let mut sessions: Vec<String> = item
        .sessions
        .iter()
        .map(|session| clean(session, 64))
        .collect();
    if sessions.is_empty() {
        // A landing from the owner's terminal names no session.
        sessions.push("terminal".into());
    }
    let closed = match item.state {
        CollisionState::Open => String::new(),
        closed => format!("  ({})", state(closed)),
    };
    format!(
        "{}  {}  {}  {}  {}{}",
        clean(&item.id, 24),
        kind(item.kind),
        paths.join(", "),
        sessions.join(" vs "),
        age(now_ms.saturating_sub(item.at_ms)),
        closed
    )
}

/// The list as lines, open items first, with what it left out.
pub(crate) fn text(list: &CollisionList, now_ms: u64) -> String {
    let mut out = String::new();
    if list.items.is_empty() {
        out.push_str("No collisions to reconcile.\n");
    }
    for item in &list.items {
        out.push_str(&line(item, now_ms));
        out.push('\n');
    }
    if list.omitted_open > 0 {
        out.push_str(&format!(
            "{} more open items are not shown.\n",
            list.omitted_open
        ));
    }
    if list.undated > 0 {
        out.push_str(&format!(
            "{} refusals from before the last restart have no time and are not listed.\n",
            list.undated
        ));
    }
    out
}

/// The lines a recap adds for its open items: a count, then the list. None
/// when there is nothing to reconcile.
pub(crate) fn recap_lines(list: &CollisionList) -> Vec<String> {
    if list.items.is_empty() {
        return Vec::new();
    }
    let open = list.items.len() + list.omitted_open as usize;
    let shown = text(list, crate::store::wall_now_ms());
    let mut lines = vec![format!("Open collisions to reconcile: {open}.")];
    lines.extend(shown.lines().map(str::to_owned));
    lines
}

/// The list on stdout, aged against the wall clock now.
pub(crate) fn print(list: &CollisionList) {
    print!("{}", text(list, crate::store::wall_now_ms()));
}

/// What a resolution did: the item as it now stands.
pub(crate) fn print_resolved(item: &Collision) {
    let id = clean(&item.id, 24);
    match (item.state, &item.resolved_by) {
        (CollisionState::Resolved, Some(session)) => {
            println!("Collision {id} resolved by {}.", clean(session, 64));
        }
        (CollisionState::Resolved, None) => println!("Collision {id} resolved."),
        (closed, _) => println!(
            "Collision {id} is already {}; nothing recorded.",
            state(closed)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(paths: &[&str], state: CollisionState) -> Collision {
        Collision {
            id: "c-41".into(),
            kind: CollisionKind::UnreadLines,
            workspace_id: "demo".into(),
            paths: paths.iter().map(|p| (*p).into()).collect(),
            sessions: vec!["codex.a".into(), "claude-code.b".into()],
            at_ms: 1_000,
            state,
            resolved_by: None,
        }
    }

    #[test]
    fn an_open_item_is_one_line_naming_both_sessions() {
        let list = CollisionList {
            items: vec![item(&["src/config.rs"], CollisionState::Open)],
            ..CollisionList::default()
        };
        assert_eq!(
            text(&list, 181_000),
            "c-41  unread_lines  src/config.rs  codex.a vs claude-code.b  3m ago\n"
        );
    }

    #[test]
    fn a_recap_adds_a_count_and_one_line_per_item_or_nothing() {
        assert!(recap_lines(&CollisionList::default()).is_empty());
        let list = CollisionList {
            items: vec![item(&["a"], CollisionState::Open)],
            omitted_open: 2,
            ..CollisionList::default()
        };
        let lines = recap_lines(&list);
        // The count covers the item shown and the two left out.
        assert!(lines[0].ends_with(": 3."), "{lines:?}");
        assert!(lines[1].starts_with("c-41  "), "{lines:?}");
        assert_eq!(lines.len(), 3, "the count, the item and the omitted note");
    }

    #[test]
    fn many_paths_are_counted_and_closed_items_say_so() {
        let list = CollisionList {
            items: vec![item(&["a", "b", "c", "d", "e"], CollisionState::Resolved)],
            omitted_open: 2,
            undated: 1,
        };
        let shown = text(&list, 1_000);
        assert!(
            shown.contains("a, b, c, and 2 more  codex.a vs claude-code.b  0s ago  (resolved)")
        );
        assert!(shown.contains("2 more open items are not shown."));
        assert!(shown.contains("1 refusals from before"));
    }

    #[test]
    fn nothing_open_says_so() {
        assert_eq!(
            text(&CollisionList::default(), 0),
            "No collisions to reconcile.\n"
        );
    }
}
