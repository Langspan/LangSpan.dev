//! The queue of collided work (roadmap B19), derived from the log in
//! process: every time and event is supplied, so nothing here needs a daemon.
use langspan_core::{
    COLLISION_EXPIRY_MS, COLLISIONS_OPEN, ClockAnchor, CollisionKind, CollisionQuery,
    CollisionState, Event, RecordedEvent, RefusalKind, SettledOutcome, collisions,
};

/// Wall time of the daemon clock's zero.
const WALL_ZERO: u64 = 1_800_000_000_000;

struct Log {
    events: Vec<RecordedEvent>,
}

impl Log {
    fn new() -> Self {
        Self { events: Vec::new() }
    }
    fn push(&mut self, event: Event) {
        let seq = self.events.len() as u64 * 10 + 10;
        self.events.push(RecordedEvent { seq, event });
    }
    fn refused(
        &mut self,
        session: &str,
        peer: Option<&str>,
        kind: RefusalKind,
        path: &str,
        at: u64,
    ) {
        self.push(Event::WriteRefused {
            session_id: session.into(),
            workspace_id: "work".into(),
            kind,
            paths: vec![path.into()],
            peer_session_id: peer.map(Into::into),
            input_digest: None,
            at_ms: at,
            renamed: Vec::new(),
            generation: 1,
        });
    }
    fn settled(&mut self, session: &str, kind: RefusalKind, path: &str, outcome: SettledOutcome) {
        self.push(Event::RefusalSettled {
            session_id: session.into(),
            workspace_id: "work".into(),
            kind,
            paths: vec![path.into()],
            refused_at_ms: 0,
            outcome,
            ms_to_next_admitted: None,
            at_ms: 0,
            generation: 1,
        });
    }
    fn list(&self, now_ms: u64, open_only: bool) -> langspan_core::CollisionList {
        let anchors = [ClockAnchor {
            generation: 1,
            clock_ms: 0,
            wall_ms: WALL_ZERO,
        }];
        collisions(&CollisionQuery {
            events: &self.events,
            anchors: &anchors,
            now_ms,
            open_only,
        })
    }
}

#[test]
fn an_unread_lines_refusal_opens_an_item_naming_both_sessions() {
    let mut log = Log::new();
    log.refused(
        "claude",
        Some("codex"),
        RefusalKind::UnreadLines,
        "src/config.rs",
        1_000,
    );
    let list = log.list(WALL_ZERO + 2_000, true);
    assert_eq!(list.items.len(), 1);
    let item = &list.items[0];
    assert_eq!(item.id, "c-10");
    assert_eq!(item.kind, CollisionKind::UnreadLines);
    assert_eq!(item.state, CollisionState::Open);
    assert_eq!(item.paths, ["src/config.rs"]);
    assert_eq!(item.sessions, ["claude", "codex"]);
    assert_eq!(item.at_ms, WALL_ZERO + 1_000);
}

#[test]
fn the_refused_sessions_admitted_retry_resolves_it() {
    let mut log = Log::new();
    log.refused(
        "claude",
        Some("codex"),
        RefusalKind::UnreadLines,
        "a.rs",
        1_000,
    );
    log.settled(
        "claude",
        RefusalKind::UnreadLines,
        "a.rs",
        SettledOutcome::RetriedAdmitted,
    );
    let now = WALL_ZERO + 5_000;
    assert!(log.list(now, true).items.is_empty());
    let all = log.list(now, false);
    assert_eq!(all.items[0].state, CollisionState::Resolved);
}

#[test]
fn moving_on_or_stopping_leaves_it_open() {
    let mut log = Log::new();
    log.refused("claude", None, RefusalKind::Conflict, "a.rs", 1_000);
    log.settled(
        "claude",
        RefusalKind::Conflict,
        "a.rs",
        SettledOutcome::MovedOn,
    );
    log.refused("codex", None, RefusalKind::StaleBase, "b.rs", 2_000);
    log.settled(
        "codex",
        RefusalKind::StaleBase,
        "b.rs",
        SettledOutcome::Stopped,
    );
    let list = log.list(WALL_ZERO + 5_000, true);
    assert_eq!(list.items.len(), 2);
    assert_eq!(list.items[0].kind, CollisionKind::Stale, "newest first");
}

#[test]
fn a_repeat_of_an_open_refusal_is_one_item_and_a_refusal_after_resolution_is_a_new_one() {
    let mut log = Log::new();
    log.refused("claude", None, RefusalKind::Conflict, "a.rs", 1_000);
    log.refused("claude", None, RefusalKind::Conflict, "a.rs", 3_000);
    let now = WALL_ZERO + 5_000;
    let list = log.list(now, true);
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].at_ms, WALL_ZERO + 3_000);
    log.settled(
        "claude",
        RefusalKind::Conflict,
        "a.rs",
        SettledOutcome::RetriedAdmitted,
    );
    log.refused("claude", None, RefusalKind::Conflict, "a.rs", 4_000);
    let all = log.list(now, false);
    assert_eq!(all.items.len(), 2);
    assert_eq!(all.items[0].state, CollisionState::Open);
    assert_eq!(all.items[1].state, CollisionState::Resolved);
}

#[test]
fn an_item_expires_after_a_day_unresolved() {
    let mut log = Log::new();
    log.refused("claude", None, RefusalKind::CommitHeld, "a.rs", 1_000);
    let before = log.list(WALL_ZERO + 1_000 + COLLISION_EXPIRY_MS - 1, true);
    assert_eq!(before.items.len(), 1);
    let after = log.list(WALL_ZERO + 1_000 + COLLISION_EXPIRY_MS, false);
    assert_eq!(after.items[0].state, CollisionState::Expired);
    assert_eq!(after.items[0].kind, CollisionKind::Commit);
    assert!(
        log.list(WALL_ZERO + 1_000 + COLLISION_EXPIRY_MS, true)
            .items
            .is_empty()
    );
}

#[test]
fn at_most_twenty_open_items_are_listed_and_the_rest_counted() {
    let mut log = Log::new();
    for number in 0..(COLLISIONS_OPEN + 3) {
        log.refused(
            "claude",
            None,
            RefusalKind::Conflict,
            &format!("f{number}.rs"),
            number as u64,
        );
    }
    let list = log.list(WALL_ZERO + 1_000, true);
    assert_eq!(list.items.len(), COLLISIONS_OPEN);
    assert_eq!(list.omitted_open, 3);
}

#[test]
fn a_refusal_of_a_generation_with_no_anchor_is_counted_not_listed() {
    let mut log = Log::new();
    log.push(Event::WriteRefused {
        session_id: "claude".into(),
        workspace_id: "work".into(),
        kind: RefusalKind::Conflict,
        paths: vec!["a.rs".into()],
        peer_session_id: None,
        input_digest: None,
        renamed: Vec::new(),
        at_ms: 5,
        generation: 9,
    });
    let list = log.list(WALL_ZERO, true);
    assert!(list.items.is_empty());
    assert_eq!(list.undated, 1);
}
