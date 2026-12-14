use ratatui::{Terminal, backend::TestBackend, layout::Rect};

use super::{content, render};
use crate::tui::model::{App, Relation, Wait};

fn app(name: &str, layout: usize, selection: usize) -> App {
    let mut app = App::default();
    app.layout = layout;
    app.selection = selection;
    app.expanded = true;
    app.fixture = app
        .fixtures
        .iter()
        .position(|f| f.name == name)
        .expect("fixture exists");
    app
}

fn draw(app: &App, width: u16, rows: u16, body: Rect, wide: bool) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, rows)).expect("test terminal");
    terminal
        .draw(|frame| render(frame, body, app, wide))
        .expect("draw");
    let buffer = terminal.backend().buffer();
    (0..rows)
        .map(|y| {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_owned()
        })
        .collect()
}

fn overlay(app: &App) -> Vec<String> {
    draw(app, 80, 24, Rect::new(1, 8, 78, 15), false)
}

const BAD_80: [&str; 15] = [
    "     ╭ core/clock.rs ─────────────────────────────────────────────────────╮",
    "     │ Claude Code is editing core/clock.rs. Codex and Grok Build wait    │",
    "     │ until it finishes.                                                 │",
    "     │ Safety check · Low risk (auto-ships when checks pass)              │",
    "     │ ────────────────────────────────────────────────────────────────── │",
    "     │ session         ● Claude Code · ash                                │",
    "     │ waiting         ◐ Codex and Grok Build                             │",
    "     │ lease           core/clock.rs                                      │",
    "     │ handoff         none                                               │",
    "     │ door            TWO-WAY · local crate · 1 file                     │",
    "     │ receipt         oid 830a203                                        │",
    "     │ symbol          UnixMs                                             │",
    "     │ check           ✓ cargo fmt --check                                │",
    "     │ check           ✓ cargo test --lib                                 │",
    "     ╰────────────────────────────────────────────────────────────────────╯",
];

#[test]
fn overlay_matches_the_locked_frame() {
    let rows = overlay(&app("bad-day", 1, 0));
    assert_eq!(rows[8..23], BAD_80);
    assert!(rows[..8].iter().all(String::is_empty), "{rows:#?}");
}

#[test]
fn breaking_change_edge_explains_itself_and_shows_protocol_fields() {
    let rows = overlay(&app("bad-day", 1, 2));
    let text = rows.join("\n");
    assert!(rows[8].contains("╭ uses UnixMs "), "{text}");
    assert!(
        text.contains("Codex uses UnixMs, which Claude Code is changing."),
        "{text}"
    );
    for field in [
        "relation        uses UnixMs · ● Claude Code",
        "hops            1",
        "retry_after_ms  1200",
        "error           SEMANTIC_CONFLICT · -32005",
        "lease           none",
    ] {
        assert!(text.contains(field), "{field}\n{text}");
    }
}

#[test]
fn same_file_wait_is_not_called_a_breaking_change() {
    let text = overlay(&app("bad-day", 1, 1)).join("\n");
    assert!(
        text.contains("Grok Build is waiting for Claude Code to finish editing"),
        "{text}"
    );
    assert!(text.contains("relation        same file"), "{text}");
    assert!(!text.contains("SEMANTIC_CONFLICT"), "{text}");
}

#[test]
fn one_waiter_reads_in_the_singular() {
    let text = overlay(&app("bad-day", 1, 3)).join("\n");
    assert!(text.contains("Codex waits until it finishes."), "{text}");
    assert!(!text.contains("Codex wait until"), "{text}");
}

#[test]
fn scrolling_reaches_the_last_field() {
    let mut scrolled = app("bad-day", 1, 0);
    let before = overlay(&scrolled).join("\n");
    assert!(!before.contains("worktree"), "{before}");
    scrolled.detail_scroll = 4;
    let after = overlay(&scrolled);
    assert!(
        after[21].contains("file            core/clock.rs"),
        "{after:#?}"
    );
}

#[test]
fn wide_terminals_put_the_drawer_beside_the_list() {
    let body = Rect::new(1, 3, 118, 32);
    assert_eq!(content(body, &app("steady-swarm", 1, 0), true).width, 70);
    assert_eq!(content(body, &app("steady-swarm", 0, 0), true).width, 59);
    assert_eq!(content(body, &app("steady-swarm", 1, 0), false), body);
    let rows = draw(&app("steady-swarm", 1, 0), 120, 36, body, true);
    assert!(rows[3].starts_with(&format!("{}╭ core/clock.rs ", " ".repeat(71))));
    assert!(rows[4].contains("│ Claude Code is editing core/clock.rs."));
}

fn open(name: &str, id: usize) -> App {
    let mut app = app(name, 0, 0);
    app.show_hidden = true;
    app.selection = app
        .visible()
        .iter()
        .position(|&i| i == id)
        .expect("worker is listed");
    app
}

fn side(app: &App) -> String {
    draw(app, 240, 40, Rect::new(1, 1, 238, 38), true).join("\n")
}

#[test]
fn note_label_follows_the_worker_state() {
    let soaking = side(&open("steady-swarm", 5));
    assert!(
        soaking.contains("watching        0.59.3-next.20261213145851.830a203 until 15:23Z"),
        "{soaking}"
    );
    let approval = side(&open("bad-day", 4));
    assert!(
        approval.contains("needs your OK   approve promotion"),
        "{approval}"
    );
    for text in [&soaking, &approval] {
        assert!(!text.contains("failure"), "{text}");
    }
    let failed = side(&open("bad-day", 7));
    assert!(
        failed.contains("failure         Saved model changed when reopened"),
        "{failed}"
    );
}

#[test]
fn one_idle_stuck_minute_reads_honestly() {
    let mut idle = open("bad-day", 5);
    let burning = side(&idle);
    assert!(
        burning.contains("stuck for 18 minutes and is still using tokens."),
        "{burning}"
    );
    let worker = &mut idle.fixtures[idle.fixture].workers[5];
    worker.minutes_in_stage = 1;
    worker.tokens_per_min = 0;
    let text = side(&idle);
    assert!(text.contains("has been stuck for 1 minute."), "{text}");
    assert!(!text.contains("using tokens"), "{text}");
}

#[test]
fn drawer_keeps_the_whole_long_symbol() {
    let symbol = "WorkerChangeAdmissionDependencySnapshotReconciliationBuilderFactoryImpl";
    let mut long = open("bad-day", 1);
    long.fixtures[long.fixture].workers[1].wait = Some(Wait {
        owner: 0,
        relation: Relation::Uses(symbol),
    });
    let text = side(&long);
    assert!(
        text.contains(&format!("symbol          {symbol}")),
        "{text}"
    );
}

#[test]
fn closed_drawer_draws_nothing() {
    let mut closed = app("bad-day", 1, 0);
    closed.expanded = false;
    let body = Rect::new(1, 3, 118, 32);
    assert_eq!(content(body, &closed, true), body);
    assert!(
        draw(&closed, 120, 36, body, true)
            .iter()
            .all(String::is_empty)
    );
}
