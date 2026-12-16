use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{
    launch::{Effect, Session},
    model::{App, HostStatus, SwarmLaunch},
    onboarding::tests::assert_plain,
    shell::text,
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

pub(super) fn connect_codex(home: &Path, state_dir: &Path) {
    let mut options = std::collections::BTreeMap::from([
        ("--home".to_owned(), home.display().to_string()),
        ("--state-dir".to_owned(), state_dir.display().to_string()),
        ("--hosts".to_owned(), "codex".to_owned()),
        ("--grok".to_owned(), "no".to_owned()),
    ]);
    crate::cli::setup::user_install(true, &mut options, crate::cli::setup::Mode::Apply)
        .expect("connect Codex user hooks");
}

fn codex_home(dir: &TempDir) -> (UserHome, PathBuf) {
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");
    connect_codex(&home_dir, &state_dir);
    let home = UserHome::new(Some(home_dir)).expect("explicit home");
    (home, state_dir)
}

fn press(session: &mut Session, code: KeyCode) -> Effect {
    session.key(KeyEvent::new(code, KeyModifiers::empty()))
}

fn swarm(session: &mut Session, goal: &str) {
    for ch in format!("/swarm {goal}").chars() {
        assert!(matches!(press(session, KeyCode::Char(ch)), Effect::Stay));
    }
    assert!(matches!(press(session, KeyCode::Enter), Effect::Stay));
}

fn settle(session: &mut Session) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && session.app.launch_in_flight() {
        session.tick();
        std::thread::yield_now();
    }
    assert!(
        !session.app.launch_in_flight(),
        "launch runner did not finish"
    );
    session.tick();
}

fn printed(session: &mut Session) -> String {
    text(&session.scrollback(100), 100).join("\n")
}

type Launches = Arc<Mutex<Vec<SwarmLaunch>>>;

fn recorded(app: App) -> (App, Launches) {
    let launches: Launches = Arc::default();
    let seen = Arc::clone(&launches);
    let app = app.with_launcher(Arc::new(move |launch: &SwarmLaunch| {
        seen.lock().expect("launches").push(launch.clone());
        Ok(())
    }));
    (app, launches)
}

#[test]
fn slash_swarm_in_the_real_session_starts_only_the_connected_tools() {
    let dir = TempDir::new("connected");
    let (home, state_dir) = codex_home(&dir);
    let mut session =
        Session::open(None, [false, true, false, false, false], true).with_home(&home, &state_dir);
    assert_eq!(session.app.connected, [false, true, false, false, false]);
    let (app, launches) = recorded(session.app.clone());
    session.app = app;
    swarm(&mut session, "Ship it");
    let launches = launches.lock().expect("launches").clone();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].agents, vec![(1, 1)]);
    assert_eq!(launches[0].goal, "Ship it");
}

#[test]
fn typing_q_in_the_prompt_does_not_quit_the_session() {
    let dir = TempDir::new("quit");
    let (home, state_dir) = codex_home(&dir);
    let mut session =
        Session::open(None, [false, true, false, false, false], true).with_home(&home, &state_dir);
    for ch in "/swarm quick fix".chars() {
        assert!(matches!(
            press(&mut session, KeyCode::Char(ch)),
            Effect::Stay
        ));
    }
    assert_eq!(session.input, "/swarm quick fix");
}

#[test]
fn a_swarm_without_a_launch_target_says_why() {
    let app = App::default().with_hosts(HostStatus {
        detected: [false, true, false, false, false],
        connected: [false, true, false, false, false],
    });
    let mut session = Session::with_app(app);
    printed(&mut session);
    swarm(&mut session, "Fix flaky tests");
    settle(&mut session);
    let error = session
        .app
        .launch_error()
        .expect("launch error shown")
        .to_owned();
    let shown = printed(&mut session);
    assert!(shown.contains("⏺ Could not start a swarm"), "{shown}");
    assert!(shown.contains(&error), "{shown}");
    assert_plain(&shown);
}

#[test]
fn a_failed_launch_prints_the_error() {
    let dir = TempDir::new("failed");
    let (home, state_dir) = codex_home(&dir);
    let app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(dir.path().join("missing"))
        .with_launch_start(Arc::new(|_, _, _, _| Ok(())));
    assert_eq!(app.connected, [false, true, false, false, false]);
    let mut session = Session::with_app(app);
    printed(&mut session);
    swarm(&mut session, "Ship it");
    settle(&mut session);
    let error = session
        .app
        .launch_error()
        .expect("launch error shown")
        .to_owned();
    let shown = printed(&mut session);
    assert!(shown.contains("⏺ Could not start a swarm"), "{shown}");
    assert!(shown.contains(&error), "{shown}");
}

fn repo(dir: &TempDir) -> PathBuf {
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("create repo dir");
    let status = std::process::Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&repo)
        .status()
        .expect("init temp repo");
    assert!(status.success());
    repo
}

#[cfg(not(windows))]
#[test]
fn a_started_swarm_is_printed_in_the_transcript() {
    let dir = TempDir::new("started");
    let (home, state_dir) = codex_home(&dir);
    let app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(|_, _, _, _| Ok(())));
    let mut session = Session::with_app(app);
    printed(&mut session);
    swarm(&mut session, "Ship it");
    settle(&mut session);
    assert_eq!(session.app.launch_error(), None);
    assert_eq!(
        printed(&mut session),
        "\n> /swarm Ship it\n⏺ Swarm started\n  ⎿  Ship it"
    );
}

#[cfg(not(windows))]
#[test]
fn claude_is_offered_by_the_plugin_setting_nearest_the_workspace() {
    let dir = TempDir::new("plugin");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(&state_dir).expect("create state dir");
    let home = UserHome::new(Some(dir.path().join("home"))).expect("explicit home");
    let repo = repo(&dir);
    let plugin = |path: PathBuf, on: bool| {
        fs::create_dir_all(path.parent().expect("settings parent")).expect("create settings dir");
        let settings = serde_json::json!({"enabledPlugins": {"langspan@langspan": on}});
        fs::write(path, settings.to_string()).expect("write settings");
    };
    plugin(repo.join(".claude/settings.json"), true);
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(&repo);
    app.refresh_hosts();
    assert!(app.connected[0], "the workspace plugin covers this repo");

    plugin(home.files(crate::install::Vendor::ClaudeCode).hooks, true);
    plugin(repo.join(".claude/settings.local.json"), false);
    app.refresh_hosts();
    assert!(!app.connected[0], "the workspace turned the plugin off");
}

#[cfg(not(windows))]
fn write_settings(path: PathBuf, settings: &serde_json::Value) {
    fs::create_dir_all(path.parent().expect("settings parent")).expect("create settings dir");
    fs::write(path, settings.to_string()).expect("write settings");
}

#[cfg(not(windows))]
#[test]
fn claude_is_not_offered_when_the_workspace_disables_all_hooks() {
    let dir = TempDir::new("disabled");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(&state_dir).expect("create state dir");
    let home = UserHome::new(Some(dir.path().join("home"))).expect("explicit home");
    let repo = repo(&dir);
    write_settings(
        home.files(crate::install::Vendor::ClaudeCode).hooks,
        &serde_json::json!({"enabledPlugins": {"langspan@langspan": true}}),
    );
    write_settings(
        repo.join(".claude/settings.local.json"),
        &serde_json::json!({"disableAllHooks": true}),
    );
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(&repo);
    app.refresh_hosts();
    assert!(!app.connected[0], "disableAllHooks stops the launch");
}

#[cfg(not(windows))]
#[test]
fn claude_is_offered_from_a_subdirectory_by_the_root_plugin_setting() {
    let dir = TempDir::new("subdir");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(&state_dir).expect("create state dir");
    let home = UserHome::new(Some(dir.path().join("home"))).expect("explicit home");
    let repo = repo(&dir);
    write_settings(
        repo.join(".claude/settings.json"),
        &serde_json::json!({"enabledPlugins": {"langspan@langspan": true}}),
    );
    let sub = repo.join("src/deep");
    fs::create_dir_all(&sub).expect("create subdirectory");
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(&sub);
    app.refresh_hosts();
    assert!(
        app.connected[0],
        "the repository root's plugin covers its subdirectory"
    );
}

#[cfg(windows)]
#[test]
fn windows_refuses_the_launch_in_the_transcript() {
    let dir = TempDir::new("windows");
    let (home, state_dir) = codex_home(&dir);
    let app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(|_, _, _, _| Ok(())));
    let mut session = Session::with_app(app);
    swarm(&mut session, "Ship it");
    settle(&mut session);
    let error = session
        .app
        .launch_error()
        .expect("refusal shown")
        .to_owned();
    assert!(error.contains("Windows"), "{error}");
    assert!(printed(&mut session).contains(&error));
}

#[test]
fn a_tool_connected_during_onboarding_is_used_by_slash_swarm() {
    let dir = TempDir::new("onboard");
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");
    let home = UserHome::new(Some(home_dir.clone())).expect("explicit home");
    let mut session =
        Session::open(None, [false, true, false, false, false], false).with_home(&home, &state_dir);
    assert_eq!(session.app.connected, [false; 5]);

    assert!(matches!(
        press(&mut session, KeyCode::Enter),
        Effect::Install
    ));
    session.begin_install(move |progress| {
        connect_codex(&home_dir, &state_dir);
        progress
            .send(super::launch::Progress::Finished(vec![(1, 2)], None))
            .expect("report completion");
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        session.tick();
        let shown = printed(&mut session);
        if shown.contains("⏺ Connected Codex") {
            break;
        }
        assert!(Instant::now() < deadline, "install did not finish");
    }
    assert!(session.app.connected[1]);
    let (app, launches) = recorded(session.app.clone());
    session.app = app;
    swarm(&mut session, "Ship it");
    assert_eq!(
        launches
            .lock()
            .expect("launches")
            .first()
            .map(|l| l.agents.clone()),
        Some(vec![(1, 1)])
    );
}

type Gate = Arc<std::sync::Mutex<std::sync::mpsc::Receiver<Option<String>>>>;

fn gated() -> (Gate, std::sync::mpsc::Sender<Option<String>>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (Arc::new(std::sync::Mutex::new(rx)), tx)
}

#[cfg(not(windows))]
#[test]
fn a_second_swarm_waits_while_the_first_starts() {
    let dir = TempDir::new("pending");
    let (home, state_dir) = codex_home(&dir);
    let (gate, release) = gated();
    let app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(move |_, _, _, _| {
            let outcome = gate.lock().expect("gate").recv().unwrap_or(None);
            match outcome {
                None => Ok(()),
                Some(message) => Err(crate::Error::from(message).into()),
            }
        }));
    let mut session = Session::with_app(app);
    printed(&mut session);
    swarm(&mut session, "Ship it");
    for _ in 0..3 {
        session.tick();
    }
    swarm(&mut session, "Ship it again");
    assert!(
        printed(&mut session).contains("A swarm is already starting"),
        "the second goal waits"
    );

    let reason = "tmux could not open a window because the server refused the request. Install tmux 3.2 or later, then press Enter to try again.";
    release.send(Some(reason.into())).expect("release");
    settle(&mut session);
    let failed = printed(&mut session);
    let words = |s: &str| {
        s.split_whitespace()
            .filter(|w| *w != "⎿")
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(words(&failed).contains(reason), "{failed}");
    assert_plain(&failed);

    swarm(&mut session, "Ship it");
    release.send(None).expect("release");
    settle(&mut session);
    assert_eq!(session.app.launch_error(), None);
    assert!(printed(&mut session).contains("⏺ Swarm started"));
}

#[cfg(not(windows))]
#[test]
fn a_goal_that_failed_after_start_is_resent_to_that_swarm_without_new_panes() {
    use super::model::{LaunchFailure, Started};
    let dir = TempDir::new("unsent");
    let (home, state_dir) = codex_home(&dir);
    let swarm_started = Started {
        swarm_id: "s9".into(),
        workspace_id: "ws".into(),
        lead: "codex.lead".into(),
    };
    let starts = Arc::new(AtomicUsize::new(0));
    let sends: Arc<std::sync::Mutex<Vec<(String, Started)>>> = Arc::default();
    let (started, counted, sent) = (
        swarm_started.clone(),
        Arc::clone(&starts),
        Arc::clone(&sends),
    );
    let app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(move |_, _, _, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            Err(LaunchFailure {
                started: Some(started.clone()),
                error: "the coordinator closed the connection".into(),
            })
        }))
        .with_goal_send(Arc::new(move |goal, target| {
            sent.lock()
                .expect("lock")
                .push((goal.to_owned(), target.clone()));
            Ok(())
        }));
    let mut session = Session::with_app(app);
    printed(&mut session);
    swarm(&mut session, "Ship it");
    settle(&mut session);
    let error = session.app.launch_error().expect("error shown").to_owned();
    assert!(error.starts_with("Swarm s9 started"), "{error}");
    assert!(printed(&mut session).contains(&error));

    swarm(&mut session, "Ship it");
    settle(&mut session);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        *sends.lock().expect("lock"),
        vec![("Ship it".to_owned(), swarm_started)]
    );
    assert_eq!(session.app.launch_error(), None);
}

#[test]
fn slash_swarm_refuses_when_no_launchable_tool_is_connected() {
    for (connected, why) in [
        (
            [false; 5],
            "Connect Claude Code, Codex, Grok Build, or Antigravity first",
        ),
        (
            [false, false, false, false, true],
            "Cursor cannot launch in a swarm yet",
        ),
    ] {
        let (app, launches) = recorded(App::default().with_hosts(HostStatus {
            detected: connected,
            connected,
        }));
        let mut session = Session::with_app(app);
        printed(&mut session);
        swarm(&mut session, "Ship it");
        let shown = printed(&mut session);
        assert!(shown.contains(why), "{connected:?}\n{shown}");
        assert!(launches.lock().expect("launches").is_empty());
    }
}

#[test]
fn slash_swarm_starts_one_agent_of_each_connected_tool() {
    let (app, launches) = recorded(App::default().with_hosts(HostStatus {
        detected: [true, true, false, false, false],
        connected: [true, true, false, false, false],
    }));
    let mut session = Session::with_app(app);
    swarm(&mut session, "Add dark mode.");
    let launches = launches.lock().expect("launches").clone();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].agents, vec![(0, 1), (1, 1)]);
    assert_eq!(launches[0].goal, "Add dark mode.");
}
