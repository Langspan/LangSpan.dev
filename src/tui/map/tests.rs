use ratatui::{Terminal, backend::TestBackend, layout::Rect, style::Modifier};

use super::{height, render};
use crate::tui::model::{App, Relation, Wait};

const LONG_SYMBOL: &str = "WorkerChangeAdmissionDependencySnapshotReconciliationBuilderFactoryImpl";

fn app(name: &str) -> App {
    let mut app = App::default();
    app.layout = 1;
    app.fixture = app
        .fixtures
        .iter()
        .position(|f| f.name == name)
        .expect("fixture exists");
    app
}

fn draw(app: &App, width: u16, rows: u16) -> (Vec<String>, ratatui::buffer::Buffer) {
    let mut terminal = Terminal::new(TestBackend::new(width, rows)).expect("test terminal");
    terminal
        .draw(|frame| render(frame, Rect::new(1, 0, width - 2, rows), app))
        .expect("draw");
    let buffer = terminal.backend().buffer().clone();
    let text = (0..rows)
        .map(|y| {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_owned()
        })
        .collect();
    (text, buffer)
}

#[test]
fn map_matches_the_locked_frames() {
    let bad = app("bad-day");
    assert_eq!(height(&bad), 18);
    let text = draw(&bad, 120, 18).0.join("\n");
    for line in [
        "[● ash] core/clock.rs · editing",
        "same file ──✗ [◐ fir] core/clock.rs",
        "uses UnixMs ──✗ [◐ elm] cli/status.rs",
        "[! oak] queue/train.rs · needs your OK",
        "uses Path ──✗ [◐ ivy]",
        "[■ rye] ci/checks.rs · stuck",
        "[✗ bay] models/read.rs · checks failed",
        "Independent (no overlap)",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    let steady = app("steady-swarm");
    assert_eq!(height(&steady), 9);
    let text = draw(&steady, 120, 9).0.join("\n");
    assert!(text.contains("[● ash] core/clock.rs · editing"), "{text}");
    assert!(text.contains("[● oak] queue/train.rs · editing"), "{text}");
    assert!(!text.contains("Claude Code"), "{text}");
}

#[test]
fn side_by_side_map_matches_the_locked_drawer_frame() {
    let rows = draw(&app("bad-day"), 72, 18).0;
    let text = rows.join("\n");
    assert!(text.contains("[● ash] core/clock.rs · editing"), "{text}");
    assert!(text.contains("──✗ [◐ elm]"), "{text}");
    assert!(
        rows.iter().any(
            |row| row.contains('╭') && row.contains('╰') || row.contains("Active dependencies")
        )
    );
}

#[test]
fn contested_clusters_sit_above_independent_islands() {
    let rows = draw(&app("bad-day"), 160, 18).0;
    let header = rows
        .iter()
        .position(|r| r.contains("Independent (no overlap)"))
        .expect("independent header");
    let last_edge = rows
        .iter()
        .rposition(|r| r.contains("──✗ ["))
        .expect("contested edge");
    assert!(last_edge < header, "{rows:#?}");
}

#[test]
fn long_symbols_leave_room_for_the_waiting_worker() {
    let mut bad = app("bad-day");
    bad.fixtures[bad.fixture].workers[1].wait = Some(Wait {
        owner: 0,
        relation: Relation::Uses(LONG_SYMBOL),
    });
    let rows = draw(&bad, 80, 24).0;
    let row = rows
        .iter()
        .find(|r| r.contains("uses Worker"))
        .expect("edge row");
    assert!(row.contains("──✗ [◐ elm]"), "{row}");
    let tail = row.trim_end_matches('│').trim_end();
    assert!(tail.ends_with("(paused · waiting)"), "{row}");
}

#[test]
fn edges_are_never_clipped_at_80_columns() {
    for name in ["bad-day", "overflow-stress"] {
        let rows = draw(&app(name), 80, 24).0;
        let edges: Vec<&String> = rows.iter().filter(|r| r.contains("──✗ [")).collect();
        assert!(!edges.is_empty(), "{name}: {rows:#?}");
        for row in edges {
            let tail = row.trim_end_matches('│').trim_end();
            assert!(
                tail.ends_with("(paused · waiting)") || tail.ends_with("Switching task owner"),
                "{row}"
            );
        }
    }
}

#[test]
fn map_shows_no_protocol_words() {
    let banned = [
        "lease", "Lease", "oid", "ONE-WAY", "TWO-WAY", "handoff", "receipt", "-32005",
    ];
    let names = ["empty", "single", "steady-swarm", "bad-day"];
    for name in names.into_iter().chain(["overflow-stress"]) {
        for (width, rows) in [(80, 24), (120, 36), (160, 48)] {
            let text = draw(&app(name), width, rows).0.join("\n");
            assert!(
                text.contains("Active dependencies"),
                "{name} {width}\n{text}"
            );
            for word in banned {
                assert!(!text.contains(word), "{name} {width}: {word}\n{text}");
            }
        }
    }
}

#[test]
fn empty_map_says_so_plainly() {
    let text = draw(&app("empty"), 80, 24).0.join("\n");
    assert!(text.contains("Nothing is being edited right now"), "{text}");
}

#[test]
fn selected_row_is_highlighted() {
    let mut bad = app("bad-day");
    bad.selection = 2;
    let (rows, buffer) = draw(&bad, 120, 18);
    let y = rows
        .iter()
        .position(|r| r.contains("uses UnixMs"))
        .expect("edge row") as u16;
    assert!(buffer[(5, y)].modifier.contains(Modifier::REVERSED));
    assert!(!buffer[(5, y - 1)].modifier.contains(Modifier::REVERSED));
}
