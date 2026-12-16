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

fn card_text(shown: &str) -> String {
    let rows: Vec<Vec<char>> = shown.lines().map(|line| line.chars().collect()).collect();
    let Some((top, left, right)) = rows.iter().enumerate().find_map(|(y, row)| {
        let text: String = row.iter().collect();
        let title: Vec<char> = "╭ New swarm".chars().collect();
        let left = row
            .windows(title.len())
            .position(|w| w == title.as_slice())?;
        let right = left + row.iter().skip(left).position(|c| *c == '╮')?;
        text.contains("╭ New swarm").then_some((y, left, right))
    }) else {
        return String::new();
    };
    rows.iter()
        .skip(top + 1)
        .take_while(|row| row.get(left) != Some(&'╰'))
        .map(|row| {
            let inside: String = row.iter().take(right).skip(left + 1).collect();
            inside.trim().to_owned()
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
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
    assert!(!shown.contains("[x] Grok Build"), "{shown}");
    assert!(!shown.contains("[x] Antigravity"), "{shown}");
    assert!(shown.contains("Grok Build   not connected"), "{shown}");
    assert!(shown.contains("Antigravity  not connected"), "{shown}");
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
    assert!(card_text(&shown).contains(&error), "{shown}");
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
    assert!(card_text(&shown).contains(&error), "{shown}");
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

fn type_goal(app: &mut App, goal: &str) {
    assert!(!app.handle_key(KeyCode::Char('n')));
    for ch in goal.chars() {
        assert!(!app.handle_key(KeyCode::Char(ch)));
    }
}

#[cfg(not(windows))]
#[test]
fn a_started_swarm_closes_the_dialog_and_shows_progress() {
    let dir = TempDir::new("started");
    let (home, state_dir) = codex_home(&dir);
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(|_, _, _, _| Ok(())));
    app.layout = 1;

    type_goal(&mut app, "Ship it");
    assert!(!app.handle_key(KeyCode::Enter));
    settle(&mut app);

    assert_eq!(app.launch_error(), None);
    assert!(app.new_swarm.is_none());
    assert_eq!(app.layout, 0);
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
    assert!(app.can_launch());

    plugin(home.files(crate::install::Vendor::ClaudeCode).hooks, true);
    plugin(repo.join(".claude/settings.local.json"), false);
    app.refresh_hosts();
    assert!(!app.connected[0], "the workspace turned the plugin off");
    assert!(!app.can_launch());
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
    assert!(!app.can_launch());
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
    assert!(app.can_launch());
}

#[cfg(windows)]
#[test]
fn windows_refuses_the_launch_inside_the_dialog() {
    let dir = TempDir::new("windows");
    let (home, state_dir) = codex_home(&dir);
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(|_, _, _, _| Ok(())));

    type_goal(&mut app, "Ship it");
    assert!(!app.handle_key(KeyCode::Enter));
    settle(&mut app);

    let error = app.launch_error().expect("refusal shown").to_owned();
    assert!(error.contains("Windows"), "{error}");
    assert_eq!(
        app.new_swarm.as_ref().expect("dialog stays open").goal,
        "Ship it"
    );
}

#[test]
fn a_tool_connected_during_onboarding_is_offered_by_n() {
    let dir = TempDir::new("onboard");
    let home_dir = dir.path().join("home");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(home_dir.join(".codex")).expect("create codex dir");
    fs::create_dir_all(&state_dir).expect("create state dir");
    let home = UserHome::new(Some(home_dir)).expect("explicit home");
    let mut session =
        Session::open(None, [false, true, false, false, false], false).with_home(&home, &state_dir);
    assert_eq!(session.app.connected, [false; 5]);

    assert!(matches!(
        press(&mut session, KeyCode::Enter),
        Effect::Install
    ));
    session.begin_install(move |progress| {
        connect_tool_for_home(1, &home, &state_dir).expect("connect Codex user hooks");
        progress
            .send(super::launch::Progress::Finished(vec![(1, 2)], None))
            .expect("report completion");
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !draw(80, 24, |frame| session.render(frame)).contains("Setup complete") {
        assert!(Instant::now() < deadline, "install did not finish");
        session.tick();
    }
    assert!(matches!(press(&mut session, KeyCode::Enter), Effect::Stay));
    let shown = draw(80, 24, |frame| session.render(frame));
    assert!(shown.contains("Progress"), "{shown}");
    assert_eq!(shown.contains("n new swarm"), cfg!(unix), "{shown}");
    assert!(session.app.connected[1]);
    assert!(matches!(
        press(&mut session, KeyCode::Char('n')),
        Effect::Stay
    ));

    let dialog = session.app.new_swarm.as_ref().expect("dialog open");
    assert_eq!(dialog.agents, vec![(1, 1)]);
}

type Gate = Arc<std::sync::Mutex<std::sync::mpsc::Receiver<Option<String>>>>;

fn gated() -> (Gate, std::sync::mpsc::Sender<Option<String>>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (Arc::new(std::sync::Mutex::new(rx)), tx)
}

#[cfg(not(windows))]
#[test]
fn the_dialog_waits_while_the_swarm_starts_and_keeps_its_input() {
    let dir = TempDir::new("pending");
    let (home, state_dir) = codex_home(&dir);
    let (gate, release) = gated();
    let mut app = App::default()
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(move |_, _, _, _| {
            let outcome = gate.lock().expect("gate").recv().unwrap_or(None);
            match outcome {
                None => Ok(()),
                Some(message) => Err(crate::Error::from(message).into()),
            }
        }));

    type_goal(&mut app, "Ship it");
    assert!(!app.handle_key(KeyCode::Enter));
    for _ in 0..3 {
        app.on_tick();
        assert!(!app.handle_key(KeyCode::Char('n')));
    }
    let waiting = screen(&app);
    assert!(waiting.contains("╭ New swarm"), "{waiting}");
    assert!(card_text(&waiting).contains("Starting"), "{waiting}");
    assert_eq!(
        app.new_swarm.as_ref().expect("dialog stays").goal,
        "Ship it"
    );

    let reason = "tmux could not open a window because the server refused the request. Install tmux 3.2 or later, then press Enter to try again.";
    release.send(Some(reason.into())).expect("release");
    settle(&mut app);
    assert_eq!(
        app.new_swarm.as_ref().expect("dialog stays").goal,
        "Ship it"
    );
    let failed = screen(&app);
    assert!(card_text(&failed).contains(reason), "{failed}");
    assert_plain(&failed);

    assert!(!app.handle_key(KeyCode::Enter));
    release.send(None).expect("release");
    settle(&mut app);
    assert!(app.new_swarm.is_none());
    assert_eq!(app.launch_error(), None);
    assert!(!screen(&app).contains("╭ New swarm"));
}

#[cfg(not(windows))]
#[test]
fn a_goal_that_failed_after_start_is_resent_to_that_swarm_without_new_panes() {
    use super::model::{LaunchFailure, Started};
    let dir = TempDir::new("unsent");
    let (home, state_dir) = codex_home(&dir);
    let swarm = Started {
        swarm_id: "s9".into(),
        workspace_id: "ws".into(),
        lead: "codex.lead".into(),
    };
    let starts = Arc::new(AtomicUsize::new(0));
    let sends: Arc<std::sync::Mutex<Vec<(String, Started)>>> = Arc::default();
    let (started, counted, sent) = (swarm.clone(), Arc::clone(&starts), Arc::clone(&sends));
    let mut app = App::default()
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

    type_goal(&mut app, "Ship it");
    assert!(!app.handle_key(KeyCode::Enter));
    settle(&mut app);
    let error = app.launch_error().expect("error shown").to_owned();
    assert!(error.starts_with("Swarm s9 started"), "{error}");
    assert!(card_text(&screen(&app)).contains(&error));
    assert!(!app.handle_key(KeyCode::Right));
    assert_eq!(app.new_swarm.as_ref().expect("dialog").agents, vec![(1, 1)]);

    assert!(!app.handle_key(KeyCode::Enter));
    settle(&mut app);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        *sends.lock().expect("lock"),
        vec![("Ship it".to_owned(), swarm)]
    );
    assert!(app.new_swarm.is_none());
    assert_eq!(app.launch_error(), None);
}

#[test]
fn the_hint_row_offers_n_only_when_a_launchable_tool_is_connected() {
    for connected in [[false; 5], [false, false, false, false, true]] {
        let mut app = App::default().with_hosts(HostStatus {
            detected: connected,
            connected,
        });
        if app.onboarding.is_some() {
            assert!(!app.handle_key(KeyCode::Esc));
        }
        let shown = screen(&app);
        assert!(!shown.contains("n new swarm"), "{connected:?}\n{shown}");
    }
    let app = App::default().with_hosts(HostStatus {
        detected: [false, true, false, false, false],
        connected: [false, true, false, false, false],
    });
    assert_eq!(screen(&app).contains("n new swarm"), cfg!(unix));
}

#[test]
fn the_hint_row_hides_n_where_swarms_cannot_run() {
    let app = App::default().with_hosts(HostStatus {
        detected: [false, true, false, false, false],
        connected: [false, true, false, false, false],
    });
    assert!(app.can_launch_on(true));
    assert!(!app.can_launch_on(false));
    assert_eq!(app.can_launch(), cfg!(unix));
    assert_eq!(screen(&app).contains("n new swarm"), cfg!(unix));
}

#[test]
fn the_dialog_lists_connected_tools_says_how_to_connect_the_rest_and_tabs_between_fields() {
    let mut app = App::default().with_hosts(HostStatus {
        detected: [true, true, false, false, false],
        connected: [true, true, false, false, false],
    });
    type_goal(&mut app, "Add dark mode");
    let text = card_text(&screen(&app));
    for want in [
        "Tools   only the ones connected here",
        "[x] Claude Code  1 agent",
        "[x] Codex        1 agent",
        "Grok Build   not connected · run langspan setup",
        "Antigravity  not connected · run langspan setup",
        "⏎ start    Tab next field    Esc cancel",
    ] {
        assert!(text.contains(want), "{want} missing\n{text}");
    }
    assert!(!text.contains("Agents"), "{text}");

    for key in [KeyCode::Tab, KeyCode::Tab, KeyCode::Right] {
        assert!(!app.handle_key(key));
    }
    assert!(!app.handle_key(KeyCode::Tab));
    assert!(!app.handle_key(KeyCode::Char('.')));
    let dialog = app.new_swarm.as_ref().expect("dialog open");
    assert_eq!(dialog.agents, vec![(0, 1), (1, 2)]);
    assert_eq!(dialog.goal, "Add dark mode.");
    assert!(card_text(&screen(&app)).contains("[x] Codex        2 agents"));
}
