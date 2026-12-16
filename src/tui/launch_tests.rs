use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{
    launch::{Effect, Session},
    model::{App, HostStatus, connect_tool_for_home},
    onboarding::tests::{assert_plain, draw},
    shell,
};
use crate::install::user_install::detect::UserHome;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ls-b4-{label}-{}-{id}", std::process::id()));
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

fn codex_home(dir: &TempDir) -> (UserHome, PathBuf) {
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");
    let home = UserHome::new(Some(home_dir)).expect("explicit home");
    connect_tool_for_home(1, &home, &state_dir).expect("connect Codex user hooks");
    (home, state_dir)
}

fn press(session: &mut Session, code: KeyCode) -> Effect {
    session.key(KeyEvent::new(code, KeyModifiers::empty()))
}

fn screen(app: &App) -> String {
    draw(80, 24, |frame| shell::render(frame, app))
}

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.launch_in_flight() {
        app.on_tick();
        std::thread::yield_now();
    }
    assert!(!app.launch_in_flight(), "launch runner did not finish");
}

#[test]
fn n_in_the_real_session_offers_only_the_connected_tools() {
    let dir = TempDir::new("connected");
    let (home, state_dir) = codex_home(&dir);
    let mut session =
        Session::open(None, [false, true, false, false, false], true).with_home(&home, &state_dir);

    assert!(matches!(
        press(&mut session, KeyCode::Char('n')),
        Effect::Stay
    ));

    assert_eq!(session.app.connected, [false, true, false, false, false]);
    let dialog = session.app.new_swarm.as_ref().expect("dialog open");
    assert_eq!(dialog.agents, vec![(1, 1)]);
    let shown = screen(&session.app);
    assert!(!shown.contains("Grok Build"), "{shown}");
    assert!(!shown.contains("Antigravity"), "{shown}");
}

#[test]
fn typing_q_in_the_goal_does_not_quit_the_session() {
    let dir = TempDir::new("quit");
    let (home, state_dir) = codex_home(&dir);
    let mut session =
        Session::open(None, [false, true, false, false, false], true).with_home(&home, &state_dir);
    press(&mut session, KeyCode::Char('n'));
    for ch in "quick fix".chars() {
        assert!(matches!(
            press(&mut session, KeyCode::Char(ch)),
            Effect::Stay
        ));
    }
    assert_eq!(
        session.app.new_swarm.as_ref().expect("dialog open").goal,
        "quick fix"
    );
}

#[test]
fn enter_without_a_launch_target_keeps_the_dialog_and_says_why() {
    let mut app = App::default().with_hosts(HostStatus {
        detected: [false, true, false, false, false],
        connected: [false, true, false, false, false],
    });
    assert!(!app.handle_key(KeyCode::Char('n')));
    for ch in "Fix flaky tests".chars() {
        assert!(!app.handle_key(KeyCode::Char(ch)));
    }
    assert!(!app.handle_key(KeyCode::Enter));

    let dialog = app
        .new_swarm
        .as_ref()
        .expect("Enter must not close silently");
    assert_eq!(dialog.goal, "Fix flaky tests");
    let error = app.launch_error().expect("launch error shown").to_owned();
    let shown = screen(&app);
    assert!(shown.contains("╭ New swarm"), "{shown}");
    assert!(shown.contains(&error), "{shown}");
    assert_plain(&shown);
}

#[test]
fn a_failed_launch_reopens_the_dialog_with_the_goal_and_the_error() {
    let dir = TempDir::new("failed");
    let (home, state_dir) = codex_home(&dir);
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(dir.path().join("missing"))
        .with_launch_start(Arc::new(|_, _, _, _| Ok(())));
    assert!(app.onboarding.is_none());

    assert!(!app.handle_key(KeyCode::Char('n')));
    for ch in "Ship it".chars() {
        assert!(!app.handle_key(KeyCode::Char(ch)));
    }
    assert!(!app.handle_key(KeyCode::Right));
    assert!(!app.handle_key(KeyCode::Enter));
    settle(&mut app);

    let error = app.launch_error().expect("launch error shown").to_owned();
    let dialog = app
        .new_swarm
        .as_ref()
        .expect("dialog reopens after a failed launch");
    assert_eq!(dialog.goal, "Ship it");
    assert_eq!(dialog.agents, vec![(1, 2)]);
    let shown = screen(&app);
    assert!(shown.contains("╭ New swarm"), "{shown}");
    assert!(shown.contains(&error), "{shown}");
}

#[test]
fn a_started_swarm_closes_the_dialog_and_shows_progress() {
    let dir = TempDir::new("started");
    let (home, state_dir) = codex_home(&dir);
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("create repo dir");
    let status = std::process::Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&repo)
        .status()
        .expect("init temp repo");
    assert!(status.success());
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(&repo)
        .with_launch_start(Arc::new(|_, _, _, _| Ok(())));
    app.layout = 1;

    assert!(!app.handle_key(KeyCode::Char('n')));
    for ch in "Ship it".chars() {
        assert!(!app.handle_key(KeyCode::Char(ch)));
    }
    assert!(!app.handle_key(KeyCode::Enter));
    settle(&mut app);

    assert_eq!(app.launch_error(), None);
    assert!(app.new_swarm.is_none());
    assert_eq!(app.layout, 0);
}
