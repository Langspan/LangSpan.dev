use crossterm::event::KeyCode;
use langspan_core::StateSummary;
use ratatui::{Terminal, backend::TestBackend};

use super::render;
use crate::tui::model::App;

const SIZES: [(u16, u16); 3] = [(80, 24), (120, 36), (160, 48)];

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

fn fixture(name: &str) -> App {
    let mut app = App::default();
    app.fixture = app
        .fixtures
        .iter()
        .position(|f| f.name == name)
        .expect("fixture exists");
    app
}

fn locked(name: &str) -> Vec<String> {
    let text = match name {
        "bad-day-map-80x24" => include_str!("locked/bad-day-map-80x24.txt"),
        "bad-day-map-120x36" => include_str!("locked/bad-day-map-120x36.txt"),
        "steady-swarm-map-80x24" => include_str!("locked/steady-swarm-map-80x24.txt"),
        "steady-swarm-map-120x36" => include_str!("locked/steady-swarm-map-120x36.txt"),
        "bad-day-map-drawer-80x24" => include_str!("locked/bad-day-map-drawer-80x24.txt"),
        "bad-day-map-drawer-120x36" => include_str!("locked/bad-day-map-drawer-120x36.txt"),
        "steady-swarm-map-drawer-80x24" => include_str!("locked/steady-swarm-map-drawer-80x24.txt"),
        "steady-swarm-map-drawer-120x36" => {
            include_str!("locked/steady-swarm-map-drawer-120x36.txt")
        }
        _ => panic!("unknown frame {name}"),
    };
    text.lines()
        .map(|line| line.trim_end().to_owned())
        .collect()
}

fn map_tab(name: &str) -> App {
    let mut app = fixture(name);
    app.layout = 1;
    app.selection = 0;
    app
}

fn opened(name: &str) -> App {
    let mut app = map_tab(name);
    app.handle_key(KeyCode::Enter);
    app
}

fn assert_totals(rows: &[String], summary: &StateSummary) {
    let lead = match summary.needs_human {
        0 => " ✓ All clear · ".to_owned(),
        1 => " ! 1 needs you · ".to_owned(),
        n => format!(" ! {n} need you · "),
    };
    assert!(rows[1].starts_with(&lead), "{}", rows[1]);
    assert!(
        rows[1].contains(&format!("{} working", summary.active)),
        "{}",
        rows[1]
    );
    assert!(
        rows[1].contains(&format!("{} waiting", summary.waiting)),
        "{}",
        rows[1]
    );
    assert!(
        rows[2].contains(&format!("{} shipped", summary.shipped_today)),
        "{}",
        rows[2]
    );
}

#[test]
fn map_frames_match_the_locked_frames() {
    let steady80 = screen(&map_tab("steady-swarm"), 80, 24);
    assert_eq!(steady80[3..12], locked("steady-swarm-map-80x24")[3..12]);
    let steady120 = screen(&map_tab("steady-swarm"), 120, 36);
    assert_eq!(steady120[3..12], locked("steady-swarm-map-120x36")[3..12]);
    let bad80 = screen(&map_tab("bad-day"), 80, 24);
    assert_eq!(bad80[8..23], locked("bad-day-map-80x24")[8..23]);
    let bad120 = screen(&map_tab("bad-day"), 120, 36);
    assert_eq!(bad120[8..26], locked("bad-day-map-120x36")[8..26]);
    assert!(
        bad120.last().expect("footer").contains("⏎ details"),
        "{}",
        bad120.last().expect("footer")
    );
}

#[test]
fn drawer_matches_the_locked_overlay_and_side_by_side() {
    let bad80 = screen(&opened("bad-day"), 80, 24);
    assert_eq!(bad80[8..23], locked("bad-day-map-drawer-80x24")[8..23]);
    assert_eq!(
        bad80.last().expect("footer"),
        " ↑↓ select  PgUp/PgDn scroll  Esc close  q quit"
    );
    let steady80 = screen(&opened("steady-swarm"), 80, 24);
    assert_eq!(
        steady80[3..23],
        locked("steady-swarm-map-drawer-80x24")[3..23]
    );
    let bad120 = screen(&opened("bad-day"), 120, 36);
    assert_eq!(bad120[8..35], locked("bad-day-map-drawer-120x36")[8..35]);
    let steady120 = screen(&opened("steady-swarm"), 120, 36);
    assert_eq!(
        steady120[3..35],
        locked("steady-swarm-map-drawer-120x36")[3..35]
    );
}

#[test]
fn escape_closes_the_drawer_and_restores_the_map() {
    let mut app = map_tab("bad-day");
    app.handle_key(KeyCode::Enter);
    let open = screen(&app, 80, 24).join("\n");
    assert!(open.contains("╭ core/clock.rs"), "{open}");
    app.handle_key(KeyCode::Esc);
    let closed = screen(&app, 80, 24).join("\n");
    assert!(!closed.contains("╭ core/clock.rs"), "{closed}");
    assert!(closed.contains("[● Claude Code] core/clock.rs"), "{closed}");
    assert!(
        screen(&app, 80, 24)
            .last()
            .expect("footer")
            .contains("⏎ details")
    );
    let wide = screen(&app, 120, 36);
    assert_eq!(wide[8..26], locked("bad-day-map-120x36")[8..26]);
}

#[test]
fn progress_info_strip_hides_while_the_drawer_is_open() {
    let mut app = fixture("bad-day");
    let closed = screen(&app, 120, 36).join("\n");
    assert!(closed.contains("▸ Codex"), "{closed}");
    app.handle_key(KeyCode::Enter);
    let open = screen(&app, 120, 36).join("\n");
    assert!(!open.contains("▸ "), "{open}");
    assert!(open.contains("retry_after_ms"), "{open}");
    app.handle_key(KeyCode::Esc);
    let again = screen(&app, 120, 36).join("\n");
    assert!(again.contains("▸ Codex"), "{again}");
    assert!(!again.contains("retry_after_ms"), "{again}");
}

#[test]
fn header_totals_reconcile_for_every_fixture_at_three_sizes() {
    let names: Vec<String> = App::default()
        .fixtures
        .iter()
        .map(|fixture| fixture.name.to_owned())
        .collect();
    for name in names {
        for layout in [0, 1] {
            for (width, height) in SIZES {
                let mut app = fixture(&name);
                app.layout = layout;
                let rows = screen(&app, width, height);
                assert_totals(&rows, &app.summary());
                let text = rows.join("\n");
                assert!(
                    !text.contains("The Map tab is not ready yet"),
                    "{name} {width}x{height}"
                );
                let footer = rows.last().expect("footer");
                if layout == 1 && name == "empty" {
                    assert!(text.contains("Nothing is being edited right now"), "{text}");
                    assert!(!footer.contains("⏎ details"), "{name} {footer}");
                } else if app.visible().get(app.selection).is_some() {
                    assert!(footer.contains("⏎ details"), "{name} {footer}");
                }
                if app.visible().get(app.selection).is_some() {
                    app.handle_key(KeyCode::Enter);
                    let open = screen(&app, width, height);
                    assert_eq!(
                        open.last().expect("footer"),
                        " ↑↓ select  PgUp/PgDn scroll  Esc close  q quit"
                    );
                    assert!(!open.join("\n").contains("▸ "), "{name} {width}x{height}");
                }
            }
        }
    }
}

#[test]
fn map_header_follows_the_live_summary_not_the_worker_list() {
    let app = map_tab("bad-day").with_summary(StateSummary {
        active: 4,
        needs_human: 1,
        total: 5,
        ..StateSummary::default()
    });
    let rows = screen(&app, 80, 24);
    assert!(
        rows[1].starts_with(" ! 1 needs you · 4 working · 0 waiting"),
        "{}",
        rows[1]
    );
    assert!(rows[3].contains("╭ Needs you"), "{}", rows[3]);
    assert!(rows[4].contains("! 1 needs you"), "{}", rows[4]);
    assert!(!rows.join("\n").contains("Needs your OK"));
}

#[test]
fn hiding_every_row_closes_the_drawer_and_fits_the_map() {
    let settled = crate::tui::fixtures::worker(0, 4, crate::tui::State::Settled, 22, 0);
    let snoozed = crate::tui::fixtures::worker(1, 4, crate::tui::State::Soaking, 16, 0);
    let data = crate::tui::fixtures::fixture("all-quiet", 0, 2, 0, vec![settled, snoozed]);
    let mut app = App {
        fixtures: vec![data],
        fixture: 0,
        ..App::default()
    };
    assert!(app.visible().is_empty());

    app.handle_key(KeyCode::Char('s'));
    assert!(app.visible().get(app.selection).is_some());
    app.handle_key(KeyCode::Enter);
    assert!(app.expanded);
    app.handle_key(KeyCode::Char('s'));
    assert!(app.expanded);
    assert!(app.visible().is_empty());

    let shown = screen(&app, 120, 36);
    let mut quiet = app.clone();
    quiet.expanded = false;
    let closed = screen(&quiet, 120, 36);
    assert_eq!(
        shown.last().expect("footer"),
        closed.last().expect("footer"),
        "footer {}",
        shown.last().expect("footer")
    );
    assert_eq!(shown[34], " s  1 settled · 1 snoozed");
    assert!(!shown.last().expect("footer").contains("Esc close"));

    app.layout = 1;
    let map = screen(&app, 120, 36);
    let text = map.join("\n");
    assert!(text.contains("Nothing is being edited right now"), "{text}");
    assert!(!text.contains("Active dependencies"), "{text}");
    let mut map_quiet = app.clone();
    map_quiet.expanded = false;
    assert_eq!(
        map.last().expect("footer"),
        screen(&map_quiet, 120, 36).last().expect("footer")
    );
}
