use crossterm::event::KeyCode;
use langspan_core::{Outcome, SemanticEdge, SemanticStatus};
use ratatui::{Terminal, backend::TestBackend};

use super::semantic_conflict;
use crate::tui::{
    App, State, fixtures,
    model::{Relation, Wait},
    shell::render,
};

const SIZES: [(u16, u16); 3] = [(80, 24), (120, 36), (160, 48)];
const SESSIONS: [&str; 4] = ["claude-code.a1", "codex.b2", "grok.c3", "antigravity.d4"];
const EDGE: &str = "uses UnixMs ──✗ [◐ Codex] cli/status.rs (paused · waiting)";
const BANNER: &str = "Breaking change prevented: Codex paused on cli/status.rs while Claude Code updates UnixMs in core";

fn screen(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(|frame| render(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_owned()
        })
        .collect()
}

fn banner(rows: &[String]) -> String {
    rows.iter()
        .filter_map(|row| row.trim_start().strip_prefix('▌'))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

fn swarm() -> App {
    swarm_with(|_| {})
}

fn swarm_with(edit: impl FnOnce(&mut Vec<crate::tui::model::Worker>)) -> App {
    let mut workers: Vec<_> = ["Claude Code", "Codex", "Grok Build", "Antigravity"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| {
            let mut worker = fixtures::worker(id, id % 3, State::Moving, 0, 1200 + id * 250);
            worker.name = name;
            worker.session = SESSIONS[id].into();
            worker
        })
        .collect();
    edit(&mut workers);
    App {
        fixtures: vec![fixtures::fixture("live", 18, 0, 0, workers)],
        fixture: 0,
        ..App::default()
    }
}

fn refusal(holder_scope: &str, requested_scope: &str, symbol: &str) -> Outcome {
    Outcome::SemanticConflict {
        semantic_status: Some(SemanticStatus::Warm),
        holder_session_id: "claude-code.a1".into(),
        symbol: symbol.into(),
        edge: SemanticEdge {
            relation: "uses".into(),
            symbol: symbol.into(),
            hops: 1,
        },
        requested_scope: requested_scope.into(),
        holder_scope: holder_scope.into(),
        retry_after_ms: 950,
        summary: String::new(),
    }
}

#[test]
fn live_semantic_conflict_draws_the_map_edge_banner_and_drawer_at_three_sizes() {
    let mut app = swarm();
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let summary = app.summary();
    assert_eq!((summary.active, summary.waiting, summary.total), (3, 1, 4));
    assert_eq!(summary.collisions_avoided_today, 1);
    app.layout = 1;
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        let text = rows.join("\n");
        assert!(rows[0].ends_with("2 Map ·1"), "{}", rows[0]);
        assert!(
            rows[1].contains("3 working · 1 waiting"),
            "{width}x{height} {}",
            rows[1]
        );
        assert!(text.contains(EDGE), "{width}x{height}\n{text}");
        assert!(text.contains("[● Claude Code] core/clock.rs"), "{text}");
        assert_eq!(banner(&rows), BANNER, "{width}x{height}\n{text}");
        let mut open = app.clone();
        open.selection = open
            .visible()
            .iter()
            .position(|&id| id == 1)
            .expect("codex");
        open.handle_key(KeyCode::Enter);
        let drawer = screen(&open, width, height).join("\n");
        for field in [
            "╭ uses UnixMs",
            "Codex uses UnixMs, which Claude Code",
            "relation        uses UnixMs · ● Claude Code",
            "hops            1",
            "retry_after_ms  950",
            "error           SEMANTIC_CONFLICT · -32005",
        ] {
            assert!(drawer.contains(field), "{width}x{height} {field}\n{drawer}");
        }
        open.handle_key(KeyCode::PageDown);
        open.handle_key(KeyCode::PageDown);
        let scrolled = screen(&open, width, height).join("\n");
        assert!(
            scrolled.contains("symbol          UnixMs"),
            "{width}x{height}\n{scrolled}"
        );
    }
    app.layout = 0;
    assert_eq!(banner(&screen(&app, 120, 36)), BANNER);
}

#[test]
fn unresolvable_semantic_conflict_leaves_the_map_unchanged() {
    for outcome in [
        refusal("core/other.rs", "cli/status.rs", "UnixMs"),
        refusal("core/clock.rs", "cli/missing.rs", "UnixMs"),
        refusal("core/clock.rs", "cli/status.rs", "Clock"),
        refusal("core/clock.rs", "core/clock.rs", "UnixMs"),
        Outcome::Holders {
            holders: Vec::new(),
        },
    ] {
        let mut app = swarm();
        let before = app.data().clone();
        assert!(
            !semantic_conflict(&mut app, SESSIONS[1], &outcome),
            "{outcome:?}"
        );
        assert_eq!(app.data(), &before);
        app.layout = 1;
        let rows = screen(&app, 80, 24);
        assert_eq!(banner(&rows), "", "{}", rows.join("\n"));
        assert!(!rows.join("\n").contains("──✗"));
    }
}

#[test]
fn semantic_conflict_resolves_both_endpoints_by_session() {
    let mut app = swarm();
    app.fixtures[0].workers[2].file = "cli/status.rs";
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[2],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let workers = &app.data().workers;
    assert_eq!(workers[1].wait, None);
    assert_eq!(workers[1].state, State::Moving);
    assert_eq!(workers[2].state, State::Waiting);
    assert!(
        app.data()
            .notice
            .as_deref()
            .is_some_and(|text| text.starts_with("Breaking change prevented: Grok Build paused")),
        "{:?}",
        app.data().notice
    );
    for (requester, holder) in [(SESSIONS[3], SESSIONS[0]), (SESSIONS[1], "claude-code.z9")] {
        let mut app = swarm();
        let mut outcome = refusal("core/clock.rs", "cli/status.rs", "UnixMs");
        if let Outcome::SemanticConflict {
            holder_session_id, ..
        } = &mut outcome
        {
            *holder_session_id = holder.into();
        }
        let before = app.data().clone();
        assert!(
            !semantic_conflict(&mut app, requester, &outcome),
            "{requester} {holder}"
        );
        assert_eq!(app.data(), &before);
    }
}

#[test]
fn semantic_conflict_keeps_the_header_rate_equal_to_the_worker_sum() {
    let mut app = swarm();
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let data = app.data();
    let sum: usize = data.workers.iter().map(|w| w.tokens_per_min).sum();
    assert_eq!((data.tokens_per_min, sum), (4850, 4850));
    app.layout = 1;
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        assert!(rows[1].contains("4.8k"), "{width}x{height} {}", rows[1]);
        assert!(!rows[1].contains("6.3k"), "{width}x{height} {}", rows[1]);
    }
}

#[test]
fn semantic_conflict_never_hides_a_worker_already_waiting_on_the_requester() {
    let mut app = swarm_with(|workers| {
        let grok = &mut workers[2];
        grok.file = "cli/status.rs";
        grok.state = State::Waiting;
        grok.tokens_per_min = 0;
        grok.wait = Some(Wait {
            owner: 1,
            relation: Relation::SameFile,
        });
    });
    let before = app.data().clone();
    assert!(!semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs"),
    ));
    let data = app.data();
    let order = data.map_order();
    for (id, worker) in data.workers.iter().enumerate() {
        assert!(
            order.contains(&id),
            "{} missing from {order:?}",
            worker.name
        );
    }
    assert_eq!(data, &before);
    app.layout = 1;
    let rows = screen(&app, 80, 24);
    let text = rows.join("\n");
    assert!(text.contains("same file ──✗ [◐ Grok Build]"), "{text}");
    assert!(!text.contains("──✗ [◐ Codex]"), "{text}");
    assert_eq!(banner(&rows), "", "{text}");
    let mut open = app.clone();
    open.selection = open
        .visible()
        .iter()
        .position(|&id| id == 2)
        .expect("grok selectable");
    open.handle_key(KeyCode::Enter);
    let drawer = screen(&open, 80, 24).join("\n");
    assert!(
        drawer.contains("Grok Build is waiting for Codex"),
        "{drawer}"
    );
    assert!(drawer.contains("relation        same file"), "{drawer}");
}

#[test]
fn semantic_conflict_keeps_a_pending_approval_in_needs_you() {
    let mut app = swarm();
    app.fixtures[0].workers[1].state = State::Hold;
    app.fixtures[0].summary.active -= 1;
    app.fixtures[0].summary.needs_human += 1;
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let summary = app.summary();
    assert_eq!(
        (summary.active, summary.waiting, summary.needs_human),
        (3, 0, 1)
    );
    assert_eq!(app.data().workers[1].state, State::Hold);
    assert!(app.data().workers[1].wait.is_some());
    app.layout = 1;
    let rows = screen(&app, 80, 24);
    assert!(!rows[1].contains("All clear"), "{}", rows[1]);
    assert!(
        rows.join("\n").contains("uses UnixMs ──✗"),
        "{}",
        rows.join("\n")
    );
}
