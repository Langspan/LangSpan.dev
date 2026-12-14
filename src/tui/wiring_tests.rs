use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use crossterm::event::KeyCode;

use super::{
    model::{App, HostStatus, SwarmLaunch},
    onboarding::{
        Phase,
        tests::{assert_plain, draw},
    },
    shell,
};
use crate::{
    cli::setup::{Mode, user_install},
    install::user_install::detect::UserHome,
};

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

    let mut options = BTreeMap::from([
        ("--home".into(), home_dir.to_string_lossy().into_owned()),
        (
            "--state-dir".into(),
            state_dir.to_string_lossy().into_owned(),
        ),
        ("--hosts".into(), "codex".into()),
        ("--skill".into(), String::new()),
    ]);
    user_install(true, &mut options, Mode::GuideApply).expect("install codex");

    let home = UserHome::new(Some(home_dir)).expect("explicit home");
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
        assert!(before.contains("n new swarm"), "{before}");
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
    let mut app = App::default().with_hosts(HostStatus {
        detected: [true, true, false, false, false],
        connected: [true, true, false, false, false],
    });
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

    for _ in 0..8 {
        app.on_tick();
        assert_eq!(app.motion.tick, 0);
        assert_plain(&screen(&app, 80, 24));
        if app
            .onboarding
            .as_ref()
            .is_some_and(|setup| setup.phase == Phase::Done)
        {
            break;
        }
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
    app.on_tick();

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
    for _ in 0..8 {
        app.on_tick();
        if app
            .onboarding
            .as_ref()
            .is_some_and(|setup| setup.phase == Phase::Done)
        {
            break;
        }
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
