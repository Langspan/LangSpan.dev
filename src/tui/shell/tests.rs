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

#[test]
fn gutter_wraps_echoes_and_hints_and_counts_hidden_output() {
    for (tone, marker) in [(Tone::Echo, ">"), (Tone::Hint, "◆")] {
        let item = Item::new(tone, "alpha beta gamma");
        let lines = text(&super::item_lines(&item, 8, Palette::color()), 8);
        let rows = lines
            .iter()
            .filter(|row| !row.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(rows, [&format!("{marker} alpha"), "  beta", "  gamma"]);
    }
    let mut item = Item::new(Tone::Plain, "head");
    for index in 0..15 {
        item = item.detail(format!("result {index}"));
    }
    let rows = text(&super::item_lines(&item, 80, Palette::color()), 80);
    assert_eq!(rows.len(), 14);
    assert_eq!(rows[rows.len() - 2], "  ⎿  … +3 lines");
    assert_eq!(rows.last().unwrap(), "  ⎿  result 14");
}

#[test]
fn wrapped_detail_rows_and_a_multiline_tail_share_the_display_limit() {
    let item = Item::new(Tone::Plain, "head")
        .detail("first")
        .detail(["1234567890 abcde"; 9].join("\n"));
    let rows = text(&super::item_lines(&item, 15, Palette::no_color()), 15);
    assert_eq!(rows.len(), 14);
    assert_eq!(rows[1], "  ⎿  first");
    assert!(rows.contains(&"  ⎿  … +7 lines".to_owned()));
    assert_eq!(rows.last().unwrap(), "     abcde");
}

#[test]
fn a_long_command_answer_puts_the_omission_before_its_last_row() {
    let output = (0..30)
        .map(|index| format!("row {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let item = crate::tui::slash::answer("langspan status", true, &output);
    let rows = text(&super::item_lines(&item, 80, Palette::color()), 80);
    let marker = rows
        .iter()
        .position(|row| row == "  ⎿  … +17 lines")
        .expect("omission marker");
    assert_eq!(rows[marker - 1], "  ⎿  row 11");
    assert_eq!(rows[marker + 1], "  ⎿  row 29");
    assert!(rows.iter().all(|row| row != "  ⎿  row 12"));

    let mut setup = Item::new(Tone::Bad, "Could not connect");
    for index in 0..14 {
        setup = setup.detail(format!("Wrote ~/file{index}."));
    }
    setup = setup.detail("Background sync did not start.");
    let rows = text(&super::item_lines(&setup, 80, Palette::color()), 80);
    let marker = rows
        .iter()
        .position(|row| row == "  ⎿  … +3 lines")
        .expect("omission marker");
    assert_eq!(rows[marker - 1], "  ⎿  Wrote ~/file10.");
    assert_eq!(rows[marker + 1], "  ⎿  Background sync did not start.");
    assert!(rows.iter().all(|row| row != "  ⎿  Wrote ~/file11."));
}

fn recording() -> (Session, Calls) {
    recording_with(App::default())
}

fn recording_with(app: App) -> (Session, Calls) {
    let calls: Calls = Arc::default();
    let seen = Arc::clone(&calls);
    let session = Session::with_app(app).with_runner(Arc::new(move |args: &[String], _| {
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
                .filter(|w| !["◆", "⎿"].contains(w))
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            words(&rows.join(" ")),
            format!("{head} {reason}"),
            "{columns}"
        );
        assert!(
            rows.first().is_some_and(|row| row.starts_with("◆ ")),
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
    let (mut session, called) = recording_with(App::workspace(Some(Default::default())));
    submit(&mut session, "/status");
    let calls = called.lock().unwrap().clone();
    let shown = printed(&mut session);
    assert_eq!(calls, [["status"]]);
    assert_eq!(shown, ["", "> /status", "◆ ran", "  ⎿  its output"]);
}

#[test]
fn slash_why_answers_in_words_for_that_agent() {
    let (mut session, calls) = recording();
    printed(&mut session);
    let workers = session.app.data().workers.clone();
    let target = workers.get(1).expect("a second agent");
    let name = labels(&workers).get(1).cloned().expect("label");
    submit(&mut session, &format!("/why {}", name.to_uppercase()));
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), target.session);
    assert!((2..=4).contains(&shown.len()), "{shown:#?}");
    for row in &shown {
        assert!(
            !row.contains("brief") && !row.contains(&target.session),
            "{shown:#?}"
        );
    }
    submit(&mut session, "/why nobody-here");
    assert!(calls.lock().expect("calls").is_empty());
    assert!(printed(&mut session).contains(&"◆ No agent named nobody-here".to_owned()));
}

#[test]
fn slash_why_names_the_holder_and_the_file_of_a_waiting_agent() {
    let mut app = dupes();
    app.fixtures[0].workers[1].live.file = Some("src/theme.css".into());
    app.fixtures[0].workers[1].wait = Some(crate::tui::Wait {
        owner: 0,
        relation: crate::tui::Relation::SameFile,
    });
    let (mut session, _) = recording_with(app);
    printed(&mut session);
    submit(&mut session, "/why Codex");
    assert_eq!(
        printed(&mut session),
        [
            "",
            "> /why Codex",
            "◆ Codex is waiting: Claude Code 1 is editing src/theme.css.",
            "  ⎿  It resumes when that edit finishes.",
        ]
    );
}

#[test]
fn slash_why_keeps_a_long_path_answer_within_three_rows_at_60_columns() {
    let mut app = dupes();
    app.fixtures[0].workers[1].live.file =
        Some("src/components/settings/appearance/theme/palette/dark-mode-variables.css".into());
    app.fixtures[0].workers[1].wait = Some(crate::tui::Wait {
        owner: 0,
        relation: crate::tui::Relation::SameFile,
    });
    let (mut session, _) = recording_with(app);
    session.scrollback(60);
    submit(&mut session, "/why Codex");
    let rows = text(&session.scrollback(60), 60);
    let answer = &rows[2..];
    assert!(answer.len() <= 3, "{rows:#?}");
    assert!(answer[0].contains("Claude Code 1"), "{rows:#?}");
    assert!(
        answer.concat().contains("dark-mode-variables.css"),
        "{rows:#?}"
    );
    assert!(answer.concat().contains("It resumes"), "{rows:#?}");
}

#[test]
fn slash_why_names_the_symbol_and_scope_of_a_live_semantic_wait() {
    let held = occupied(
        &[(SESSIONS[0], "core/clock.rs")],
        serde_json::json!([refused(
            SESSIONS[1],
            "cli/status.rs",
            "UnixMs",
            "core/clock.rs"
        )]),
    );
    let mut session = Session::with_app(App::workspace_live(refreshed(&held, 0, 1)));
    printed(&mut session);
    submit(&mut session, "/why Codex");
    let shown = printed(&mut session);
    assert!(
        shown.contains(
            &"◆ Codex is waiting: Claude Code is changing UnixMs in core/clock.rs.".to_owned()
        ),
        "{shown:#?}"
    );
}

#[test]
fn slash_why_keeps_a_long_semantic_holder_path_within_three_rows_at_60_columns() {
    let holder = format!("crates/{}/clock.rs", ["deep/module"; 13].join("/"));
    assert!(holder.len() >= 150, "{}", holder.len());
    let held = occupied(
        &[(SESSIONS[0], &holder)],
        serde_json::json!([refused(SESSIONS[1], "cli/status.rs", "UnixMs", &holder)]),
    );
    let mut session = Session::with_app(App::workspace_live(refreshed(&held, 0, 1)));
    session.scrollback(60);
    submit(&mut session, "/why Codex");
    let rows = text(&session.scrollback(60), 60);
    let answer = &rows[2..];
    assert!(answer.len() <= 3, "{rows:#?}");
    assert!(answer.concat().contains("clock.rs"), "{rows:#?}");
    assert!(answer.concat().contains("It resumes"), "{rows:#?}");
}

#[test]
fn slash_why_says_an_agent_queued_to_land_is_waiting_its_turn() {
    let mut dash = occupied(&[], serde_json::json!([]));
    dash.push_turns = serde_json::from_value(serde_json::json!([{
        "workspace_id": "w1", "onto": "main", "holder": "t0", "holder_session": SESSIONS[0],
        "held_ms": 100, "more_waiting": 0,
        "waiting": [{"ticket": "t1", "session_id": SESSIONS[1], "position": 1,
            "waited_ms": 10, "wait_left_ms": 1000}]
    }]))
    .expect("push turns");
    let mut session = Session::with_app(App::workspace_live(refreshed(&dash, 0, 1)));
    let row = live(&session, 120)
        .into_iter()
        .find(|row| row.contains("Codex"))
        .expect("agents row");
    assert!(row.contains("◐ Codex waiting"), "{row}");
    printed(&mut session);
    submit(&mut session, "/why Codex");
    let shown = printed(&mut session);
    assert!(
        shown.contains(&"◆ Codex is waiting for its turn to land.".to_owned()),
        "{shown:#?}"
    );
    assert!(
        !shown.iter().any(|row| row.contains("not waiting")),
        "{shown:#?}"
    );
}

#[test]
fn slash_stop_runs_swarm_stop() {
    assert_eq!(ran("/stop").0, [["swarm", "stop"]]);
}

#[test]
fn slash_stop_with_an_agent_named_stops_nothing() {
    let (calls, shown) = ran("/stop Codex");
    assert!(calls.is_empty(), "{calls:?}");
    assert!(
        shown.iter().any(|row| row.contains("Usage: /stop")),
        "{shown:#?}"
    );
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
    assert!(shown.contains(&"◆ Swarm started".to_owned()), "{shown:?}");
    assert!(
        shown.contains(&"  ⎿  add dark mode".to_owned()),
        "{shown:?}"
    );
    submit(&mut session, "/swarm");
    assert!(printed(&mut session).contains(&"◆ Usage: /swarm <goal>".to_owned()));
    assert_eq!(launched.lock().expect("launches").len(), 1);
}

#[test]
fn a_goal_asks_before_running_and_unknown_commands_still_explain_usage() {
    let (calls, shown) = ran("what is codex doing");
    assert!(calls.is_empty());
    assert!(shown.is_empty());
    let session = Session::goal_dialog([false, true, false, false, false]);
    assert!(
        live(&session, 80)
            .iter()
            .any(|row| row.contains("Start a swarm on \"test goal\"?"))
    );
    let (calls, shown) = ran("/frobnicate");
    assert!(calls.is_empty());
    assert_eq!(
        shown,
        [
            "",
            "> /frobnicate",
            "◆ Unknown command /frobnicate · Type / for commands"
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
        .filter_map(|row| row.trim_start_matches('❯').split_whitespace().next())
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
fn esc_clears_a_draft_and_closes_help_before_it_interrupts_a_running_command() {
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = Arc::clone(&stopped);
    let mut session = Session::with_app(App::default()).with_runner(Arc::new(
        move |_: &[String], cancel: &std::sync::atomic::AtomicBool| {
            while !cancel.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            seen.store(true, std::sync::atomic::Ordering::Release);
            Item::new(Tone::Plain, "ran")
        },
    ));
    for c in "/doctor".chars() {
        press(&mut session, KeyCode::Char(c));
    }
    press(&mut session, KeyCode::Enter);
    let help_shown = |session: &Session| {
        live(session, 80)
            .iter()
            .any(|row| row.trim_start().starts_with("/status"))
    };
    press(&mut session, KeyCode::Char('x'));
    press(&mut session, KeyCode::Esc);
    assert!(session.input.is_empty());
    press(&mut session, KeyCode::Char('?'));
    assert!(help_shown(&session));
    press(&mut session, KeyCode::Esc);
    assert!(!help_shown(&session));
    let shown = printed(&mut session);
    assert!(
        !shown.iter().any(|row| row.contains("Interrupted")),
        "{shown:#?}"
    );
    press(&mut session, KeyCode::Esc);
    let shown = printed(&mut session);
    assert!(
        shown.iter().any(|row| row.contains("Interrupted")),
        "{shown:#?}"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !stopped.load(std::sync::atomic::Ordering::Acquire)
        && std::time::Instant::now() < deadline
    {
        std::thread::yield_now();
    }
    assert!(stopped.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn moving_and_failed_worker_marks_use_the_terminal_foreground() {
    let mut app = named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Failed),
    ]);
    app.palette = Palette::color();
    let buffer = render_buffer(&app, 120, 40);
    for mark in ["●", "✗"] {
        let cell = buffer.content.iter().find(|cell| cell.symbol() == mark);
        assert_eq!(cell.map(|cell| cell.fg), Some(Color::Reset), "{mark}");
    }
}

#[test]
fn status_accent_requires_a_visible_needs_you_count() {
    let mut app = named(&[]);
    app.palette = Palette::color();
    for (count, unavailable, expected) in [
        (0, false, None),
        (1, false, app.palette.accent().fg),
        (0, true, None),
        (1, true, None),
    ] {
        app.fixtures[0].summary.needs_human = count;
        app.unavailable = unavailable;
        assert_eq!(
            super::status_line(&app, false, 120).spans[1].style.fg,
            expected
        );
    }
}

#[test]
fn status_shows_an_unmapped_pending_approval() {
    let mut app = App::workspace(Some(langspan_core::StateSummary {
        total: 1,
        needs_human: 1,
        ..Default::default()
    }));
    app.palette = Palette::color();
    let line = super::status_line(&app, false, 80);
    assert!(line.to_string().contains("1 needs you"), "{line}");
    assert_eq!(line.spans[1].style, app.palette.accent());
}

#[test]
fn status_shows_the_total_when_only_some_approvals_have_workers() {
    let mut app = named(&[("Codex", "codex.one", State::Hold)]);
    app.palette = Palette::color();
    let mapped = super::status_line(&app, false, 80);
    assert!(!mapped.to_string().contains("needs you"), "{mapped}");
    assert_eq!(mapped.spans[1].style.fg, None);

    app.fixtures[0].summary.needs_human = 2;
    app.fixtures[0].summary.total = 2;
    let partial = super::status_line(&app, false, 80);
    assert!(partial.to_string().contains("2 need you"), "{partial}");
    assert_eq!(partial.spans[1].style, app.palette.accent());
}

#[test]
fn shortcuts_help_names_every_exit_and_not_a_single_ctrl_c() {
    let (mut session, _) = recording();
    press(&mut session, KeyCode::Char('?'));
    let help = live(&session, 80);
    let keys = help
        .iter()
        .find(|row| row.contains("Enter run"))
        .unwrap_or_else(|| panic!("{help:#?}"));
    assert!(!keys.contains("Ctrl+C quit"), "{keys}");
    assert!(
        keys.contains("Ctrl-C twice or Ctrl-D on empty exit"),
        "{keys}"
    );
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
    let painted: Vec<_> = colored
        .content
        .iter()
        .filter(|cell| cell.fg != Color::Reset)
        .map(|cell| (cell.symbol(), cell.fg))
        .collect();
    assert_eq!(painted, vec![(">", Color::Rgb(216, 120, 89))]);
    assert_ne!(
        super::welcome(app.palette, 50)[0].spans[0].style.fg,
        super::welcome(Palette::no_color(), 50)[0].spans[0].style.fg
    );
    assert!(
        super::welcome(app.palette, 80)
            .iter()
            .flat_map(|line| &line.spans)
            .any(|span| span.style.fg.is_some())
    );
    assert!(
        super::welcome(Palette::no_color(), 80)
            .iter()
            .flat_map(|line| &line.spans)
            .all(|span| span.style.fg.is_none() && span.style.bg.is_none())
    );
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
        shown.iter().filter(|row| *row == "◆ Needs you").count(),
        holds
    );
    session.tick();
    assert!(printed(&mut session).is_empty());
}

#[test]
fn an_inline_setup_asks_once_and_connects_with_its_output() {
    let mut session = Session::goal_dialog([true, true, false, false, false]);
    let shown = live(&session, 80);
    for row in [
        "Found Claude Code and Codex on this machine.",
        "Start a swarm on \"test goal\"?",
        "❯ 1. Yes, both",
        "2. Let me choose",
        "3. Only Claude Code",
    ] {
        assert!(
            shown.iter().any(|line| line.contains(row)),
            "{row}\n{shown:#?}"
        );
    }
    press(&mut session, KeyCode::Char('2'));
    press(&mut session, KeyCode::Enter);
    let chooser = live(&session, 80);
    assert!(
        chooser.iter().any(|s| s.contains("❯ 1. [✓] Claude Code")),
        "{chooser:#?}"
    );
    press(&mut session, KeyCode::Char(' '));
    press(&mut session, KeyCode::Down);
    press(&mut session, KeyCode::Char(' '));
    assert!(
        live(&session, 80)
            .iter()
            .any(|s| s.contains("Pick at least one tool to connect."))
    );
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
    assert!(shown.starts_with(&[
        "◆ Connected Codex".to_string(),
        "  ⎿  Saved Codex hooks".to_string()
    ]));
    assert!(
        !live(&session, 80)
            .iter()
            .any(|row| row.contains("Start a swarm on"))
    );
}

#[test]
fn a_short_viewport_keeps_every_approve_option() {
    let session = Session::goal_dialog([true; 5]);
    let rows = text(&session.visible_lines(80, 7), 80);
    for option in [
        "1. Yes, all four",
        "2. Let me choose",
        "3. Only Claude Code",
    ] {
        assert!(rows.iter().any(|row| row.contains(option)), "{rows:?}");
    }
}

#[test]
fn approve_arrows_move_the_cursor_and_a_number_toggles() {
    let mut session = Session::goal_dialog([true, false, true, false, false]);
    let selected = |session: &Session, label: &str| {
        live(session, 80)
            .iter()
            .any(|line| line.contains(&format!("❯ {label}")))
    };
    press(&mut session, KeyCode::Down);
    assert!(selected(&session, "2. Let me choose"));
    assert!(
        live(&session, 80)
            .iter()
            .any(|line| line.contains("   1. Yes, both"))
    );
    press(&mut session, KeyCode::Up);
    assert!(selected(&session, "1. Yes, both"));
    press(&mut session, KeyCode::Char('2'));
    press(&mut session, KeyCode::Enter);
    assert!(selected(&session, "1. [✓] Claude Code"));
    press(&mut session, KeyCode::Char('1'));
    assert!(selected(&session, "1. [ ] Claude Code"));
    press(&mut session, KeyCode::Esc);
    assert!(selected(&session, "2. Let me choose"));
    assert!(matches!(press(&mut session, KeyCode::Esc), Effect::Stay));
    assert!(!session.dialog_open());
}

#[test]
fn escape_closes_the_goal_question() {
    let mut session = Session::goal_dialog([true; 5]);
    assert!(matches!(press(&mut session, KeyCode::Esc), Effect::Stay));
    assert!(
        !live(&session, 80)
            .iter()
            .any(|row| row.contains("Start a swarm on"))
    );
}

#[test]
fn the_event_log_prints_each_event_with_its_paths() {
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
    printed(&mut session);
    submit(&mut session, "/log");
    assert_eq!(
        printed(&mut session),
        [
            "".to_owned(),
            "> /log".to_owned(),
            format!("◆ {name} write refused"),
            "  ⎿  src/lib.rs +2 more".to_owned(),
            "◆ session liveness observed".to_owned()
        ]
    );
}

#[test]
fn the_feed_tells_the_story_in_words_and_keeps_the_rest_in_the_log() {
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    let event = |seq, kind, session: &str, peer: Option<&str>| {
        let mut row = DashboardEvent::new(
            seq,
            kind,
            Some(session),
            Some("w"),
            Some(5),
            vec!["src/theme.css".into(), "src/theme.css".into()],
        );
        row.peer_session_id = peer.map(str::to_owned);
        row
    };
    session.feed(&[
        event(1, "session_registered", "codex.two", None),
        event(2, "briefing_delivered", "codex.two", None),
        event(3, "lease_granted", "claude-code.one", None),
        event(4, "write_refused", "codex.two", Some("claude-code.one")),
        event(5, "write_refused", "codex.two", Some("claude-code.one")),
        event(6, "context_added", "codex.two", None),
        event(7, "lease_granted", "codex.two", None),
    ]);
    assert_eq!(
        printed(&mut session),
        [
            "◆ Codex joined",
            "◆ Claude Code 1 working on src/theme.css",
            "◆ Codex is waiting: Claude Code 1 is editing src/theme.css",
            "◆ Codex resumed on src/theme.css",
        ]
    );
    submit(&mut session, "/log");
    let log = printed(&mut session);
    assert!(
        log.contains(&"◆ Codex context added".to_owned()),
        "{log:#?}"
    );
    assert_eq!(log.iter().filter(|row| row.contains("◆ ")).count(), 7);
}

fn refusal_event(
    seq: u64,
    path: &str,
    peer: Option<&str>,
    kind: langspan_core::RefusalKind,
) -> DashboardEvent {
    let mut row = DashboardEvent::new(
        seq,
        "write_refused",
        Some("codex.two"),
        Some("w"),
        Some(5),
        vec![path.into()],
    );
    row.peer_session_id = peer.map(str::to_owned);
    row.refusal = Some(kind);
    row
}

fn grant(seq: u64, path: &str) -> DashboardEvent {
    DashboardEvent::new(
        seq,
        "lease_granted",
        Some("codex.two"),
        Some("w"),
        Some(5),
        vec![path.into()],
    )
}

#[test]
fn a_stale_read_says_reread_and_a_held_file_says_who_holds_it() {
    use langspan_core::RefusalKind::{Conflict, StaleBase};
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    session.feed(&[
        refusal_event(1, "src/theme.css", None, StaleBase),
        grant(2, "src/theme.css"),
        refusal_event(3, "src/app.css", Some("claude-code.one"), Conflict),
    ]);
    assert_eq!(
        printed(&mut session),
        [
            "◆ Codex must reread src/theme.css: it changed since its last read",
            "◆ Codex resumed on src/theme.css",
            "◆ Codex is waiting: Claude Code 1 is editing src/app.css",
        ]
    );
}

#[test]
fn unread_lines_say_reread_even_after_their_author_released_the_file() {
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    let released = DashboardEvent::new(
        1,
        "lease_completed",
        Some("claude-code.one"),
        Some("w"),
        Some(5),
        vec!["src/theme.css".into()],
    );
    session.feed(&[
        released,
        refusal_event(
            2,
            "src/theme.css",
            Some("claude-code.one"),
            langspan_core::RefusalKind::UnreadLines,
        ),
    ]);
    assert_eq!(
        printed(&mut session),
        ["◆ Codex must reread src/theme.css: Claude Code 1 changed lines it has not read"]
    );
}

#[test]
fn a_swarm_member_registering_and_joining_reads_as_one_arrival() {
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    let event = |seq, kind: &str, who: &str| {
        DashboardEvent::new(seq, kind, Some(who), Some("w"), Some(5), Vec::new())
    };
    session.feed(&[
        event(1, "session_registered", "claude-code.one"),
        event(2, "swarm_member_joined", "claude-code.one"),
        event(3, "session_registered", "codex.two"),
        event(4, "headless_member_joined", "codex.two"),
        event(5, "session_registered", "claude-code.three"),
    ]);
    assert_eq!(
        printed(&mut session),
        [
            "◆ Claude Code 1 joined",
            "◆ Codex joined",
            "◆ Claude Code 2 joined",
        ]
    );
}

#[test]
fn a_session_liveness_row_stays_in_the_log_and_off_the_feed() {
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    session.feed(&[DashboardEvent::new(
        1,
        "session_liveness_observed",
        Some("claude-code.one"),
        Some("w"),
        Some(5),
        Vec::new(),
    )]);
    assert!(printed(&mut session).is_empty());
    submit(&mut session, "/log");
    let log = printed(&mut session);
    assert!(
        log.contains(&"◆ Claude Code 1 session liveness observed".to_owned()),
        "{log:#?}"
    );
}

#[test]
fn a_grant_on_another_file_does_not_resume_the_refused_edit() {
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    session.feed(&[
        refusal_event(
            1,
            "src/a.css",
            Some("claude-code.one"),
            langspan_core::RefusalKind::Conflict,
        ),
        grant(2, "src/b.css"),
        grant(3, "src/a.css"),
    ]);
    assert_eq!(
        printed(&mut session),
        [
            "◆ Codex is waiting: Claude Code 1 is editing src/a.css",
            "◆ Codex working on src/b.css",
            "◆ Codex resumed on src/a.css",
        ]
    );
}

#[test]
fn a_retry_refused_for_another_reason_says_the_new_reason() {
    use langspan_core::RefusalKind::{Conflict, UnreadLines};
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    let released = DashboardEvent::new(
        2,
        "lease_completed",
        Some("claude-code.one"),
        Some("w"),
        Some(5),
        vec!["src/theme.css".into()],
    );
    session.feed(&[
        refusal_event(1, "src/theme.css", Some("claude-code.one"), Conflict),
        released,
        refusal_event(3, "src/theme.css", Some("claude-code.one"), UnreadLines),
        grant(4, "src/theme.css"),
    ]);
    assert_eq!(
        printed(&mut session),
        [
            "◆ Codex is waiting: Claude Code 1 is editing src/theme.css",
            "◆ Codex must reread src/theme.css: Claude Code 1 changed lines it has not read",
            "◆ Codex resumed on src/theme.css",
        ]
    );
}

#[test]
fn a_held_landing_or_rename_is_not_a_file_wait() {
    use langspan_core::RefusalKind::{LandingHeld, RenameHeld};
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    session.feed(&[
        refusal_event(1, "src/theme.css", None, LandingHeld),
        grant(2, "src/theme.css"),
        refusal_event(3, "src/app.rs", Some("claude-code.one"), RenameHeld),
        grant(4, "src/app.rs"),
    ]);
    assert_eq!(
        printed(&mut session),
        [
            "◆ Codex's landing is held: the integration branch is red",
            "◆ Codex working on src/theme.css",
            "◆ Codex's rename in src/app.rs is held: Claude Code 1 still uses that name",
            "◆ Codex working on src/app.rs",
        ]
    );
}

#[test]
fn slash_why_says_a_refused_edit_must_reread_until_its_grant() {
    let (mut session, _) = recording_with(dupes());
    let stale = |path: &str| Some((langspan_core::CollisionKind::Stale, path.to_owned()));
    session.app.fixtures[0].workers[1].live.collision = stale("src/theme.css");
    session.feed(&[refusal_event(
        1,
        "src/theme.css",
        None,
        langspan_core::RefusalKind::StaleBase,
    )]);
    printed(&mut session);
    submit(&mut session, "/why Codex");
    assert_eq!(
        printed(&mut session),
        [
            "",
            "> /why Codex",
            "◆ Codex must reread src/theme.css: it changed since its last read."
        ]
    );
    session.app.fixtures[0].workers[1].live.collision = None;
    session.feed(&[grant(2, "src/theme.css")]);
    printed(&mut session);
    submit(&mut session, "/why Codex");
    assert_eq!(
        printed(&mut session),
        ["", "> /why Codex", "◆ Codex isn't waiting."]
    );
    let long = format!("src/{}.css", "a".repeat(200));
    session.app.fixtures[0].workers[1].live.collision = stale(&long);
    session.feed(&[refusal_event(
        3,
        &long,
        None,
        langspan_core::RefusalKind::StaleBase,
    )]);
    session.scrollback(60);
    submit(&mut session, "/why Codex");
    let rows = text(&session.scrollback(60), 60);
    let answer = rows[2..].concat();
    assert!(rows.len() - 2 <= 3, "{rows:#?}");
    for words in [
        "Codex must reread",
        ".css",
        "it changed since its last read.",
    ] {
        assert!(answer.contains(words), "{rows:#?}");
    }
}

fn holding(paths: &[&str]) -> App {
    let mut app = dupes();
    let holder = &mut app.fixtures[0].workers[0];
    holder.live.live = true;
    holder.live.leases = paths.iter().map(|path| (*path).to_owned()).collect();
    let waiter = &mut app.fixtures[0].workers[1];
    waiter.wait = Some(crate::tui::Wait {
        owner: 0,
        relation: crate::tui::Relation::SameFile,
    });
    waiter.live.file = paths.first().map(|path| (*path).to_owned());
    app
}

#[test]
fn slash_why_stops_naming_a_holder_that_released_and_the_grant_still_resumes() {
    let (mut session, _) = recording_with(holding(&["src/theme.css"]));
    session.feed(&[refusal_event(
        1,
        "src/theme.css",
        Some("claude-code.one"),
        langspan_core::RefusalKind::Conflict,
    )]);
    printed(&mut session);
    submit(&mut session, "/why Codex");
    assert_eq!(
        printed(&mut session)[2],
        "◆ Codex is waiting: Claude Code 1 is editing src/theme.css."
    );
    session.app.fixtures[0].workers[0].live.leases.clear();
    session.app.fixtures[0].workers[1].wait = None;
    submit(&mut session, "/why Codex");
    let shown = printed(&mut session);
    assert_eq!(shown[2..], ["◆ Codex isn't waiting."], "{shown:#?}");
    session.feed(&[grant(2, "src/theme.css")]);
    assert_eq!(printed(&mut session), ["◆ Codex resumed on src/theme.css"]);
}

#[test]
fn a_refusal_names_only_the_files_its_holder_holds() {
    let two = || {
        let mut row = DashboardEvent::new(
            1,
            "write_refused",
            Some("codex.two"),
            Some("w"),
            Some(5),
            vec!["src/theme.css".into(), "src/unused.css".into()],
        );
        row.peer_session_id = Some("claude-code.one".into());
        row.refusal = Some(langspan_core::RefusalKind::Conflict);
        row
    };
    let (mut session, _) = recording_with(holding(&["src/theme.css"]));
    printed(&mut session);
    session.feed(&[two()]);
    assert_eq!(
        printed(&mut session),
        ["◆ Codex is waiting: Claude Code 1 is editing src/theme.css"]
    );
    submit(&mut session, "/why Codex");
    assert_eq!(
        printed(&mut session)[2..],
        [
            "◆ Codex is waiting: Claude Code 1 is editing src/theme.css.",
            "  ⎿  It resumes when that edit finishes."
        ]
    );
    let (mut unknown, _) = recording_with(dupes());
    printed(&mut unknown);
    unknown.feed(&[two()]);
    assert_eq!(
        printed(&mut unknown),
        ["◆ Codex is waiting: Claude Code 1 is editing one of src/theme.css, src/unused.css"]
    );
}

#[test]
fn a_grant_or_refusal_on_only_ignored_paths_prints_nothing() {
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    let bare = |seq, kind| {
        DashboardEvent::new(seq, kind, Some("codex.two"), Some("w"), Some(5), Vec::new())
    };
    session.feed(&[bare(1, "lease_granted"), bare(2, "write_refused")]);
    assert!(printed(&mut session).is_empty());
}

#[test]
fn an_agent_missing_from_the_snapshot_reads_as_an_agent_not_its_id() {
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    let row =
        |seq, kind, paths| DashboardEvent::new(seq, kind, Some("f1e66ebf"), None, None, paths);
    session.feed(&[
        row(1, "session_registered", vec![]),
        row(2, "lease_granted", vec!["src/a.css".into()]),
    ]);
    assert_eq!(
        printed(&mut session),
        ["◆ An agent joined", "◆ An agent working on src/a.css"]
    );
}

#[test]
fn slash_why_keeps_a_long_member_name_answer_within_three_rows_at_60_columns() {
    let mut app = dupes();
    app.fixtures[0].workers[0].live.name = Some(format!("dark-mode-{}", "x".repeat(118)));
    app.fixtures[0].workers[1].live.file = Some("src/theme.css".into());
    app.fixtures[0].workers[1].wait = Some(crate::tui::Wait {
        owner: 0,
        relation: crate::tui::Relation::SameFile,
    });
    let (mut session, _) = recording_with(app);
    session.scrollback(60);
    submit(&mut session, "/why Codex");
    let rows = text(&session.scrollback(60), 60);
    let answer = rows[2..]
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(rows.len() - 2 <= 3, "{rows:#?}");
    for words in ["dark-mode-", "is editing src/theme.css", "It resumes"] {
        assert!(answer.contains(words), "{rows:#?}");
    }
}

#[test]
fn a_recorded_landing_without_a_session_reaches_the_feed() {
    let line = r#"{"type":"landed","landing":{"landing_id":"land","workspace_id":"work","onto":"main","commit_oid":"3333333333333333333333333333333333333333","tree_oid":"1111111111111111111111111111111111111111","inputs":[],"check_id":"check-1"}}"#;
    let event = serde_json::from_str(line).expect("landed event");
    let page = crate::dashboard::feed_page(0, &[langspan_core::RecordedEvent { seq: 80, event }]);
    assert_eq!(page.events[0].session_id, None);
    let (mut session, _) = recording_with(dupes());
    printed(&mut session);
    session.feed(&page.events);
    assert_eq!(printed(&mut session), ["◆ Landed on main"]);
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
            "◆ Breaking change prevented",
            "  ⎿  Codex paused on cli/status.rs while Claude Code updates UnixMs in core"
        ]
    );
    let row = live(&session, 100)
        .into_iter()
        .find(|row| row.contains("Codex"))
        .expect("agents row");
    assert!(row.contains("◐ Codex waiting"), "{row}");
}

fn named(agents: &[(&'static str, &str, State)]) -> App {
    let workers = (agents.iter().enumerate())
        .map(|(id, (name, session, state))| {
            let mut worker = fixtures::worker(id, 0, *state, 0, 0);
            worker.name = name;
            worker.session = (*session).into();
            worker
        })
        .collect();
    App {
        fixtures: vec![fixtures::fixture("named", 0, 0, 0, workers)],
        fixture: 0,
        ..App::default()
    }
}

fn dupes() -> App {
    named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Moving),
        ("Claude Code", "claude-code.three", State::Moving),
    ])
}

#[test]
fn twenty_agents_batch_the_feed_and_scroll_the_full_roster() {
    let hosts = ["Claude Code", "Codex", "Grok Build", "Antigravity"];
    let workers: Vec<_> = (0..20)
        .map(|at| {
            let mut worker = fixtures::worker(at, 0, State::Moving, 0, 0);
            worker.name = hosts[at % hosts.len()];
            worker.harness = at % hosts.len();
            worker
        })
        .collect();
    let events = |kind: &str| {
        workers
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let mut paths = vec![format!("src/{i}.rs")];
                if i < 3 {
                    paths.push(format!("extra/{i}.rs"));
                }
                DashboardEvent::new(
                    i as u64,
                    kind,
                    Some(&w.session),
                    Some("work"),
                    Some(1),
                    paths,
                )
            })
            .collect::<Vec<_>>()
    };
    let mut session = Session::open(Some((Default::default(), workers.clone())), [false; 5]);
    session.feed(&events("session_registered"));
    session.feed(&events("lease_granted"));
    session.feed(&events("write_refused")[..3]);
    assert_eq!(
        printed(&mut session),
        [
            "◆ 20 agents joined: 5 each of Claude Code, Codex, Grok Build, and Antigravity",
            "◆ 20 agents working across 23 files",
            "◆ 3 agents waiting on files others are editing · /why for each",
        ]
    );
    submit(&mut session, "/status");
    let page = |s: &Session| text(&s.visible_lines(80, 24), 80);
    let first = page(&session);
    assert!(first[0].starts_with("● Claude Code 1  "));
    assert!(first[3].starts_with("● Antigravity 1  windows/retry.rs"));
    assert!(!first.iter().any(|row| row.contains("Antigravity 5")));
    press(&mut session, KeyCode::PageDown);
    assert!(page(&session)[18].starts_with("● Antigravity 5  src/lib.rs"));
    press(&mut session, KeyCode::Up);
    assert_eq!(page(&session), first);
}

fn asked(session: &Session, calls: &Calls, shown: &[String]) -> String {
    assert!(calls.lock().expect("calls").is_empty(), "{shown:#?}");
    let workers = &session.app.data().workers;
    let head = (shown.iter())
        .find_map(|row| {
            let head = row.strip_prefix("◆ ")?;
            head.strip_suffix(" isn't waiting.")
                .or_else(|| head.split_once(" is ").map(|(name, _)| name))
        })
        .unwrap_or_else(|| panic!("no /why answer in {shown:#?}"));
    let at = (labels(workers).iter().position(|label| label == head)).expect("a named agent");
    workers[at].session.clone()
}

#[test]
fn up_into_the_agents_row_then_enter_asks_why_for_the_second_duplicate() {
    let (mut session, calls) = recording_with(dupes());
    for key in [KeyCode::Up, KeyCode::Right, KeyCode::Right, KeyCode::Right] {
        press(&mut session, key);
    }
    press(&mut session, KeyCode::Enter);
    session.settle();
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), "claude-code.three");
    assert!(shown.contains(&"> /why Claude Code 2".to_owned()));
}

#[test]
fn arrows_pick_an_agent_after_slash_why_and_enter_runs_its_brief() {
    let (mut session, calls) = recording_with(dupes());
    for c in "/why claude".chars() {
        press(&mut session, KeyCode::Char(c));
    }
    press(&mut session, KeyCode::Down);
    press(&mut session, KeyCode::Down);
    let shown = live(&session, 80);
    assert!(
        shown.contains(&"  /why Claude Code 1".to_owned()),
        "{shown:#?}"
    );
    assert!(
        shown.contains(&"❯ /why Claude Code 2".to_owned()),
        "{shown:#?}"
    );
    press(&mut session, KeyCode::Tab);
    assert_eq!(session.input, "/why Claude Code 2");
    press(&mut session, KeyCode::Enter);
    session.settle();
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), "claude-code.three");
}

#[test]
fn enter_on_an_agent_that_needs_you_opens_that_agents_pane() {
    let mut app = named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Hold),
    ]);
    for (at, pane) in ["%1", "%2"].into_iter().enumerate() {
        app.fixtures[0].workers[at].live.pane = Some(("s1".into(), pane.into()));
    }
    let opened: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let seen = Arc::clone(&opened);
    let (session, calls) = recording_with(app);
    let mut session = session.with_opener(Arc::new(move |swarm: &str, pane: &str| {
        seen.lock()
            .expect("opened")
            .push((swarm.into(), pane.into()));
        Item::new(Tone::Good, "Opened its pane")
    }));
    let shown = printed(&mut session);
    assert!(
        shown
            .iter()
            .any(|row| row.contains("↑ then Enter opens Codex · /why Codex shows why")),
        "{shown:#?}"
    );
    for key in [KeyCode::Up, KeyCode::Right, KeyCode::Enter] {
        press(&mut session, key);
    }
    session.settle();
    assert_eq!(
        *opened.lock().expect("opened"),
        [("s1".to_owned(), "%2".to_owned())]
    );
    assert!(calls.lock().expect("calls").is_empty());
    for key in [KeyCode::Up, KeyCode::Left, KeyCode::Enter] {
        press(&mut session, key);
    }
    session.settle();
    assert_eq!(opened.lock().expect("opened").len(), 1);
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), "claude-code.one");
}

fn waiting_second() -> App {
    let mut app = named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Hold),
    ]);
    for (at, pane) in ["%1", "%2"].into_iter().enumerate() {
        app.fixtures[0].workers[at].live.pane = Some(("s1".into(), pane.into()));
    }
    app
}

#[test]
fn the_keys_the_needs_you_hint_names_open_the_waiting_agent_in_the_second_slot() {
    let opened: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&opened);
    let (session, calls) = recording_with(waiting_second());
    let mut session = session.with_opener(Arc::new(move |_: &str, pane: &str| {
        seen.lock().expect("opened").push(pane.into());
        Item::new(Tone::Good, "Opened its pane")
    }));
    let shown = printed(&mut session);
    let keys = shown
        .iter()
        .filter_map(|row| {
            let row = row.trim_start().trim_start_matches('⎿').trim_start();
            row.split_once(" then Enter opens Codex")
                .map(|(keys, _)| keys)
        })
        .next()
        .unwrap_or_else(|| panic!("{shown:#?}"))
        .to_owned();
    for key in keys.split_whitespace() {
        let code = match key {
            "↑" => KeyCode::Up,
            "→" => KeyCode::Right,
            other => panic!("unexpected key {other} in {keys}"),
        };
        press(&mut session, code);
    }
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert_eq!(*opened.lock().expect("opened"), ["%2"]);
    assert!(calls.lock().expect("calls").is_empty());
}

#[test]
fn a_refresh_between_picking_an_agent_and_enter_keeps_the_picked_agent() {
    let (mut session, calls) = recording_with(named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Moving),
        ("Grok Build", "grok.three", State::Moving),
    ]));
    let without = |session: &Session, gone: &str| {
        let workers = (session.app.data().workers.iter())
            .filter(|worker| worker.session != gone)
            .cloned()
            .collect();
        Some((langspan_core::StateSummary::default(), workers))
    };
    press(&mut session, KeyCode::Up);
    press(&mut session, KeyCode::Right);
    let refreshed = without(&session, "claude-code.one");
    session.set_live(refreshed);
    press(&mut session, KeyCode::Enter);
    session.settle();
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), "codex.two");
    press(&mut session, KeyCode::Up);
    press(&mut session, KeyCode::Right);
    let refreshed = without(&session, "grok.three");
    session.set_live(refreshed);
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert!(printed(&mut session).is_empty());
    assert!(calls.lock().expect("calls").is_empty());
}

fn without(
    session: &Session,
    gone: &str,
) -> Option<(langspan_core::StateSummary, Vec<crate::tui::model::Worker>)> {
    let workers = (session.app.data().workers.iter())
        .filter(|worker| worker.session != gone)
        .cloned()
        .collect();
    Some((langspan_core::StateSummary::default(), workers))
}

#[test]
fn a_refresh_before_the_first_key_keeps_the_needs_you_keys_on_the_waiting_agent() {
    let mut app = named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Hold),
        ("Grok Build", "grok.three", State::Moving),
    ]);
    for (at, pane) in ["%1", "%2", "%3"].into_iter().enumerate() {
        app.fixtures[0].workers[at].live.pane = Some(("s1".into(), pane.into()));
    }
    let opened: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&opened);
    let (session, calls) = recording_with(app);
    let mut session = session.with_opener(Arc::new(move |_: &str, pane: &str| {
        seen.lock().expect("opened").push(pane.into());
        Item::new(Tone::Good, "Opened its pane")
    }));
    let shown = printed(&mut session);
    let keys = shown
        .iter()
        .find_map(|row| {
            let row = row.trim_start().trim_start_matches('⎿').trim_start();
            row.split_once(" then Enter opens Codex")
                .map(|(keys, _)| keys.to_owned())
        })
        .unwrap_or_else(|| panic!("{shown:#?}"));
    let refreshed = without(&session, "claude-code.one");
    session.set_live(refreshed);
    for key in keys.split_whitespace() {
        let code = match key {
            "↑" => KeyCode::Up,
            "→" => KeyCode::Right,
            other => panic!("unexpected key {other} in {keys}"),
        };
        press(&mut session, code);
    }
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert_eq!(*opened.lock().expect("opened"), ["%2"]);
    assert!(calls.lock().expect("calls").is_empty());
}

#[test]
fn two_waiting_agents_each_keep_the_keys_their_needs_you_line_names() {
    let mut app = named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Moving),
        ("Grok Build", "grok.three", State::Hold),
    ]);
    for (at, pane) in ["%1", "%2", "%3"].into_iter().enumerate() {
        app.fixtures[0].workers[at].live.pane = Some(("s1".into(), pane.into()));
    }
    let opened: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&opened);
    let (session, calls) = recording_with(app);
    let mut session = session.with_opener(Arc::new(move |_: &str, pane: &str| {
        seen.lock().expect("opened").push(pane.into());
        Item::new(Tone::Good, "Opened its pane")
    }));
    let shown = printed(&mut session);
    let keys = shown
        .iter()
        .find_map(|row| {
            let row = row.trim_start().trim_start_matches('⎿').trim_start();
            row.split_once(" then Enter opens Grok Build")
                .map(|(keys, _)| keys.to_owned())
        })
        .unwrap_or_else(|| panic!("{shown:#?}"));
    let mut workers = session.app.data().workers.clone();
    workers[1].state = State::Hold;
    session.set_live(Some((langspan_core::StateSummary::default(), workers)));
    let shown = printed(&mut session);
    assert!(
        shown
            .iter()
            .any(|row| row.contains("↑ then ← → to Codex, Enter opens it")),
        "{shown:#?}"
    );
    assert!(
        !shown.iter().any(|row| row.contains("Enter opens Codex")),
        "{shown:#?}"
    );
    let refreshed = without(&session, "claude-code.one");
    session.set_live(refreshed);
    for key in keys.split_whitespace() {
        assert_eq!(key, "↑", "{keys}");
        press(&mut session, KeyCode::Up);
    }
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert_eq!(*opened.lock().expect("opened"), ["%3"]);
    for key in [KeyCode::Up, KeyCode::Left, KeyCode::Enter] {
        press(&mut session, key);
    }
    session.settle();
    assert_eq!(*opened.lock().expect("opened"), ["%3", "%2"]);
    assert!(calls.lock().expect("calls").is_empty());
}

#[test]
fn a_needs_you_line_printed_after_the_promised_agent_drops_out_names_the_keys_up_takes() {
    let mut app = named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Hold),
        ("Grok Build", "grok.three", State::Moving),
    ]);
    for (at, pane) in ["%1", "%2", "%3"].into_iter().enumerate() {
        app.fixtures[0].workers[at].live.pane = Some(("s1".into(), pane.into()));
    }
    let opened: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&opened);
    let (session, calls) = recording_with(app);
    let mut session = session.with_opener(Arc::new(move |_: &str, pane: &str| {
        seen.lock().expect("opened").push(pane.into());
        Item::new(Tone::Good, "Opened its pane")
    }));
    let latest = |shown: &[String], name: &str| {
        (shown.iter().rev())
            .find(|row| {
                row.contains(&format!("Enter opens {name}"))
                    || row.contains(&format!("to {name}, Enter"))
            })
            .and_then(|row| row.trim_start().trim_start_matches('⎿').split(" · ").next())
            .map(|keys| keys.trim().to_owned())
            .unwrap_or_else(|| panic!("{shown:#?}"))
    };
    let shown = printed(&mut session);
    assert_eq!(latest(&shown, "Codex"), "↑ then Enter opens Codex");
    let set = |session: &mut Session, at: usize, state: State| {
        let mut workers = session.app.data().workers.clone();
        workers[at].state = state;
        session.set_live(Some((langspan_core::StateSummary::default(), workers)));
    };
    set(&mut session, 1, State::Moving);
    set(&mut session, 1, State::Hold);
    let shown = printed(&mut session);
    assert_eq!(latest(&shown, "Codex"), "↑ then Enter opens Codex");
    press(&mut session, KeyCode::Up);
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert_eq!(*opened.lock().expect("opened"), ["%2"]);
    set(&mut session, 2, State::Hold);
    let shown = printed(&mut session);
    assert_eq!(
        latest(&shown, "Grok Build"),
        "↑ then ← → to Grok Build, Enter opens it"
    );
    let refreshed = without(&session, "codex.two");
    session.set_live(refreshed);
    let shown = printed(&mut session);
    assert_eq!(
        latest(&shown, "Grok Build"),
        "↑ then Enter opens Grok Build"
    );
    press(&mut session, KeyCode::Up);
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert_eq!(*opened.lock().expect("opened"), ["%2", "%3"]);
    assert!(calls.lock().expect("calls").is_empty());
}

#[test]
fn a_picked_agent_with_a_long_path_keeps_its_highlighted_name_at_sixty_columns() {
    let mut app = named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Moving),
        ("Grok Build", "grok.three", State::Moving),
        ("Antigravity", "antigravity.four", State::Moving),
        ("Cursor", "cursor.five", State::Moving),
    ]);
    app.fixtures[0].workers[2].live.file = Some(format!("src/{}/edit.rs", "deep".repeat(13)));
    let (mut session, calls) = recording_with(app);
    for key in [KeyCode::Up, KeyCode::Right, KeyCode::Right] {
        press(&mut session, key);
    }
    let highlighted: Vec<String> = (session.live_lines(60).iter())
        .flat_map(|line| line.spans.iter())
        .filter(|span| (span.style.add_modifier).contains(ratatui::style::Modifier::REVERSED))
        .map(|span| span.content.trim().to_owned())
        .collect();
    assert_eq!(highlighted, ["Grok Build"], "{:#?}", live(&session, 60));
    assert!(
        live(&session, 60).iter().all(|row| super::width(row) <= 60),
        "{:#?}",
        live(&session, 60)
    );
    press(&mut session, KeyCode::Enter);
    session.settle();
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), "grok.three");
}

#[test]
fn a_refresh_keeps_the_highlighted_why_choice_on_its_agent() {
    let (mut session, calls) = recording_with(named(&[
        ("Claude Code", "claude-code.one", State::Moving),
        ("Codex", "codex.two", State::Moving),
        ("Grok Build", "grok.three", State::Moving),
    ]));
    for c in "/why ".chars() {
        press(&mut session, KeyCode::Char(c));
    }
    press(&mut session, KeyCode::Down);
    press(&mut session, KeyCode::Down);
    assert!(
        live(&session, 80).contains(&"❯ /why Codex".to_owned()),
        "{:#?}",
        live(&session, 80)
    );
    let refreshed = without(&session, "claude-code.one");
    session.set_live(refreshed);
    press(&mut session, KeyCode::Enter);
    session.settle();
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), "codex.two");
}

#[test]
fn a_picked_agent_past_the_row_edge_stays_on_screen_at_sixty_columns() {
    let app = App {
        fixture: (fixtures::all().iter())
            .position(|fixture| fixture.name == "steady-swarm")
            .expect("steady-swarm"),
        ..App::default()
    };
    let (mut session, calls) = recording_with(app);
    for key in [KeyCode::Up, KeyCode::Right, KeyCode::Right] {
        press(&mut session, key);
    }
    let third = labels(&session.app.data().workers).swap_remove(2);
    let wanted = session.app.data().workers[2].session.clone();
    let shown = live(&session, 60);
    assert!(
        shown.iter().any(|row| row.contains(&format!(" {third} "))),
        "{shown:#?}"
    );
    assert!(
        shown.iter().all(|row| super::width(row) <= 60),
        "{shown:#?}"
    );
    press(&mut session, KeyCode::Enter);
    session.settle();
    let shown = printed(&mut session);
    assert_eq!(asked(&session, &calls, &shown), wanted);
}

#[test]
fn a_stalled_pane_opener_leaves_typing_and_ctrl_c_responsive() {
    let (release, stalled) = std::sync::mpsc::channel::<()>();
    let stalled = Mutex::new(stalled);
    let (session, _) = recording_with(waiting_second());
    let mut session = session.with_opener(Arc::new(move |_: &str, _: &str| {
        let _ = (stalled.lock().expect("stalled")).recv_timeout(std::time::Duration::from_secs(3));
        Item::new(Tone::Good, "Opened its pane")
    }));
    printed(&mut session);
    press(&mut session, KeyCode::Up);
    press(&mut session, KeyCode::Right);
    let started = std::time::Instant::now();
    press(&mut session, KeyCode::Enter);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "Enter waited {:?} on the pane opener",
        started.elapsed()
    );
    press(&mut session, KeyCode::Char('/'));
    assert_eq!(session.input, "/");
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(matches!(session.key(ctrl_c), Effect::Stay));
    let quit = session.key(ctrl_c);
    assert!(matches!(quit, Effect::Quit));
    let _ = release.send(());
    session.settle();
    assert!(printed(&mut session).contains(&"◆ Opened its pane".to_owned()));
}

#[test]
fn ctrl_c_once_asks_for_a_second_press_at_80x24_and_120x40() {
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    for palette in [Palette::color(), Palette::no_color()] {
        let (mut session, _) = recording_with(App {
            palette,
            ..App::default()
        });
        assert!(matches!(session.key(ctrl_c), Effect::Stay));
        for (width, height, pad, row) in [(80_u16, 24_u16, 35, 23_u16), (120, 40, 75, 39)] {
            let mut terminal = crate::cli::setup::front::launch_terminal(
                ratatui::backend::TestBackend::new(width, height),
            )
            .unwrap();
            crate::cli::setup::front::draw_inline(&mut terminal, &session, &mut Vec::new())
                .unwrap();
            let buffer = terminal.backend().buffer();
            let status: String = (0..width).map(|x| buffer[(x, row)].symbol()).collect();
            assert_eq!(
                status,
                format!(
                    "  Press Ctrl-C again to exit{}? for shortcuts  ",
                    " ".repeat(pad)
                )
            );
            let colored = buffer[(2, row)].fg != Color::Reset;
            assert!(!colored, "{width}x{height}");
            assert!(
                buffer[(2, row)]
                    .modifier
                    .contains(ratatui::style::Modifier::DIM)
            );
        }
        press(&mut session, KeyCode::Char('a'));
        let rows = text(&session.live_lines(80), 80);
        assert!(!rows.concat().contains("Press Ctrl-C again"), "{rows:#?}");
        assert!(matches!(session.key(ctrl_c), Effect::Stay));
        assert!(matches!(session.key(ctrl_c), Effect::Quit));
    }
}

#[test]
fn ctrl_d_with_a_draft_keeps_the_draft_and_stays_open() {
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let (mut session, _) = recording_with(App::default());
    press(&mut session, KeyCode::Char('a'));
    assert!(matches!(session.key(ctrl_d), Effect::Stay));
    assert_eq!(session.input, "a");
    press(&mut session, KeyCode::Backspace);
    assert!(matches!(session.key(ctrl_d), Effect::Quit));
}

fn connect_attempt(session: &mut Session, output: &str, end: Progress) -> Vec<String> {
    assert!(matches!(press(session, KeyCode::Enter), Effect::Install));
    let output = output.to_owned();
    session.begin_install(move |tx| {
        let _ = tx.send(Progress::Output(vec![output]));
        let _ = tx.send(end);
    });
    let mut shown = Vec::new();
    for _ in 0..400 {
        session.tick();
        shown.extend(printed(session));
        if !shown.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    shown
}

#[test]
fn a_long_install_still_prints_the_failure_reason() {
    let mut session = Session::goal_dialog([false, true, false, false, false]);
    let output = (0..14)
        .map(|index| format!("Wrote ~/file{index}."))
        .collect::<Vec<_>>()
        .join("\n");
    let shown = connect_attempt(
        &mut session,
        &output,
        Progress::Failed("Background sync did not start.".into()),
    )
    .join("\n");
    assert!(shown.contains("◆ Could not connect"), "{shown}");
    assert!(shown.contains("Wrote ~/file0."), "{shown}");
    assert!(shown.contains("… +3 lines"), "{shown}");
    assert!(shown.contains("Background sync did not start."), "{shown}");
}

#[test]
fn a_failed_connect_prints_its_output_and_a_retry_prints_only_its_own() {
    let mut session = Session::goal_dialog([false, true, false, false, false]);
    let failed = connect_attempt(
        &mut session,
        "first attempt wrote nothing",
        Progress::Failed("Background sync did not start.".into()),
    )
    .join("\n");
    assert!(failed.starts_with("◆ Could not connect"), "{failed}");
    assert!(failed.contains("first attempt wrote nothing"), "{failed}");
    assert!(
        failed.contains("Background sync did not start."),
        "{failed}"
    );
    let connected = connect_attempt(
        &mut session,
        "second attempt saved Codex hooks",
        Progress::Finished(vec![(1, 2)], None),
    )
    .join("\n");
    assert!(connected.starts_with("◆ Connected Codex"), "{connected}");
    assert!(
        connected.contains("second attempt saved Codex hooks"),
        "{connected}"
    );
    assert!(!connected.contains("first attempt"), "{connected}");
}

const SESSIONS: [&str; 4] = ["claude-code.a1", "codex.b2", "grok.c3", "antigravity.d4"];

fn refusal() -> Outcome {
    conflict(SESSIONS[0], "core/clock.rs", "cli/status.rs", "UnixMs")
}

fn conflict(holder: &str, holder_scope: &str, requested_scope: &str, symbol: &str) -> Outcome {
    Outcome::SemanticConflict {
        semantic_status: Some(SemanticStatus::Warm),
        holder_session_id: holder.into(),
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

fn swarm_with(edit: impl FnOnce(&mut Vec<crate::tui::model::Worker>)) -> App {
    let mut workers: Vec<_> = ["Claude Code", "Codex", "Grok Build", "Antigravity"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| {
            let mut worker = fixtures::worker(id, id % 3, State::Moving, 0, 1200);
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

#[test]
fn an_unresolvable_semantic_conflict_leaves_every_agent_unchanged() {
    for outcome in [
        conflict(SESSIONS[0], "core/other.rs", "cli/status.rs", "UnixMs"),
        conflict(SESSIONS[0], "core/clock.rs", "cli/missing.rs", "UnixMs"),
        conflict(SESSIONS[0], "core/clock.rs", "cli/status.rs", "Clock"),
        conflict(SESSIONS[0], "core/clock.rs", "core/clock.rs", "UnixMs"),
        Outcome::Holders {
            holders: Vec::new(),
        },
    ] {
        let mut app = swarm_with(|_| {});
        let before = app.data().clone();
        assert!(
            !semantic_conflict(&mut app, SESSIONS[1], &outcome),
            "{outcome:?}"
        );
        assert_eq!(app.data(), &before, "{outcome:?}");
    }
}

#[test]
fn a_semantic_conflict_resolves_both_ends_by_session_not_by_file() {
    let mut app = swarm_with(|workers| workers[2].file = "cli/status.rs");
    assert!(semantic_conflict(&mut app, SESSIONS[2], &refusal()));
    let workers = &app.data().workers;
    assert_eq!(workers[1].wait, None);
    assert_eq!(workers[1].state, State::Moving);
    assert_eq!(workers[2].state, State::Waiting);
    assert_eq!(workers[2].wait.map(|w| w.owner), Some(0));
    assert!(
        app.data()
            .notice
            .as_deref()
            .is_some_and(|text| text.starts_with("Breaking change prevented: Grok Build paused")),
        "{:?}",
        app.data().notice
    );
    for (requester, holder) in [(SESSIONS[3], SESSIONS[0]), (SESSIONS[1], "claude-code.z9")] {
        let mut app = swarm_with(|_| {});
        let before = app.data().clone();
        let outcome = conflict(holder, "core/clock.rs", "cli/status.rs", "UnixMs");
        assert!(
            !semantic_conflict(&mut app, requester, &outcome),
            "{requester} {holder}"
        );
        assert_eq!(app.data(), &before, "{requester} {holder}");
    }
}

#[test]
fn a_semantic_conflict_never_hides_an_agent_already_waiting_on_the_requester() {
    let mut app = swarm_with(|workers| {
        let grok = &mut workers[2];
        grok.file = "cli/status.rs";
        grok.state = State::Waiting;
        grok.tokens_per_min = 0;
        grok.wait = Some(crate::tui::model::Wait {
            owner: 1,
            relation: crate::tui::model::Relation::SameFile,
        });
    });
    let before = app.data().clone();
    assert!(!semantic_conflict(&mut app, SESSIONS[1], &refusal()));
    assert_eq!(app.data(), &before);
    assert_eq!(app.data().workers[1].state, State::Moving);
    assert_eq!(app.data().workers[2].wait.map(|w| w.owner), Some(1));
}

#[test]
fn a_semantic_conflict_keeps_a_pending_approval_in_needs_you() {
    let mut workers: Vec<_> = ["Claude Code", "Codex", "Grok Build", "Antigravity"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| {
            let mut worker = fixtures::worker(id, id % 3, State::Moving, 0, 1200);
            worker.name = name;
            worker.session = SESSIONS[id].into();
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
    app.fixtures[0].workers[1].state = State::Hold;
    app.fixtures[0].summary.active -= 1;
    app.fixtures[0].summary.needs_human += 1;
    assert!(semantic_conflict(&mut app, SESSIONS[1], &refusal()));
    let summary = app.summary();
    assert_eq!(
        (summary.active, summary.waiting, summary.needs_human),
        (3, 0, 1)
    );
    assert_eq!(app.data().workers[1].state, State::Hold);
    assert!(app.data().workers[1].wait.is_some());
    let mut session = Session::with_app(app);
    let shown = printed(&mut session);
    assert!(shown.contains(&"◆ Needs you".to_owned()), "{shown:#?}");
    assert!(
        shown.contains(&"  ⎿  Codex is waiting for your OK".to_owned()),
        "{shown:#?}"
    );
    let screen = live(&session, 100);
    let row = screen
        .iter()
        .find(|row| row.contains("Codex"))
        .expect("agents row");
    assert!(!row.contains("◐ Codex"), "{row}");
    let status = screen.last().expect("status line").to_lowercase();
    assert!(!status.contains("all clear"), "{status}");
}

fn occupied(editing: &[(&str, &str)], semantic: serde_json::Value) -> langspan_core::Dashboard {
    let wire = include_bytes!("../../../fixtures/dashboard-outcome-v10.json");
    let Outcome::Dashboard { dashboard } =
        serde_json::from_slice::<crate::protocol::Response>(wire)
            .expect("dashboard fixture")
            .outcome
    else {
        panic!("dashboard fixture");
    };
    let mut wire = serde_json::to_value(dashboard).expect("dashboard");
    let agent = |(host, sid): (&str, &str)| {
        serde_json::json!({
            "id": null, "group": null, "local": true, "machine": null, "host": host,
            "session": "", "session_id": sid, "workspace_id": "w1",
            "branch_ref": "main", "task": null, "intent": null, "editing": [], "recent": [],
            "more_files": 0, "state": if host == "claude-code" { "editing" } else { "active" },
            "liveness": null, "active_age_ms": 60_000, "heard_age_ms": null,
            "adopted_by": null, "adopted": []
        })
    };
    for key in ["swarms", "push_turns", "checks", "interface_changes"] {
        wire[key] = serde_json::json!([]);
    }
    wire["collisions"] = serde_json::to_value(langspan_core::CollisionList::default()).unwrap();
    wire["workspaces"] = serde_json::json!([{
        "workspace_id": "w1", "group": null, "root": "/tmp/repo", "branch_ref": "main",
        "sessions": 3, "scan_failure": null, "publishing": null, "teammates": 0, "coverage": null
    }]);
    wire["agents"] = ["claude-code", "codex", "grok"]
        .into_iter()
        .zip(SESSIONS)
        .map(agent)
        .collect();
    wire["editing"] = editing
        .iter()
        .map(|(sid, path)| {
            serde_json::json!({"workspace_id": "w1", "path": path, "session_id": sid,
                "expires_in_ms": 30_000, "base_unknown": false})
        })
        .collect();
    wire["denials"] = serde_json::json!({
        "conflicts": [], "semantic_conflicts": semantic, "more_conflicts": false,
        "stale_refusals": [], "more_stale_refusals": false, "window": 5000
    });
    serde_json::from_value(wire).expect("occupied dashboard")
}

fn refreshed(
    dash: &langspan_core::Dashboard,
    daily: u32,
    waiting: u32,
) -> Option<(langspan_core::StateSummary, Vec<crate::tui::Worker>)> {
    let daemon = langspan_core::StateSummary {
        active: 3 - waiting,
        waiting,
        total: 3,
        collisions_avoided_today: daily,
        ..langspan_core::StateSummary::default()
    };
    Some(crate::tui::live::snapshot("/tmp/repo", daemon, dash))
}

fn refused(requester: &str, path: &str, symbol: &str, holder: &str) -> serde_json::Value {
    serde_json::json!({
        "session_id": requester, "paths": [path], "more_paths": 0,
        "holders": [SESSIONS[0]], "age_ms": null,
        "semantic": {
            "symbol": symbol, "holderScope": holder, "requestedScope": path,
            "retry_after_ms": 950, "edge": {"relation": "uses", "symbol": symbol, "hops": 1}
        }
    })
}

#[test]
fn one_holder_blocking_two_agents_keeps_both_waiting_on_it() {
    let dash = occupied(
        &[
            (SESSIONS[0], "core/clock.rs"),
            (SESSIONS[0], "core/time.rs"),
        ],
        serde_json::json!([
            refused(SESSIONS[2], "cli/print.rs", "Instant", "core/time.rs"),
            refused(SESSIONS[1], "cli/status.rs", "UnixMs", "core/clock.rs"),
        ]),
    );
    let mut session = Session::with_app(App::workspace_live(refreshed(&dash, 0, 2)));
    let workers = &session.app.data().workers;
    let waiter = |sid: &str| {
        let worker = workers.iter().find(|w| w.session == sid).expect(sid);
        (
            worker.wait.map(|wait| wait.owner),
            worker.live.wait_symbol.as_deref(),
        )
    };
    assert_eq!(waiter(SESSIONS[1]), (Some(0), Some("UnixMs")));
    assert_eq!(waiter(SESSIONS[2]), (Some(0), Some("Instant")));
    assert_eq!(session.app.summary().waiting, 2);
    let screen = live(&session, 120);
    for agent in ["◐ Codex waiting", "◐ Grok Build waiting"] {
        assert!(
            screen.iter().any(|row| row.contains(agent)),
            "{agent}\n{screen:#?}"
        );
    }
    printed(&mut session);
    submit(&mut session, "/why");
    let rows = printed(&mut session);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows[0].contains("is waiting:") && rows[1].contains("is waiting:"));
    assert!(rows.iter().any(|row| row.contains("Codex is waiting:")));
    assert!(
        rows.iter()
            .any(|row| row.contains("Grok Build is waiting:"))
    );
    assert_eq!(rows[2], "  ⎿  Each resumes when that edit finishes.");
}

#[test]
fn the_daily_conflict_count_stays_canonical_across_a_refresh() {
    let held = occupied(
        &[(SESSIONS[0], "core/clock.rs")],
        serde_json::json!([refused(
            SESSIONS[1],
            "cli/status.rs",
            "UnixMs",
            "core/clock.rs"
        )]),
    );
    let released = occupied(&[(SESSIONS[0], "core/clock.rs")], serde_json::json!([]));
    let mut session = Session::with_app(App::workspace_live(refreshed(&held, 4, 1)));
    let status = |session: &Session| live(session, 120).last().cloned().unwrap_or_default();
    assert_eq!(session.app.summary().collisions_avoided_today, 4);
    assert!(status(&session).contains("4 conflicts prevented"));
    session.set_live(refreshed(&released, 4, 0));
    assert_eq!(session.app.summary().collisions_avoided_today, 4);
    assert!(status(&session).contains("4 conflicts prevented"));
    let codex = (session.app.data().workers.iter())
        .find(|w| w.session == SESSIONS[1])
        .expect("codex");
    assert_eq!(codex.wait, None);
}

#[test]
fn live_refresh_shows_a_daemon_semantic_refusal_and_clears_it_on_release() {
    let refused = serde_json::json!([{
        "session_id": SESSIONS[1], "paths": ["cli/args.rs", "cli/status.rs"], "more_paths": 0,
        "holders": [SESSIONS[0]], "age_ms": null,
        "semantic": {
            "symbol": "UnixMs", "holderScope": "core/clock.rs", "requestedScope": "cli/status.rs",
            "retry_after_ms": 950, "edge": {"relation": "uses", "symbol": "UnixMs", "hops": 1}
        }
    }]);
    let held = occupied(&[(SESSIONS[0], "core/clock.rs")], refused);
    let released = occupied(&[(SESSIONS[0], "core/clock.rs")], serde_json::json!([]));
    let mut session = Session::with_app(App::workspace_live(refreshed(&held, 0, 1)));
    let codex = |session: &Session| {
        let workers = &session.app.data().workers;
        let at = workers
            .iter()
            .position(|w| w.session == SESSIONS[1])
            .expect("codex");
        (workers[at].state, workers[at].wait.map(|wait| wait.owner))
    };
    assert_eq!(codex(&session), (State::Waiting, Some(0)));
    let shown = printed(&mut session);
    assert!(
        shown.contains(&"◆ Breaking change prevented".to_owned()),
        "{shown:#?}"
    );
    assert!(
        shown
            .iter()
            .any(|row| row.contains("paused on cli/status.rs") && row.contains("UnixMs")),
        "{shown:#?}"
    );
    for columns in [100, 120] {
        let screen = live(&session, columns);
        assert!(
            screen.iter().any(|row| row.contains("◐ Codex waiting")),
            "{columns}\n{screen:#?}"
        );
    }
    session.set_live(refreshed(&released, 0, 0));
    assert_eq!(codex(&session).1, None);
    assert_ne!(codex(&session).0, State::Waiting);
    for columns in [60, 80, 100] {
        let screen = live(&session, columns);
        assert!(
            !screen.iter().any(|row| row.contains("◐ ")),
            "{columns}\n{screen:#?}"
        );
    }
    assert!(printed(&mut session).is_empty());
}

#[test]
fn narrow_prompt_preserves_the_placeholder_action_and_the_typed_suffix() {
    let (mut session, _) = recording_with(named(&[]));
    let prompt = |session: &Session| {
        live(session, 24)
            .into_iter()
            .find(|row| row.starts_with("│ > "))
            .unwrap()
    };
    assert_eq!(prompt(&session), "│ > Say what you want …│");
    for c in "abcdefghijklmnopqrstuvwxyz".chars() {
        press(&mut session, KeyCode::Char(c));
    }
    assert_eq!(prompt(&session), "│ > …ijklmnopqrstuvwxyz│");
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
