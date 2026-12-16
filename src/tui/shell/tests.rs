use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use langspan_core::{DashboardEvent, Outcome, SemanticEdge, SemanticStatus};
use ratatui::style::Color;

use super::{Item, Tone, labels, text};
use crate::tui::{
    App, State, fixtures,
    harness::render_buffer,
    launch::{Effect, Progress, Session},
    live::semantic_conflict,
    model::SwarmLaunch,
    motion::Palette,
};

type Calls = Arc<Mutex<Vec<Vec<String>>>>;

fn recording() -> (Session, Calls) {
    let calls: Calls = Arc::default();
    let seen = Arc::clone(&calls);
    let session =
        Session::with_app(App::default()).with_runner(Arc::new(move |args: &[String]| {
            seen.lock().expect("calls").push(args.to_vec());
            Item::new(Tone::Plain, "ran").detail("its output")
        }));
    (session, calls)
}

#[test]
fn a_long_item_wraps_in_scrollback_and_keeps_every_word() {
    let reason = "tmux could not open a window because the server refused the request. Install tmux 3.2 or later.";
    let head =
        "langspan brief failed: mutation requires --request-id ID; reuse it only for a retry";
    let item = Item::new(Tone::Bad, head).detail(reason);
    for columns in [24_u16, 40, 80] {
        let rows = text(
            &super::item_lines(&item, columns, Palette::no_color()),
            columns,
        );
        assert!(
            rows.iter()
                .all(|row| super::width(row) <= usize::from(columns)),
            "{rows:?}"
        );
        assert!(rows.iter().all(|row| !row.contains('…')), "{rows:?}");
        let words = |s: &str| {
            s.split_whitespace()
                .filter(|w| !["⏺", "⎿"].contains(w))
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            words(&rows.join(" ")),
            format!("{head} {reason}"),
            "{columns}"
        );
        assert!(
            rows.first().is_some_and(|row| row.starts_with("⏺ ")),
            "{rows:?}"
        );
        let detail = rows
            .iter()
            .position(|row| row.starts_with("  ⎿  "))
            .expect("a detail row");
        assert!(
            rows.iter()
                .skip(1)
                .take(detail - 1)
                .all(|row| row.starts_with("  ") && !row.starts_with("  ⎿"))
        );
        assert!(
            rows.iter()
                .skip(detail + 1)
                .all(|row| row.starts_with("     ")),
            "{rows:?}"
        );
    }
}

fn press(session: &mut Session, code: KeyCode) -> Effect {
    session.key(KeyEvent::new(code, KeyModifiers::empty()))
}

fn submit(session: &mut Session, typed: &str) {
    for c in typed.chars() {
        press(session, KeyCode::Char(c));
    }
    press(session, KeyCode::Enter);
    session.settle();
}

fn printed(session: &mut Session) -> Vec<String> {
    let lines = session.scrollback(100);
    text(&lines, 100)
}

fn live(session: &Session, columns: u16) -> Vec<String> {
    text(&session.live_lines(columns), columns)
}

fn ran(typed: &str) -> (Vec<Vec<String>>, Vec<String>) {
    let (mut session, calls) = recording();
    printed(&mut session);
    submit(&mut session, typed);
    let shown = printed(&mut session);
    let calls = calls.lock().expect("calls").clone();
    (calls, shown)
}

#[test]
fn slash_status_runs_the_status_subcommand() {
    let (calls, shown) = ran("/status");
    assert_eq!(calls, [["status"]]);
    assert_eq!(shown, ["", "> /status", "⏺ ran", "  ⎿  its output"]);
}

#[test]
fn slash_why_runs_brief_for_that_agents_session() {
    let (mut session, calls) = recording();
    let workers = session.app.data().workers.clone();
    let target = workers.get(1).expect("a second agent");
    let name = labels(&workers).get(1).cloned().expect("label");
    submit(&mut session, &format!("/why {}", name.to_uppercase()));
    let first = calls
        .lock()
        .expect("calls")
        .first()
        .cloned()
        .expect("a call");
    assert_eq!(
        first.get(..3),
        Some(
            &[
                "brief".to_owned(),
                target.session.clone(),
                "--request-id".to_owned()
            ][..]
        )
    );
    assert!(
        first.get(3).is_some_and(|id| id.starts_with("tui-why-")),
        "{first:?}"
    );
    assert_eq!(first.len(), 4, "{first:?}");
    submit(&mut session, &format!("/why {name}"));
    let again = calls
        .lock()
        .expect("calls")
        .get(1)
        .cloned()
        .expect("a second call");
    assert_ne!(
        again.get(3),
        first.get(3),
        "each /why is a new brief request"
    );
    calls.lock().expect("calls").truncate(1);
    submit(&mut session, "/why nobody-here");
    assert_eq!(calls.lock().expect("calls").len(), 1);
    assert!(printed(&mut session).contains(&"No agent named nobody-here".to_owned()));
}

#[test]
fn slash_stop_runs_swarm_stop() {
    assert_eq!(ran("/stop").0, [["swarm", "stop"]]);
}

#[test]
fn slash_connect_runs_the_setup_plan() {
    assert_eq!(ran("/connect").0, [["setup"]]);
}

#[test]
fn slash_doctor_runs_doctor() {
    assert_eq!(ran("/doctor").0, [["doctor"]]);
}

#[test]
fn slash_swarm_hands_the_goal_to_the_existing_launcher() {
    let launched: Arc<Mutex<Vec<SwarmLaunch>>> = Arc::default();
    let seen = Arc::clone(&launched);
    let app = App::default().with_launcher(Arc::new(move |launch: &SwarmLaunch| {
        seen.lock().expect("launches").push(launch.clone());
        Ok(())
    }));
    let mut session = Session::with_app(app);
    printed(&mut session);
    submit(&mut session, "/swarm add dark mode");
    let launches = launched.lock().expect("launches").clone();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].goal, "add dark mode");
    assert!(!launches[0].agents.is_empty());
    assert!(launches[0].agents.iter().all(|(_, count)| *count == 1));
    let shown = printed(&mut session);
    assert!(shown.contains(&"⏺ Swarm started".to_owned()), "{shown:?}");
    assert!(
        shown.contains(&"  ⎿  add dark mode".to_owned()),
        "{shown:?}"
    );
    submit(&mut session, "/swarm");
    assert!(printed(&mut session).contains(&"Usage: /swarm <goal>".to_owned()));
    assert_eq!(launched.lock().expect("launches").len(), 1);
}

#[test]
fn free_text_prints_type_slash_for_commands() {
    let (calls, shown) = ran("what is codex doing");
    assert!(calls.is_empty());
    assert_eq!(shown, ["Type / for commands"]);
    let (calls, shown) = ran("/frobnicate");
    assert!(calls.is_empty());
    assert_eq!(
        shown,
        [
            "",
            "> /frobnicate",
            "Unknown command /frobnicate · Type / for commands"
        ]
    );
}

#[test]
fn typing_a_slash_lists_matching_commands_and_tab_completes() {
    let (mut session, _) = recording();
    press(&mut session, KeyCode::Char('/'));
    press(&mut session, KeyCode::Char('s'));
    let shown = live(&session, 80);
    let menu: Vec<&str> = shown
        .iter()
        .filter_map(|row| row.split_whitespace().next())
        .filter(|word| word.starts_with('/'))
        .collect();
    assert_eq!(menu, ["/swarm", "/status", "/stop"], "{shown:#?}");
    press(&mut session, KeyCode::Char('w'));
    press(&mut session, KeyCode::Tab);
    assert_eq!(session.input, "/swarm ");
    press(&mut session, KeyCode::Esc);
    assert!(session.input.is_empty());
    press(&mut session, KeyCode::Char('?'));
    let help = live(&session, 80);
    for (name, _) in super::COMMANDS {
        assert!(
            help.iter().any(|row| row.trim_start().starts_with(name)),
            "{help:#?}"
        );
    }
}

#[test]
fn no_color_draws_no_colored_cell() {
    let mut app = App {
        fixture: 3,
        palette: Palette::no_color(),
        ..App::default()
    };
    let mono = render_buffer(&app, 80, 24);
    assert!(mono.content.iter().all(|cell| cell.fg == Color::Reset));
    app.palette = Palette::color();
    let colored = render_buffer(&app, 80, 24);
    assert!(colored.content.iter().any(|cell| cell.fg != Color::Reset));
}

#[test]
fn an_agent_that_needs_you_prints_once() {
    let mut app = App::default();
    app.fixture = app
        .fixtures
        .iter()
        .position(|f| f.name == "bad-day")
        .expect("bad-day");
    let holds = app
        .data()
        .workers
        .iter()
        .filter(|w| w.state == State::Hold)
        .count();
    assert!(holds > 0);
    let mut session = Session::with_app(app);
    let shown = printed(&mut session);
    assert_eq!(
        shown.iter().filter(|row| *row == "⏺ Needs you").count(),
        holds
    );
    session.tick();
    assert!(printed(&mut session).is_empty());
}

#[test]
fn an_inline_setup_asks_once_and_connects_with_its_output() {
    let mut session = Session::open(None, [true, true, false, false, false], false);
    let shown = live(&session, 80);
    for row in [
        "⏺ Found Claude Code and Codex",
        "  Connect them?",
        "  ❯ 1. Yes, connect them",
        "    2. Let me choose",
        "    3. Not now",
    ] {
        assert!(shown.contains(&row.to_owned()), "{row}\n{shown:#?}");
    }
    press(&mut session, KeyCode::Char('2'));
    let chooser = live(&session, 80);
    assert!(
        chooser.contains(&"  ❯ [✓] Claude Code".to_owned()),
        "{chooser:#?}"
    );
    press(&mut session, KeyCode::Char(' '));
    press(&mut session, KeyCode::Down);
    press(&mut session, KeyCode::Char(' '));
    assert!(live(&session, 80).contains(&"    Pick at least one tool to connect.".to_owned()));
    press(&mut session, KeyCode::Char(' '));
    assert!(matches!(
        press(&mut session, KeyCode::Enter),
        Effect::Install
    ));
    assert_eq!(session.chosen_tools(), [1]);
    session.begin_install(|tx| {
        let _ = tx.send(Progress::Output(vec!["Saved Codex hooks".into()]));
        let _ = tx.send(Progress::Finished(vec![(1, 2)], None));
    });
    for _ in 0..400 {
        session.tick();
        if !live(&session, 80)
            .iter()
            .any(|row| row.contains("Connecting"))
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let shown = printed(&mut session);
    assert_eq!(shown, ["⏺ Connected Codex", "  ⎿  Saved Codex hooks"]);
    assert!(
        !live(&session, 80)
            .iter()
            .any(|row| row.contains("Connect them?"))
    );
}

#[test]
fn not_now_closes_the_setup_question() {
    let mut session = Session::open(None, [true; 5], false);
    assert!(matches!(
        press(&mut session, KeyCode::Char('3')),
        Effect::Stay
    ));
    assert!(
        !live(&session, 80)
            .iter()
            .any(|row| row.contains("Connect them?"))
    );
}

#[test]
fn the_event_feed_prints_each_event_with_its_paths() {
    let (mut session, _) = recording();
    printed(&mut session);
    let workers = session.app.data().workers.clone();
    let name = labels(&workers).first().cloned().expect("label");
    let mut refused = DashboardEvent::new(
        7,
        "write_refused",
        Some(&workers[0].session),
        Some("w"),
        Some(5),
        vec!["src/lib.rs".into()],
    );
    refused.more_paths = 2;
    let quiet = DashboardEvent::new(8, "session_liveness_observed", None, None, None, Vec::new());
    session.feed(&[refused, quiet]);
    assert_eq!(
        printed(&mut session),
        [
            format!("⏺ {name} write refused"),
            "  ⎿  src/lib.rs +2 more".to_owned()
        ]
    );
}

#[test]
fn duplicate_names_are_numbered_and_idle_agents_stay_in_the_row() {
    let mut workers: Vec<_> = (0..3)
        .map(|id| fixtures::worker(id, 0, State::Moving, 0, 0))
        .collect();
    for worker in &mut workers {
        worker.name = "Claude Code";
    }
    workers[1].name = "Codex";
    workers[2].state = State::Settled;
    assert_eq!(
        labels(&workers),
        ["Claude Code 1", "Codex", "Claude Code 2"]
    );
    let app = App {
        fixtures: vec![fixtures::fixture("dupes", 0, 0, 0, workers)],
        fixture: 0,
        ..App::default()
    };
    let row = live(&Session::with_app(app), 100)
        .into_iter()
        .find(|row| row.contains("Codex"))
        .expect("agents row");
    assert!(
        row.contains("Claude Code 1") && row.contains("✓ Claude Code 2"),
        "{row}"
    );
}

#[test]
fn a_semantic_conflict_shows_the_waiter_waiting() {
    let mut workers: Vec<_> = ["Claude Code", "Codex"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| {
            let mut worker = fixtures::worker(id, id, State::Moving, 0, 1200);
            worker.name = name;
            worker.session = ["claude-code.a1", "codex.b2"][id].into();
            worker
        })
        .collect();
    workers[0].file = "core/clock.rs";
    workers[1].file = "cli/status.rs";
    let mut app = App {
        fixtures: vec![fixtures::fixture("live", 18, 0, 0, workers)],
        fixture: 0,
        ..App::default()
    };
    let refusal = Outcome::SemanticConflict {
        semantic_status: Some(SemanticStatus::Warm),
        holder_session_id: "claude-code.a1".into(),
        symbol: "UnixMs".into(),
        edge: SemanticEdge {
            relation: "uses".into(),
            symbol: "UnixMs".into(),
            hops: 1,
        },
        requested_scope: "cli/status.rs".into(),
        holder_scope: "core/clock.rs".into(),
        retry_after_ms: 950,
        summary: String::new(),
    };
    assert!(semantic_conflict(&mut app, "codex.b2", &refusal));
    let summary = app.summary();
    assert_eq!((summary.active, summary.waiting, summary.total), (1, 1, 2));
    let mut session = Session::with_app(app);
    assert_eq!(
        printed(&mut session),
        [
            "⏺ Breaking change prevented",
            "  ⎿  Codex paused on cli/status.rs while Claude Code updates UnixMs in core"
        ]
    );
    let row = live(&session, 100)
        .into_iter()
        .find(|row| row.contains("Codex"))
        .expect("agents row");
    assert!(row.contains("◐ Codex waiting"), "{row}");
}

#[test]
fn every_line_fits_the_terminal_width() {
    let mut app = App::default();
    for fixture in 0..app.fixtures.len() {
        app.fixture = fixture;
        for columns in [40, 60, 80, 100] {
            let session = Session::with_app(app.clone());
            for line in session.live_lines(columns) {
                assert!(line.width() <= usize::from(columns), "{columns}: {line:?}");
            }
        }
    }
}
