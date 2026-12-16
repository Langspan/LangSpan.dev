use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use crossterm::event::KeyCode;

use super::{
    model::{App, HostStatus, SwarmLaunch, connect_tool_for_home},
    onboarding::{
        Phase,
        tests::{assert_plain, draw},
    },
    shell,
};
use crate::install::user_install::detect::UserHome;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ls-tui-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn screen(app: &App, width: u16, height: u16) -> String {
    draw(width, height, |frame| shell::render(frame, app))
}

#[test]
fn first_run_from_real_host_detection_opens_onboarding_and_esc_skips_to_progress() {
    let dir = TempDir::new("first-run");
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");
    let home = UserHome::new(Some(home_dir)).expect("explicit home");

    let mut app = App::default().with_home(&home, &state_dir);
    assert!(app.onboarding.is_some());
    assert_eq!(app.connected, [false; 5]);

    for (width, height) in [(80, 24), (120, 36)] {
        let text = screen(&app, width, height);
        assert!(text.contains("Found your AI tools"), "{text}");
        assert!(text.contains("Connect Codex?"), "{text}");
        assert!(!text.contains("All clear"), "{text}");
        assert_plain(&text);
    }

    assert!(!app.handle_key(KeyCode::Esc));
    assert!(app.onboarding.is_none());
    assert_eq!(app.layout, 0);

    let progress = screen(&app, 80, 24);
    assert!(progress.contains("╭ Progress"), "{progress}");
    assert_plain(&progress);
}

#[test]
fn connected_host_opens_main_screen_and_populates_new_swarm() {
    let dir = TempDir::new("connected");
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");

    let home = UserHome::new(Some(home_dir)).expect("explicit home");
    connect_tool_for_home(1, &home, &state_dir).expect("install codex");
    let mut app = App::default().with_home(&home, &state_dir);
    assert!(app.onboarding.is_none());
    assert_eq!(app.connected, [false, true, false, false, false]);

    let main_screen = screen(&app, 80, 24);
    assert!(main_screen.contains("╭ Progress"), "{main_screen}");

    assert!(!app.handle_key(KeyCode::Char('n')));
    let dialog = app.new_swarm.as_ref().expect("new swarm dialog open");
    assert_eq!(dialog.agents, vec![(1, 1)]);
}

#[test]
fn n_opens_new_swarm_over_progress_and_map_and_footer_shows_hint() {
    let mut app = App::default();
    for (tab_key, expected_layout) in [(KeyCode::Char('1'), 0), (KeyCode::Char('2'), 1)] {
        assert!(!app.handle_key(tab_key));
        assert_eq!(app.layout, expected_layout);

        let before = screen(&app, 80, 24);
        assert_eq!(before.contains("n new swarm"), cfg!(unix), "{before}");
        assert_plain(&before);

        assert!(!app.handle_key(KeyCode::Char('n')));
        assert!(app.new_swarm.is_some());

        let overlay = screen(&app, 80, 24);
        assert!(overlay.contains("╭ New swarm"), "{overlay}");
        assert!(overlay.contains("All clear"), "{overlay}");
        assert_plain(&overlay);

        assert!(!app.handle_key(KeyCode::Esc));
        assert!(app.new_swarm.is_none());
        assert_eq!(app.layout, expected_layout);
    }
}

#[test]
fn typing_q_and_nav_keys_in_new_swarm_goal_does_not_quit_or_switch() {
    let mut app = App::default();
    let initial_fixture = app.fixture;
    assert!(!app.handle_key(KeyCode::Char('n')));
    assert!(app.new_swarm.is_some());

    for ch in ['q', '1', '2', 's', 'f', 'b', '?', 'n'] {
        assert!(
            !app.handle_key(KeyCode::Char(ch)),
            "key {ch:?} unexpectedly quit while typing in goal"
        );
    }

    assert_eq!(app.layout, 0);
    assert!(!app.show_hidden);
    assert!(!app.preview);
    assert!(!app.help);
    assert_eq!(app.fixture, initial_fixture);
    assert_eq!(
        app.new_swarm.as_ref().expect("dialog open").goal,
        "q12sfb?n"
    );
}

#[test]
fn launch_closes_dialog_and_hands_goal_and_counts_to_swarm_launcher() {
    let mut app = App::default()
        .with_hosts(HostStatus {
            detected: [true, true, false, false, false],
            connected: [true, true, false, false, false],
        })
        .with_launcher(std::sync::Arc::new(|_| Ok(())));
    assert!(app.onboarding.is_none());

    assert!(!app.handle_key(KeyCode::Char('n')));
    for ch in "Fix flaky tests".chars() {
        assert!(!app.handle_key(KeyCode::Char(ch)));
    }
    assert!(!app.handle_key(KeyCode::Down));
    assert!(!app.handle_key(KeyCode::Right));
    assert!(!app.handle_key(KeyCode::Enter));

    assert!(app.new_swarm.is_none());
    let launch = app.take_launch().expect("launch recorded");
    assert_eq!(
        launch,
        SwarmLaunch {
            goal: "Fix flaky tests".into(),
            agents: vec![(0, 1), (1, 2)],
        }
    );
    assert_eq!(launch.host_counts(), vec![("claude-code", 1), ("codex", 2)]);
    let choice = launch.to_swarm_choice().expect("swarm choice");
    assert_eq!(choice.lead, "claude-code");
    assert_eq!(choice.with, vec!["codex", "codex"]);

    let after = screen(&app, 80, 24);
    assert!(!after.contains("╭ New swarm"), "{after}");
    assert_plain(&after);
}

#[test]
fn no_animation_env_still_finishes_real_onboarding_on_ticks_with_plain_copy() {
    let dir = TempDir::new("noa");
    let home_dir = dir.path().join("h");
    let state_dir = dir.path().join("s");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    let home = UserHome::new(Some(home_dir.clone())).expect("explicit home");

    let mut app = App::with_env(Some("1"), None)
        .with_home(&home, &state_dir)
        .without_coordinator();
    assert!(!app.motion.animate);
    assert!(app.onboarding.is_some());
    assert_plain(&screen(&app, 80, 24));

    assert!(!app.handle_key(KeyCode::Enter));
    assert_eq!(
        app.onboarding.as_ref().expect("onboarding").phase,
        Phase::Connecting
    );
    assert_plain(&screen(&app, 80, 24));

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        app.on_tick();
        assert_eq!(app.motion.tick, 0);
        assert_plain(&screen(&app, 80, 24));
        if app
            .onboarding
            .as_ref()
            .is_some_and(|setup| setup.phase == Phase::Done)
            || app.setup_error.is_some()
        {
            break;
        }
        std::thread::yield_now();
    }

    assert_eq!(
        app.onboarding.as_ref().expect("onboarding").phase,
        Phase::Done,
        "setup_error={:?}",
        app.setup_error
    );
    assert!(app.setup_error.is_none());
    assert!(app.connected[1]);
    assert!(home_dir.join(".codex/hooks.json").is_file());
    assert!(home_dir.join(".codex/config.toml").is_file());

    let done = screen(&app, 80, 24);
    assert!(done.contains("Setup complete"), "{done}");
    assert!(done.contains("✓ 1 tool connected"), "{done}");
    assert!(
        done.contains("Codex          ✓ Connected  ✓ Ready"),
        "{done}"
    );
    assert_plain(&done);

    assert!(!app.handle_key(KeyCode::Enter));
    assert!(app.onboarding.is_none());
}

#[test]
fn onboarding_plumbing_appears_only_on_connection_error() {
    let dir = TempDir::new("error");
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");
    fs::write(home_dir.join(".codex/hooks.json"), "{broken").expect("write malformed hooks");
    let home = UserHome::new(Some(home_dir)).expect("explicit home");

    let mut app = App::with_env(Some("1"), None)
        .with_home(&home, &state_dir)
        .without_coordinator();
    assert_plain(&screen(&app, 80, 24));

    assert!(!app.handle_key(KeyCode::Enter));
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.setup_error.is_none() {
        app.on_tick();
        std::thread::yield_now();
    }

    let error = app
        .setup_error
        .as_deref()
        .expect("connection error recorded");
    assert!(
        error.to_lowercase().contains("hooks.json"),
        "expected hook plumbing detail on error, got: {error}"
    );
    assert_eq!(
        app.onboarding
            .as_ref()
            .expect("onboarding stays open")
            .phase,
        Phase::Connecting
    );
    assert!(!app.connected[1]);

    let failed = screen(&app, 80, 24);
    assert!(failed.contains("hooks.json"), "{failed}");

    assert!(!app.handle_key(KeyCode::Esc));
    assert!(app.onboarding.is_none());
    assert!(app.setup_error.is_none());
}

#[test]
fn grok_build_detects_and_connects_through_native_hooks_path() {
    let dir = TempDir::new("grok");
    let home_dir = dir.path().join("h");
    let state_dir = dir.path().join("s");
    fs::create_dir_all(home_dir.join(".grok")).expect("create grok dir");
    let home = UserHome::new(Some(home_dir.clone())).expect("explicit home");

    let mut app = App::with_env(Some("1"), None)
        .with_home(&home, &state_dir)
        .without_coordinator();
    assert!(app.onboarding.is_some());
    assert!(screen(&app, 80, 24).contains("Connect Grok Build?"));

    assert!(!app.handle_key(KeyCode::Enter));
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        app.on_tick();
        if app
            .onboarding
            .as_ref()
            .is_some_and(|setup| setup.phase == Phase::Done)
            || app.setup_error.is_some()
        {
            break;
        }
        std::thread::yield_now();
    }

    assert_eq!(
        app.onboarding.as_ref().expect("onboarding").phase,
        Phase::Done,
        "setup_error={:?}",
        app.setup_error
    );
    assert!(app.connected[2]);
    assert!(home_dir.join(".grok/hooks/langspan.json").is_file());
    assert_plain(&screen(&app, 80, 24));
}

fn public_screen(app: &App, width: u16, height: u16) -> String {
    draw(width, height, |frame| super::render(frame, app))
}

#[test]
fn enter_in_new_swarm_delivers_goal_and_counts_to_launcher_exactly_once() {
    use std::sync::{Arc, Mutex};

    let launched: Arc<Mutex<Vec<SwarmLaunch>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&launched);
    let mut app = App::default()
        .with_hosts(HostStatus {
            detected: [true, true, false, false, false],
            connected: [true, true, false, false, false],
        })
        .with_launcher(Arc::new(move |req| {
            sink.lock().expect("lock").push(req.clone());
            Ok(())
        }));

    assert!(!app.handle_key(KeyCode::Char('n')));
    for ch in "Ship faster checks".chars() {
        assert!(!app.handle_key(KeyCode::Char(ch)));
    }
    assert!(!app.handle_key(KeyCode::Down));
    assert!(!app.handle_key(KeyCode::Right));
    assert!(!app.handle_key(KeyCode::Enter));

    assert!(app.new_swarm.is_none());
    let recorded = launched.lock().expect("lock").clone();
    assert_eq!(
        recorded,
        vec![SwarmLaunch {
            goal: "Ship faster checks".into(),
            agents: vec![(0, 1), (1, 2)],
        }]
    );

    app.on_tick();
    app.on_tick();
    assert_eq!(launched.lock().expect("lock").len(), 1);

    let req = recorded[0]
        .goal_message_request(&super::model::Started {
            swarm_id: "s1234".into(),
            workspace_id: "ws-1".into(),
            lead: "claude-code.lead".into(),
        })
        .expect("goal message request");
    let mut state = langspan_core::State::default();
    let reg = langspan_core::Command::WorkspaceRegister {
        workspace_id: "ws-1".into(),
        root: "/repo".into(),
    };
    let decision = langspan_core::decide(&state, &reg, "r-ws", 100);
    for event in &decision.events {
        langspan_core::apply(&mut state, event).expect("apply register");
    }
    for (n, session) in ["codex.bystander", "claude-code.lead"]
        .into_iter()
        .enumerate()
    {
        let join = langspan_core::Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "ws-1".into(),
            parent: None,
            headless: false,
        };
        let decision = langspan_core::decide(&state, &join, &format!("r-join-{n}"), 150);
        for event in &decision.events {
            langspan_core::apply(&mut state, event).expect("apply join");
        }
    }
    let decision = langspan_core::decide(&state, &req.command, &req.request_id, 200);
    assert!(
        !matches!(decision.outcome, langspan_core::Outcome::Error { .. }),
        "{:?}",
        decision.outcome
    );
    for event in &decision.events {
        langspan_core::apply(&mut state, event).expect("apply goal");
    }
    let messages = state.messages().get("ws-1").expect("workspace messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text, "Ship faster checks");
    assert_eq!(messages[0].from, None);
    assert_eq!(
        messages[0].to,
        langspan_core::Recipient::Session {
            session_id: "claude-code.lead".into()
        }
    );
}

#[test]
fn new_swarm_validates_launch_capability_and_max_four_agents_without_losing_goal() {
    use std::sync::{Arc, Mutex};

    let launched: Arc<Mutex<Vec<SwarmLaunch>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&launched);
    let mut with_cursor = App::default()
        .with_hosts(HostStatus {
            detected: [true, false, false, false, true],
            connected: [true, false, false, false, true],
        })
        .with_launcher(Arc::clone(&sink).into_launcher());
    assert!(!with_cursor.handle_key(KeyCode::Char('n')));
    assert_eq!(
        with_cursor.new_swarm.as_ref().expect("dialog").agents,
        vec![(0, 1)],
        "Cursor must not be given a default count of 1"
    );

    let mut direct_cursor = App::default().with_launcher(Arc::clone(&sink).into_launcher());
    direct_cursor.new_swarm = Some(super::new_swarm::NewSwarm::new([
        false, false, false, false, true,
    ]));
    for ch in "Keep this goal".chars() {
        assert!(!direct_cursor.handle_key(KeyCode::Char(ch)));
    }
    assert!(!direct_cursor.handle_key(KeyCode::Enter));
    let dialog = direct_cursor
        .new_swarm
        .as_ref()
        .expect("dialog stays open for unsupported host");
    assert_eq!(dialog.goal, "Keep this goal");
    assert!(direct_cursor.launch_error().is_some());
    assert!(launched.lock().expect("lock").is_empty());
    assert_plain(&screen(&direct_cursor, 80, 24));

    let mut over_limit = App::default()
        .with_hosts(HostStatus {
            detected: [true, true, false, false, false],
            connected: [true, true, false, false, false],
        })
        .with_launcher(sink.into_launcher());
    assert!(!over_limit.handle_key(KeyCode::Char('n')));
    for ch in "Fix flaky tests".chars() {
        assert!(!over_limit.handle_key(KeyCode::Char(ch)));
    }
    assert!(!over_limit.handle_key(KeyCode::Right));
    assert!(!over_limit.handle_key(KeyCode::Right));
    assert!(!over_limit.handle_key(KeyCode::Down));
    assert!(!over_limit.handle_key(KeyCode::Right));
    assert!(!over_limit.handle_key(KeyCode::Enter));

    let dialog = over_limit
        .new_swarm
        .as_ref()
        .expect("dialog stays open when total exceeds 4");
    assert_eq!(dialog.goal, "Fix flaky tests");
    assert!(over_limit.launch_error().is_some());
    assert!(launched.lock().expect("lock").is_empty());
    let err_screen = screen(&over_limit, 80, 24);
    assert!(err_screen.contains('4'), "{err_screen}");
    assert_plain(&err_screen);

    assert!(!over_limit.handle_key(KeyCode::Left));
    assert!(!over_limit.handle_key(KeyCode::Enter));
    assert!(over_limit.new_swarm.is_none());
    assert!(over_limit.launch_error().is_none());
    assert_eq!(
        *launched.lock().expect("lock"),
        vec![SwarmLaunch {
            goal: "Fix flaky tests".into(),
            agents: vec![(0, 3), (1, 1)],
        }]
    );
}

trait IntoLauncher {
    fn into_launcher(self) -> super::model::SwarmLaunchFn;
}

impl IntoLauncher for std::sync::Arc<std::sync::Mutex<Vec<SwarmLaunch>>> {
    fn into_launcher(self) -> super::model::SwarmLaunchFn {
        std::sync::Arc::new(move |req| {
            self.lock().expect("lock").push(req.clone());
            Ok(())
        })
    }
}

#[test]
fn skipped_coordinator_autostart_does_not_confirm_ready_and_shows_reason() {
    use std::sync::Arc;

    let dir = TempDir::new("skip-coord");
    let home_dir = dir.path().join("h");
    let state_dir = dir.path().join("s");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    let home = UserHome::new(Some(home_dir)).expect("explicit home");

    let mut app = App::with_env(Some("1"), None)
        .with_home(&home, &state_dir)
        .with_coordinator_probe(Arc::new(|_| {
            crate::ipc::autostart::Outcome::Skipped("disabled")
        }));

    assert!(!app.handle_key(KeyCode::Enter));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        app.on_tick();
        if app.setup_error.is_some()
            || app
                .onboarding
                .as_ref()
                .is_some_and(|setup| setup.phase == Phase::Done)
        {
            break;
        }
        std::thread::yield_now();
    }

    assert_eq!(
        app.onboarding
            .as_ref()
            .expect("onboarding stays open")
            .phase,
        Phase::Connecting
    );
    assert!(!app.connected[1]);
    let error = app.setup_error.as_deref().expect("skipped reason recorded");
    assert!(
        error.contains("disabled") || error.contains("LANGSPAN_AUTOSTART"),
        "expected unavailable reason, got: {error}"
    );
    let shown = screen(&app, 80, 24);
    assert!(
        shown.contains("Codex          ✓ Connected  ○ Ready"),
        "{shown}"
    );
    assert!(!shown.contains("✓ Ready"), "{shown}");
}

#[test]
fn onboarding_verification_runs_off_input_loop_and_esc_cancels_immediately() {
    use std::{
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };

    let dir = TempDir::new("nonblock");
    let home_dir = dir.path().join("h");
    let state_dir = dir.path().join("s");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    let home = UserHome::new(Some(home_dir)).expect("explicit home");

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    let mut app = App::with_env(Some("1"), None)
        .with_home(&home, &state_dir)
        .without_coordinator()
        .with_verify_hook(Arc::new(move |_| {
            let _ = entered_tx.send(());
            let _ = release_rx
                .lock()
                .expect("lock")
                .recv_timeout(Duration::from_millis(350));
        }));

    assert!(!app.handle_key(KeyCode::Enter));

    let tick_start = Instant::now();
    app.on_tick();
    let first_tick = tick_start.elapsed();
    let _ = entered_rx.recv_timeout(Duration::from_millis(500));

    let second_start = Instant::now();
    app.on_tick();
    let second_tick = second_start.elapsed();
    assert!(
        first_tick < Duration::from_millis(150) && second_tick < Duration::from_millis(150),
        "on_tick blocked on verification: first={first_tick:?} second={second_tick:?}"
    );

    let esc_start = Instant::now();
    assert!(!app.handle_key(KeyCode::Esc));
    assert!(esc_start.elapsed() < Duration::from_millis(150));
    assert!(app.onboarding.is_none());
    assert_eq!(app.layout, 0);

    let _ = release_tx.send(());
}

#[test]
fn no_animation_keeps_onboarding_spinner_still_while_setup_completes() {
    use std::{
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };

    let dir = TempDir::new("still-spin");
    let home_dir = dir.path().join("h");
    let state_dir = dir.path().join("s");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    let home = UserHome::new(Some(home_dir)).expect("explicit home");

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    let mut app = App::with_env(Some("1"), None)
        .with_home(&home, &state_dir)
        .without_coordinator()
        .with_verify_hook(Arc::new(move |_| {
            let _ = entered_tx.send(());
            let _ = release_rx
                .lock()
                .expect("lock")
                .recv_timeout(Duration::from_secs(5));
        }));

    assert!(!app.handle_key(KeyCode::Enter));
    assert!(
        entered_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "setup worker did not reach verification"
    );
    app.on_tick();
    let before = screen(&app, 80, 24);
    assert!(
        before.contains("Codex          ✓ Connected  ○ Ready"),
        "{before}"
    );
    let frame_before = app.onboarding.as_ref().expect("onboarding").frame;

    for _ in 0..4 {
        app.on_tick();
        assert_eq!(
            app.onboarding.as_ref().expect("onboarding").frame,
            frame_before,
            "spinner frame must stay still when LANGSPAN_NO_ANIMATION=1"
        );
        assert_eq!(
            screen(&app, 80, 24),
            before,
            "spinner glyph must stay still when LANGSPAN_NO_ANIMATION=1"
        );
    }

    let _ = release_tx.send(());
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        app.on_tick();
        if app
            .onboarding
            .as_ref()
            .is_some_and(|setup| setup.phase == Phase::Done)
        {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(
        app.onboarding.as_ref().expect("onboarding").phase,
        Phase::Done
    );
    assert!(app.connected[1]);

    let mut animated = App {
        motion: super::motion::Motion::live(),
        onboarding: Some(super::onboarding::Onboarding::new([
            false, true, false, false, false,
        ])),
        ..App::default()
    };
    animated
        .onboarding
        .as_mut()
        .expect("onboarding")
        .key(KeyCode::Enter);
    let live_before = screen(&animated, 80, 24);
    animated.on_tick();
    assert_eq!(animated.onboarding.as_ref().expect("onboarding").frame, 1);
    assert_ne!(screen(&animated, 80, 24), live_before);
}

#[test]
fn public_tui_render_shows_new_swarm_footer_on_progress_and_map() {
    let mut app = App::default();
    for (tab_key, expected_layout) in [(KeyCode::Char('1'), 0), (KeyCode::Char('2'), 1)] {
        assert!(!app.handle_key(tab_key));
        assert_eq!(app.layout, expected_layout);
        for (width, height) in [(80, 24), (120, 36)] {
            let text = public_screen(&app, width, height);
            assert!(
                text.contains("n new swarm"),
                "public tui::render missing footer hint on layout {expected_layout} at {width}x{height}:\n{text}"
            );
            assert_plain(&text);
        }
    }
}

#[test]
fn home_resolution_failure_surfaces_error_and_keeps_tools_unavailable() {
    let mut app = App::from_env_with(
        Some("1"),
        None,
        Err("choose --home; HOME is not set".into()),
    );
    assert_eq!(app.connected, [false; 5]);
    assert!(app.onboarding.is_some());
    let error = app
        .setup_error
        .as_deref()
        .expect("home detection error surfaced");
    assert!(error.contains("HOME is not set"), "{error}");

    for rendered in [screen(&app, 80, 24), public_screen(&app, 80, 24)] {
        assert!(rendered.contains("No AI coding tools found."), "{rendered}");
        assert!(rendered.contains("HOME is not set"), "{rendered}");
    }

    assert!(!app.handle_key(KeyCode::Esc));
    assert!(!app.handle_key(KeyCode::Char('n')));
    assert!(
        app.new_swarm
            .as_ref()
            .expect("dialog open")
            .agents
            .is_empty(),
        "unverified tools must stay unavailable"
    );
}

#[test]
fn onboarding_written_hooks_match_setup_defaults_with_usage_off() {
    use crate::install::{
        Presence, Vendor, grok, is_user_managed_for, managed_hooks, parse_user_hook, read,
    };

    let dir = TempDir::new("setup-defaults");
    let home_dir = dir.path().join("h");
    let state_dir = dir.path().join("s");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(home_dir.join(".grok")).expect("create grok dir");
    let home = UserHome::new(Some(home_dir.clone())).expect("explicit home");

    let mut app = App::with_env(Some("1"), None)
        .with_home(&home, &state_dir)
        .without_coordinator();
    assert!(!app.handle_key(KeyCode::Enter));

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        app.on_tick();
        if app
            .onboarding
            .as_ref()
            .is_some_and(|setup| setup.phase == Phase::Done)
            || app.setup_error.is_some()
        {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(
        app.onboarding.as_ref().expect("onboarding").phase,
        Phase::Done,
        "setup_error={:?}",
        app.setup_error
    );

    let codex_settings = read(&home_dir.join(".codex/hooks.json"))
        .expect("read codex hooks")
        .expect("codex hooks.json exists");
    let codex_hooks = managed_hooks(&codex_settings, |hook| {
        is_user_managed_for(Vendor::Codex, hook)
    });
    assert!(!codex_hooks.is_empty(), "expected Codex user hooks");
    for hook in &codex_hooks {
        let parsed = parse_user_hook(Vendor::Codex, hook).expect("parse Codex user hook");
        assert!(!parsed.usage, "onboarding must keep usage off by default");
        assert!(
            parsed.share_prompt,
            "onboarding must match langspan setup prompt-summary default"
        );
        assert!(!parsed.outline_reads);
        assert_eq!(parsed.presence, Presence::default());
    }

    let grok_settings = read(&home_dir.join(".grok/hooks/langspan.json"))
        .expect("read grok hooks")
        .expect("grok hooks file exists");
    let grok_hooks = managed_hooks(&grok_settings, grok::managed);
    assert!(!grok_hooks.is_empty(), "expected Grok user hooks");
    for hook in &grok_hooks {
        let parsed = grok::registration(hook).expect("parse Grok user hook");
        assert!(!parsed.usage, "onboarding must keep usage off for Grok");
        assert!(
            parsed.share_prompt,
            "onboarding must match langspan setup prompt-summary default for Grok"
        );
        assert!(!parsed.outline_reads);
        assert_eq!(parsed.presence, Presence::default());
    }
}

#[test]
fn public_onboarding_render_truncates_long_setup_errors_like_shell() {
    let long_error = "failed to write configuration file because the path is unusually long and exceeds forty terminal columns";
    let app = App::from_env_with(Some("1"), None, Err(long_error.into()));
    let public = public_screen(&app, 40, 24);
    let shell_view = screen(&app, 40, 24);
    assert_eq!(public, shell_view);
    assert!(
        public.contains('…'),
        "expected truncated error line:\n{public}"
    );
}

#[cfg(not(windows))]
#[test]
fn real_swarm_launch_succeeds_in_repo_with_claude_project_hook() {
    use std::sync::{Arc, Mutex};

    let dir = TempDir::new("proj-launch");
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    let repo_dir = dir.path().join("repo");
    let fallback_repo = dir.path().join("fallback");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");
    fs::create_dir_all(&repo_dir).expect("create repo dir");
    fs::create_dir_all(&fallback_repo).expect("create fallback repo dir");

    for dir in [&repo_dir, &fallback_repo] {
        let status = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(dir)
            .status()
            .expect("init temp repo");
        assert!(status.success());
    }

    let canonical_repo = repo_dir.canonicalize().expect("canonicalize repo");
    let registration = crate::install::Registration {
        executable: PathBuf::from("langspan"),
        state_dir: state_dir.clone(),
        workspace_id: "proj-ws-1".into(),
        root: canonical_repo.clone(),
        share_prompt: true,
        code_briefing: true,
        presence: crate::install::Presence::default(),
        outline_reads: false,
        usage: false,
    };
    let settings =
        crate::install::plan(None, Some(&registration)).expect("plan Claude project hook");
    let project_hook = canonical_repo.join(".claude/settings.local.json");
    fs::create_dir_all(project_hook.parent().expect("hook parent")).expect("create .claude");
    fs::write(
        &project_hook,
        crate::install::json_bytes(&settings).expect("encode Claude project hook"),
    )
    .expect("write Claude project hook");

    let home = UserHome::new(Some(home_dir)).expect("explicit home");
    connect_tool_for_home(1, &home, &state_dir).expect("connect Codex user hooks");

    let recorded: Arc<Mutex<Vec<(SwarmLaunch, String, PathBuf)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&recorded);
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(&repo_dir)
        .with_launch_start(Arc::new(move |launch, _state, workspace_id, root| {
            sink.lock().expect("lock").push((
                launch.clone(),
                workspace_id.to_owned(),
                root.to_path_buf(),
            ));
            Ok(())
        }));
    assert!(app.onboarding.is_none());

    assert!(!app.handle_key(KeyCode::Char('n')));
    for ch in "Launch with project hook".chars() {
        assert!(!app.handle_key(KeyCode::Char(ch)));
    }
    assert!(!app.handle_key(KeyCode::Enter));
    assert!(app.new_swarm.as_ref().is_some_and(|dialog| dialog.starting));

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.launch_in_flight() {
        app.on_tick();
        std::thread::yield_now();
    }
    assert!(!app.launch_in_flight(), "launch runner did not finish");
    assert!(app.new_swarm.is_none());
    assert_eq!(
        app.launch_error(),
        None,
        "unexpected launch error: {:?}",
        app.launch_error()
    );
    let launches = recorded.lock().expect("lock").clone();
    assert_eq!(
        launches,
        vec![(
            SwarmLaunch {
                goal: "Launch with project hook".into(),
                agents: vec![(1, 1)],
            },
            "proj-ws-1".into(),
            canonical_repo,
        )]
    );

    let fallback_recorded: Arc<Mutex<Vec<(SwarmLaunch, String, PathBuf)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let fallback_sink = Arc::clone(&fallback_recorded);
    let mut fallback_app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(&fallback_repo)
        .with_launch_start(Arc::new(move |launch, _state, workspace_id, root| {
            fallback_sink.lock().expect("lock").push((
                launch.clone(),
                workspace_id.to_owned(),
                root.to_path_buf(),
            ));
            Ok(())
        }));
    assert!(!fallback_app.handle_key(KeyCode::Char('n')));
    for ch in "Launch with user hook".chars() {
        assert!(!fallback_app.handle_key(KeyCode::Char(ch)));
    }
    assert!(!fallback_app.handle_key(KeyCode::Enter));
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && fallback_app.launch_in_flight() {
        fallback_app.on_tick();
        std::thread::yield_now();
    }
    assert!(!fallback_app.launch_in_flight());
    assert_eq!(fallback_app.launch_error(), None);
    let canonical_fallback = fallback_repo
        .canonicalize()
        .expect("canonicalize fallback repo");
    assert_eq!(
        fallback_recorded.lock().expect("lock").clone(),
        vec![(
            SwarmLaunch {
                goal: "Launch with user hook".into(),
                agents: vec![(1, 1)],
            },
            crate::ids::user_workspace_id(&canonical_fallback),
            canonical_fallback,
        )]
    );
}
