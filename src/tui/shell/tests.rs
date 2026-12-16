use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use crossterm::event::KeyCode;
use langspan_core::StateSummary;
use ratatui::{Terminal, backend::TestBackend};

use super::render;
use crate::{
    install::user_install::detect::UserHome,
    tui::{
        model::{App, SwarmLaunch, detect_hosts},
        onboarding::{Phase, tests::assert_plain},
    },
};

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

const STEADY_80: [&str; 6] = [
    " ╭ Progress ──────────────────────────────────────────────────────────────────╮",
    " │ Claimed 1 ━    Coding 1 ━     Review 1 ━     CI 1 ━         Queue 1 ━      │",
    " │ ● Claude Code  ● Codex        ● Grok Build   ● Antigravity  ● Cursor       │",
    " │ ▰▱▱▱▱ 1m       ▰▰▱▱▱ 5m       ▰▰▰▱▱ 3m       ▰▰▰▰▱ 2m       ▰▰▰▰▰ 1m       │",
    " │ core/clock.rs  cli/status.rs  graph/walk.rs  window…try.rs  queue/train.rs │",
    " ╰────────────────────────────────────────────────────────────────────────────╯",
];

const BAD_120: [&str; 18] = [
    " ╭ Needs you ─────────────────────────────────────────────────────────────────────────────────────────────────────────╮",
    " │ ! Cursor       Needs your OK · Sensitive change (changes how builds ship)                                          │",
    " │ ■ Claude Code  Stuck 18m · still using tokens                                                                      │",
    " │ ✗ Grok Build   Checks failed · Saved model changed when reopened                                                   │",
    " ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯",
    " ╭ Progress ──────────────────────────────────────────────────────────────────────────────────────────────────────────╮",
    " │ Claimed 3 ━━━          Coding 3 ━━━           Review 2 ━━            CI 2 ━━                Queue 2 ━━             │",
    " │ ◐ Codex                ● Claude Code          ● Codex                ■ Claude Code          ! Cursor               │",
    " │ ▰▱▱▱▱ 9m               ▰▰▱▱▱ 6m               ▰▰▰▱▱ 3m               ▰▰▰▰▱ 18m              ▰▰▰▰▰ 7m               │",
    " │ cli/status.rs          core/clock.rs          graph/index.rs         ci/checks.rs           queue/train.rs         │",
    " │ ◐ Grok Build           ◐ Antigravity          ● Antigravity          ✗ Grok Build           ◐ Codex                │",
    " │ ▰▱▱▱▱ 8m               Switching task owner   ▰▰▰▱▱ 1m               ▰▰▰▰▱ 4m               ▰▰▰▰▰ 2m               │",
    " │ core/clock.rs          windows/retry.rs       models/write.rs        models/read.rs         queue/train.rs         │",
    " │ ● Cursor               ● Claude Code                                                                               │",
    " │ ▰▱▱▱▱ 2m               ▰▰▱▱▱ 4m                                                                                    │",
    " │ windows/path.rs        graph/edges.rs                                                                              │",
    " ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯",
    "   ▸ Codex · cli/status.rs · Safety check · Low risk (auto-ships when checks pass)",
];

#[test]
fn header_says_all_clear_only_when_no_one_needs_you() {
    let mut app = App::default();
    for index in 0..app.fixtures.len() {
        app.fixture = index;
        let needs = app.summary().needs_human;
        for (width, height) in SIZES {
            let rows = screen(&app, width, height);
            let headline = rows.get(1).expect("headline row");
            let text = rows.join("\n");
            assert!(!text.contains("! 0 "), "{headline}");
            assert_eq!(text.contains("All clear"), needs == 0, "{text}");
            let lead = match needs {
                0 => "✓ All clear · ".to_owned(),
                1 => "! 1 needs you · ".to_owned(),
                n => format!("! {n} need you · "),
            };
            assert!(headline.starts_with(&format!(" {lead}")), "{headline}");
        }
    }
}

#[test]
fn header_follows_the_live_summary_not_the_fixture() {
    let calm = fixture("steady-swarm").with_summary(StateSummary {
        active: 4,
        needs_human: 1,
        total: 5,
        ..StateSummary::default()
    });
    let rows = screen(&calm, 80, 24);
    assert!(rows[1].starts_with(" ! 1 needs you · 4 working · 0 waiting"));
    assert!(!rows.join("\n").contains("All clear"));
    assert!(rows[3].contains("╭ Needs you"), "{}", rows[3]);

    let busy = fixture("bad-day").with_summary(StateSummary {
        active: 5,
        ..StateSummary::default()
    });
    let rows = screen(&busy, 80, 24);
    assert!(rows[1].starts_with(" ✓ All clear · 5 working · 0 waiting"));
    assert!(!rows.join("\n").contains("Needs you"));
}

#[test]
fn needs_you_panel_is_pinned_above_progress() {
    let app = fixture("bad-day");
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        assert!(rows[3].starts_with(" ╭ Needs you "), "{}", rows[3]);
        let progress = rows.iter().position(|r| r.contains("╭ Progress"));
        assert_eq!(progress, Some(8), "{}", rows.join("\n"));
        assert!(rows[4].contains("! Cursor       Needs your OK"));
        assert!(rows[5].contains("■ Claude Code  Stuck 18m"));
        assert!(rows[6].contains("✗ Grok Build   Checks failed"));
    }
    let calm = screen(&fixture("steady-swarm"), 120, 36).join("\n");
    assert!(!calm.contains("Needs you"), "{calm}");
}

#[test]
fn progress_matches_the_locked_frames() {
    let steady = screen(&fixture("steady-swarm"), 80, 24);
    assert_eq!(steady[3..9], STEADY_80);
    assert!(
        steady[1].starts_with(" ✓ All clear · 5 working · 0 waiting    31k tok/min  42% usage")
    );
    assert_eq!(
        steady[2],
        " Today: 14 shipped · 3 conflicts prevented · 0 broken builds"
    );
    assert_eq!(steady[22], " s  3 settled · 1 snoozed");

    let bad = screen(&fixture("bad-day"), 120, 36);
    assert_eq!(bad[3..21], BAD_120);
    assert!(bad[0].starts_with(" ◆ LangSpan ") && bad[0].ends_with(" 1 Progress  2 Map ·4"));
    assert_eq!(
        bad[2],
        " Today: 5 shipped · 4 conflicts prevented · 1 broken build"
    );
}

#[test]
fn empty_and_tiny_screens_stay_honest() {
    let rows = screen(&fixture("empty"), 80, 24);
    let text = rows.join("\n");
    assert!(rows[1].starts_with(" ✓ All clear · 0 working · 0 waiting"));
    assert!(text.contains("No agents are working here yet"), "{text}");
    assert!(!text.contains("Progress ─") && !text.contains("settled"));

    let tiny = screen(&fixture("bad-day"), 50, 12).join("\n");
    assert!(tiny.contains("Terminal too small"), "{tiny}");
    assert!(!tiny.contains("All clear"));
}

#[test]
fn needs_you_panel_stays_pinned_on_the_map_tab() {
    let mut app = fixture("bad-day");
    app.handle_key(crossterm::event::KeyCode::Char('2'));
    let rows = screen(&app, 80, 24);
    assert!(rows[1].starts_with(" ! 3 need you · "), "{}", rows[1]);
    assert!(rows[3].starts_with(" ╭ Needs you "), "{}", rows.join("\n"));
    assert!(rows[4].contains("! Cursor       Needs your OK"));
    assert!(rows[5].contains("■ Claude Code  Stuck 18m"));
    assert!(rows[6].contains("✗ Grok Build   Checks failed"));
}

#[test]
fn needs_you_rows_never_disagree_with_the_header_count() {
    for (name, needs) in [("bad-day", 1), ("bad-day", 5), ("steady-swarm", 2)] {
        let app = fixture(name).with_summary(StateSummary {
            needs_human: needs,
            ..StateSummary::default()
        });
        let rows = screen(&app, 80, 24);
        let lead = if needs == 1 {
            "! 1 needs you".to_owned()
        } else {
            format!("! {needs} need you")
        };
        assert!(rows[1].starts_with(&format!(" {lead} · ")), "{}", rows[1]);
        assert!(rows[3].starts_with(" ╭ Needs you "), "{}", rows.join("\n"));
        assert!(rows[4].contains(&lead), "{}", rows.join("\n"));
        assert!(rows[5].starts_with(" ╰"), "{}", rows.join("\n"));
        let text = rows.join("\n");
        assert!(!text.contains("Needs your OK"), "{text}");
    }
}

#[test]
fn empty_claim_follows_the_live_count() {
    let app = fixture("empty").with_summary(StateSummary {
        active: 1,
        total: 1,
        ..StateSummary::default()
    });
    let text = screen(&app, 80, 24).join("\n");
    assert!(text.contains(" 1 working"), "{text}");
    assert!(!text.contains("No agents are working here yet"), "{text}");
    assert!(
        text.contains("Agent details are not available yet"),
        "{text}"
    );
}

#[test]
fn history_key_shows_which_way_it_is_toggled() {
    let mut app = fixture("steady-swarm");
    let rows = screen(&app, 120, 36);
    assert_eq!(rows[34], " s  3 settled · 1 snoozed");
    app.handle_key(crossterm::event::KeyCode::Char('s'));
    let rows = screen(&app, 120, 36);
    assert_eq!(rows[34], " s  ✓ 3 settled · ◷ 1 snoozed");
    assert!(rows[4].contains("Queue 5 ━━━━"), "{}", rows[4]);
    app.handle_key(crossterm::event::KeyCode::Char('s'));
    assert_eq!(screen(&app, 120, 36)[34], " s  3 settled · 1 snoozed");
}

#[test]
fn n_opens_new_swarm_dialog_over_progress_and_map() {
    let mut app = fixture("steady-swarm");
    assert!(!app.handle_key(KeyCode::Char('n')));
    let progress = screen(&app, 80, 24).join("\n");
    assert!(progress.contains("╭ New swarm"), "{progress}");
    assert_plain(&progress);
    assert!(!app.handle_key(KeyCode::Esc));
    let closed = screen(&app, 80, 24).join("\n");
    assert!(!closed.contains("╭ New swarm"), "{closed}");

    app.handle_key(KeyCode::Char('2'));
    assert!(!app.handle_key(KeyCode::Char('n')));
    let map = screen(&app, 80, 24).join("\n");
    assert!(map.contains("╭ New swarm"), "{map}");
    assert_plain(&map);
}

#[test]
fn typing_q_and_shortcuts_in_goal_does_not_quit_or_navigate() {
    let mut app = fixture("steady-swarm");
    let initial_fixture = app.fixture;
    app.handle_key(KeyCode::Char('n'));
    for c in ['q', '1', '2', 's', 'f'] {
        assert!(!app.handle_key(KeyCode::Char(c)), "key {c} quit app");
    }
    assert_eq!(app.layout, 0);
    assert!(!app.show_hidden);
    assert_eq!(app.fixture, initial_fixture);
    let text = screen(&app, 80, 24).join("\n");
    assert!(text.contains("q12sf▏"), "{text}");
    assert_plain(&text);
}

struct TempHome {
    root: PathBuf,
    home: PathBuf,
    state: PathBuf,
}

impl TempHome {
    fn new(label: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("ls-tui-c2c2-{label}-{}-{id}", std::process::id()));
        let home = root.join("home");
        let state = root.join("state");
        fs::create_dir_all(&home).expect("create temp home");
        Self { root, home, state }
    }

    fn user_home(&self) -> UserHome {
        UserHome::new(Some(self.home.clone())).expect("explicit user home")
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn first_run_opens_onboarding_from_real_host_detection_and_esc_skips_to_progress() {
    let temp = TempHome::new("first-run");
    fs::create_dir_all(temp.home.join(".codex")).expect("create .codex");
    fs::create_dir_all(temp.home.join(".grok")).expect("create .grok");

    let mut app = App::for_home(temp.user_home(), temp.state.clone(), None, None);
    assert!(app.onboarding.is_some());
    let text = screen(&app, 80, 24).join("\n");
    assert!(text.contains("╭ Found your AI tools"), "{text}");
    assert!(text.contains("Connect Codex and Grok Build?"), "{text}");
    assert!(
        !text.contains("Claude Code") && !text.contains("Cursor"),
        "{text}"
    );
    assert_plain(&text);

    assert!(!app.handle_key(KeyCode::Char('q')));
    assert!(app.onboarding.is_some());

    assert!(!app.handle_key(KeyCode::Esc));
    assert!(app.onboarding.is_none());
    let progress = screen(&app, 80, 24).join("\n");
    assert!(progress.contains("╭ Progress"), "{progress}");
    assert!(!progress.contains("Found your AI tools"), "{progress}");
    assert_plain(&progress);
}

#[test]
fn already_connected_host_skips_onboarding_and_feeds_new_swarm() {
    let temp = TempHome::new("connected");
    fs::create_dir_all(temp.home.join(".claude")).expect("create .claude");
    fs::write(
        temp.home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .expect("write plugin setting");

    let mut app = App::for_home(temp.user_home(), temp.state.clone(), None, None);
    assert!(app.onboarding.is_none());
    assert_eq!(app.connected, [true, false, false, false, false]);
    let progress = screen(&app, 80, 24).join("\n");
    assert!(progress.contains("╭ Progress"), "{progress}");
    assert_plain(&progress);

    app.handle_key(KeyCode::Char('n'));
    assert_eq!(
        app.new_swarm.as_ref().map(|swarm| swarm.agents.as_slice()),
        Some([(0, 1)].as_slice())
    );
    let dialog = screen(&app, 80, 24).join("\n");
    assert!(dialog.contains("╭ New swarm"), "{dialog}");
    assert!(dialog.contains("Claude Code    1"), "{dialog}");
    assert!(!dialog.contains("Codex          1"), "{dialog}");
    assert_plain(&dialog);
}

#[test]
fn no_animation_env_still_finishes_real_onboarding_on_ticks() {
    let temp = TempHome::new("no-anim");
    fs::create_dir_all(temp.home.join(".codex")).expect("create .codex");

    let mut app = App::for_home(temp.user_home(), temp.state.clone(), Some("1"), None)
        .with_coordinator_hook(|_, state| crate::ipc::autostart::prepare_state_dir(state));
    assert!(!app.motion.animate);
    assert!(app.onboarding.is_some());

    assert!(!app.handle_key(KeyCode::Enter));
    let connecting = screen(&app, 80, 24).join("\n");
    assert!(connecting.contains("╭ Setting up"), "{connecting}");
    assert!(connecting.contains("Connecting 1 tool"), "{connecting}");
    assert_plain(&connecting);

    app.on_tick();
    assert_eq!(app.motion.tick, 0);
    let mid = screen(&app, 80, 24).join("\n");
    assert!(mid.contains("Codex          ✓ Connected  ○ Ready"), "{mid}");
    assert_plain(&mid);

    app.on_tick();
    assert_eq!(app.motion.tick, 0);
    assert_eq!(
        app.onboarding.as_ref().map(|setup| setup.phase),
        Some(Phase::Done)
    );
    let done = screen(&app, 80, 24).join("\n");
    assert!(done.contains("╭ Setup complete"), "{done}");
    assert!(done.contains("✓ 1 tool connected"), "{done}");
    assert!(
        done.contains("Codex          ✓ Connected  ✓ Ready"),
        "{done}"
    );
    assert_plain(&done);

    let detected_after = detect_hosts(&temp.user_home(), &temp.state);
    assert_eq!(detected_after.connected, [false, true, false, false, false]);

    assert!(!app.handle_key(KeyCode::Enter));
    assert!(app.onboarding.is_none());
    let progress = screen(&app, 80, 24).join("\n");
    assert!(progress.contains("╭ Progress"), "{progress}");
    assert_plain(&progress);
}

#[test]
fn onboarding_shows_plumbing_only_on_error() {
    let temp = TempHome::new("error");
    fs::create_dir_all(temp.home.join(".codex")).expect("create .codex");
    fs::write(temp.home.join(".codex/hooks.json"), "{broken json").expect("write broken hooks");

    let mut app = App::for_home(temp.user_home(), temp.state.clone(), Some("1"), None)
        .with_coordinator_hook(|_, _| Ok(()));
    let before = screen(&app, 80, 24).join("\n");
    assert_plain(&before);

    app.handle_key(KeyCode::Enter);
    app.on_tick();
    assert!(app.onboarding_error.is_some());
    assert_eq!(
        app.onboarding.as_ref().map(|setup| setup.phase),
        Some(Phase::Connecting)
    );
    let err_screen = screen(&app, 80, 24).join("\n");
    assert!(err_screen.contains("hooks.json"), "{err_screen}");

    let coord_temp = TempHome::new("coord-error");
    fs::create_dir_all(coord_temp.home.join(".codex")).expect("create .codex");
    let mut coord_app = App::for_home(
        coord_temp.user_home(),
        coord_temp.state.clone(),
        Some("1"),
        None,
    )
    .with_coordinator_hook(|_, _| Err("coordinator could not start: test refusal".into()));
    coord_app.handle_key(KeyCode::Enter);
    coord_app.on_tick();
    assert_plain(&screen(&coord_app, 80, 24).join("\n"));
    coord_app.on_tick();
    let coord_screen = screen(&coord_app, 80, 24).join("\n");
    assert!(coord_screen.contains("coordinator"), "{coord_screen}");
    assert_eq!(
        coord_app.onboarding.as_ref().map(|setup| setup.phase),
        Some(Phase::Connecting)
    );
}

#[test]
fn launch_hands_goal_and_counts_to_launcher_closes_dialog_and_changes_state() {
    let seen: Arc<Mutex<Vec<SwarmLaunch>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded = seen.clone();
    let mut app = fixture("steady-swarm").with_launcher(move |launch| {
        recorded.lock().expect("lock").push(launch.clone());
        Ok(())
    });
    app.connected = [true, true, false, false, false];
    assert!(app.launched.is_none());

    app.handle_key(KeyCode::Char('n'));
    for c in "Speed up build checks".chars() {
        assert!(!app.handle_key(KeyCode::Char(c)));
    }
    app.handle_key(KeyCode::Right);
    let open = screen(&app, 80, 24).join("\n");
    assert!(open.contains("Launch 3 agents across 2 tools"), "{open}");
    assert_plain(&open);

    assert!(!app.handle_key(KeyCode::Enter));
    assert!(app.new_swarm.is_none());
    let expected = SwarmLaunch {
        goal: "Speed up build checks".into(),
        counts: vec![(0, 2), (1, 1)],
    };
    assert_eq!(app.launched, Some(expected.clone()));
    assert_eq!(*seen.lock().expect("lock"), vec![expected]);

    let after = screen(&app, 80, 24).join("\n");
    assert!(!after.contains("╭ New swarm"), "{after}");
    assert!(after.contains("╭ Progress"), "{after}");
    assert_plain(&after);
}

#[test]
fn footer_offers_only_keys_this_screen_answers() {
    for name in ["steady-swarm", "bad-day", "empty"] {
        let rows = screen(&fixture(name), 120, 36);
        let footer = rows.last().expect("footer");
        let closed = if name == "empty" {
            " ↑↓ select  1 Progress  2 Map  q quit"
        } else {
            " ↑↓ select  ⏎ details  1 Progress  2 Map  q quit"
        };
        assert_eq!(footer, closed, "{name} {footer}");
        let mut open = fixture(name);
        open.handle_key(crossterm::event::KeyCode::Enter);
        let opened = screen(&open, 120, 36);
        let after = opened.last().expect("footer");
        if name == "empty" {
            assert_eq!(after, closed, "{name} {after}");
        } else {
            assert_eq!(
                after, " ↑↓ select  PgUp/PgDn scroll  Esc close  q quit",
                "{name} {after}"
            );
        }
    }
}
