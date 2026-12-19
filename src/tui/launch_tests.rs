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
fn confirming_the_first_goal_launches_exactly_the_chosen_hosts() {
    for (keys, expected) in [
        ("1\r", vec![(0, 1), (1, 1), (2, 1), (3, 1)]),
        ("3\r", vec![(0, 1)]),
        ("2\r12\r", vec![(2, 1), (3, 1)]),
    ] {
        let mut session = Session::open(None, [true; 5]);
        let (mut app, launches) = recorded(session.app.clone());
        app.connected = [true; 5];
        session.app = app;
        session.input = "Ship it".into();
        press(&mut session, KeyCode::Enter);
        for key in keys.chars() {
            assert!(launches.lock().unwrap().is_empty());
            press(
                &mut session,
                if key == '\r' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(key)
                },
            );
        }
        let calls = launches.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].goal, "Ship it");
        assert_eq!(calls[0].agents, expected);
    }
}

#[test]
fn slash_swarm_in_the_real_session_starts_only_the_connected_tools() {
    let dir = TempDir::new("connected");
    let (home, state_dir) = codex_home(&dir);
    let mut session =
        Session::open(None, [false, true, false, false, false]).with_home(&home, &state_dir);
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
fn follow_ups_sent_in_the_same_millisecond_get_distinct_request_ids() {
    let first = super::launch::follow_up_id();
    assert_ne!(first, super::launch::follow_up_id());
}

#[test]
fn q_quits_from_an_empty_workspace_prompt() {
    let mut session = Session::with_app(App::default());
    assert!(matches!(
        press(&mut session, KeyCode::Char('q')),
        Effect::Quit
    ));
}

#[test]
fn typing_q_in_the_prompt_does_not_quit_the_session() {
    let dir = TempDir::new("quit");
    let (home, state_dir) = codex_home(&dir);
    let mut session =
        Session::open(None, [false, true, false, false, false]).with_home(&home, &state_dir);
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
    assert!(shown.contains("◆ Could not start a swarm"), "{shown}");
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
    assert!(shown.contains("◆ Could not start a swarm"), "{shown}");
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
        "\n> /swarm Ship it\n◆ Swarm started\n  ⎿  Ship it"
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
        Session::goal_dialog([false, true, false, false, false]).with_home(&home, &state_dir);
    assert_eq!(session.app.connected, [false; 5]);
    let (app, first_launches) = recorded(session.app.clone());
    session.app = app;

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
        if shown.contains("◆ Connected Codex") {
            break;
        }
        assert!(Instant::now() < deadline, "install did not finish");
    }
    assert!(session.app.connected[1]);
    assert_eq!(first_launches.lock().unwrap()[0].goal, "test goal");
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
    assert!(printed(&mut session).contains("◆ Swarm started"));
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
    let mut session = session.with_runner(Arc::new(|args, _| {
        assert_eq!(args[0], "request");
        let request: langspan_core::Request = serde_json::from_str(&args[1]).unwrap();
        assert!(
            matches!(request.command, langspan_core::Command::SendMessage {
            workspace_id, to: Some(lead), text, ..
        } if workspace_id == "ws" && lead == "codex.lead" && text == "add tests")
        );
        super::shell::Item::new(super::shell::Tone::Plain, "Delivered follow-up")
    }));
    session.input = "add tests".into();
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert!(printed(&mut session).contains("Delivered follow-up"));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

#[cfg(not(windows))]
#[test]
fn goals_stop_going_to_a_lead_that_ended_or_left() {
    use super::{
        fixtures,
        model::{LaunchFailure, Started, State},
    };
    let live = |lead: Option<State>| {
        let workers = lead.map_or_else(Vec::new, |state| {
            let mut worker = fixtures::worker(0, 0, state, 0, 0);
            worker.session = "codex.lead".into();
            vec![worker]
        });
        Some((
            fixtures::fixture("live", 0, 0, 0, Vec::new()).summary,
            workers,
        ))
    };
    for end in [Some(State::Settled), None] {
        let dir = TempDir::new("ended-lead");
        let (home, state_dir) = codex_home(&dir);
        let app = App::default()
            .with_home(&home, &state_dir)
            .with_launch_cwd(repo(&dir))
            .with_launch_start(Arc::new(|_, _, _, _| {
                Err(LaunchFailure {
                    started: Some(Started {
                        swarm_id: "s9".into(),
                        workspace_id: "ws".into(),
                        lead: "codex.lead".into(),
                    }),
                    error: "the coordinator closed the connection".into(),
                })
            }))
            .with_goal_send(Arc::new(|_, _| Ok(())));
        let mut session = Session::with_app(app);
        swarm(&mut session, "Ship it");
        settle(&mut session);
        swarm(&mut session, "Ship it");
        settle(&mut session);
        let lead = Some(("ws".to_owned(), "codex.lead".to_owned()));
        session.app.set_live(live(None));
        assert_eq!(
            session.app.swarm_destination(),
            lead,
            "before the lead shows"
        );
        session.app.set_live(live(Some(State::Moving)));
        assert_eq!(
            session.app.swarm_destination(),
            lead,
            "while the lead works"
        );
        session.app.set_live(live(end));
        assert_eq!(session.app.swarm_destination(), None, "after {end:?}");
    }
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
            "This tool cannot launch in a swarm.",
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

fn two_workspaces(here: &Path, there: &Path) -> langspan_core::Dashboard {
    let wire = include_bytes!("../../fixtures/dashboard-outcome-v10.json");
    let langspan_core::Outcome::Dashboard { dashboard } =
        serde_json::from_slice::<crate::protocol::Response>(wire)
            .expect("dashboard fixture")
            .outcome
    else {
        panic!("dashboard fixture");
    };
    let mut wire = serde_json::to_value(dashboard).expect("dashboard");
    let workspace = |id: &str, root: &Path| {
        serde_json::json!({
            "workspace_id": id, "group": null, "root": root.display().to_string(),
            "branch_ref": "main", "sessions": 1, "scan_failure": null, "publishing": null,
            "teammates": 0, "coverage": null
        })
    };
    let agent = |sid: &str, workspace: &str| {
        serde_json::json!({
            "id": null, "group": null, "local": true, "machine": null, "host": "codex",
            "session": "", "session_id": sid, "workspace_id": workspace, "branch_ref": "main",
            "task": null, "intent": null, "editing": [], "recent": [], "more_files": 0,
            "state": "active", "liveness": null, "active_age_ms": 60_000,
            "heard_age_ms": null, "adopted_by": null, "adopted": []
        })
    };
    wire["swarms"] = serde_json::json!([]);
    wire["workspaces"] = serde_json::json!([workspace("here", here), workspace("there", there)]);
    wire["agents"] =
        serde_json::json!([agent("codex.here", "here"), agent("codex.there", "there")]);
    serde_json::from_value(wire).expect("two-workspace dashboard")
}

#[test]
fn the_transcript_prints_only_this_workspaces_events_and_hides_ignored_paths() {
    let dir = TempDir::new("scoped");
    let (here, there) = (dir.path().join("here"), dir.path().join("there"));
    for root in [&here, &there] {
        fs::create_dir_all(root).expect("create root");
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .expect("git init");
        assert!(init.success());
        fs::write(root.join(".gitignore"), "target/\n").expect("write .gitignore");
    }
    let dashboard = two_workspaces(&here, &there);
    let row = |seq, session: Option<&str>, workspace: Option<&str>, paths: &[&str]| {
        langspan_core::DashboardEvent::new(
            seq,
            "operation_observed",
            session,
            workspace,
            Some(5),
            paths.iter().map(|path| (*path).to_owned()).collect(),
        )
    };
    let rows = vec![
        row(1, Some("codex.here"), None, &["target/out.md", "src/a.rs"]),
        row(2, Some("codex.there"), None, &["src/elsewhere.rs"]),
        row(3, None, Some("there"), &["src/b.rs"]),
        row(4, None, Some("here"), &["target/build.log", "src/c.rs"]),
        row(5, None, None, &["src/nowhere.rs"]),
    ];
    let root = here.display().to_string();
    let kept = crate::tui::live::scoped_events(&root, &dashboard, rows);
    let shown: Vec<(u64, Vec<String>)> = kept.iter().map(|e| (e.seq, e.paths.clone())).collect();
    assert_eq!(
        shown,
        [
            (1, vec!["src/a.rs".to_owned()]),
            (4, vec!["src/c.rs".to_owned()])
        ]
    );
    let mut session = Session::with_app(App::workspace_live(Some((
        langspan_core::StateSummary::default(),
        Vec::new(),
    ))));
    printed(&mut session);
    session.feed(&kept);
    assert_eq!(printed(&mut session), "");
    for key in "/log".chars().map(KeyCode::Char).chain([KeyCode::Enter]) {
        press(&mut session, key);
    }
    let transcript = printed(&mut session);
    for hidden in ["target/", "elsewhere", "src/b.rs", "nowhere"] {
        assert!(!transcript.contains(hidden), "{hidden}\n{transcript}");
    }
    assert!(transcript.contains("src/a.rs"), "{transcript}");
}

#[derive(Debug, Clone)]
enum Step {
    Key(KeyCode),
    Resize(u16),
}

fn step() -> impl proptest::strategy::Strategy<Value = Step> {
    use KeyCode::*;
    use proptest::prelude::*;
    let keys = vec![
        Up,
        Down,
        Left,
        Right,
        Enter,
        Esc,
        Tab,
        Backspace,
        Char('/'),
        Char('?'),
        Char('w'),
        Char('s'),
        Char(' '),
    ];
    prop_oneof![
        6 => proptest::sample::select(keys).prop_map(Step::Key),
        3 => proptest::char::range(' ', '~').prop_map(|c| Step::Key(Char(c))),
        2 => (20u16..=160).prop_map(Step::Resize),
    ]
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]
    #[test]
    fn key_and_resize_sequences_keep_the_inline_screen_readable(
        fixture in 0..crate::tui::fixtures::all().len(),
        steps in proptest::collection::vec(step(), 1..48),
    ) {
        let (app, _) = recorded(App { fixture, ..App::default() });
        let mut session = Session::with_app(app).with_runner(Arc::new(|_: &[String], _| {
            crate::tui::shell::Item::new(crate::tui::shell::Tone::Plain, "ran")
        }));
        let mut columns = 80u16;
        for step in steps {
            match step {
                Step::Key(code) => {
                    if matches!(press(&mut session, code), Effect::Quit) {
                        break;
                    }
                }
                Step::Resize(width) => columns = width,
            }
            session.tick();
            let live = session.live_lines(columns);
            for line in live.iter().chain(session.scrollback(columns).iter()) {
                proptest::prop_assert!(line.width() <= usize::from(columns), "{columns}: {line:?}");
            }
            let typed = session.input.clone();
            if !session.dialog_open() && !typed.is_empty() && typed.chars().count() + 6 <= usize::from(columns) {
                let rows = text(&live, columns);
                proptest::prop_assert!(
                    rows.iter().any(|row| row.contains(&typed)),
                    "{typed:?} at {columns}\n{rows:#?}"
                );
            }
        }
    }
}

#[cfg(not(windows))]
#[test]
fn a_line_typed_before_any_worker_shows_goes_to_the_lead_not_the_start_dialog() {
    use super::model::{LaunchFailure, Started};
    let dir = TempDir::new("no-workers-yet");
    let (home, state_dir) = codex_home(&dir);
    let app = App::workspace_live(None)
        .with_home(&home, &state_dir)
        .with_launch_cwd(repo(&dir))
        .with_launch_start(Arc::new(|_, _, _, _| {
            Err(LaunchFailure {
                started: Some(Started {
                    swarm_id: "s9".into(),
                    workspace_id: "ws".into(),
                    lead: "codex.lead".into(),
                }),
                error: "the coordinator closed the connection".into(),
            })
        }))
        .with_goal_send(Arc::new(|_, _| Ok(())));
    let sent: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&sent);
    let mut session = Session::with_app(app).with_runner(Arc::new(move |args, _| {
        let request: langspan_core::Request = serde_json::from_str(&args[1]).unwrap();
        if let langspan_core::Command::SendMessage {
            to: Some(lead),
            text,
            ..
        } = request.command
        {
            seen.lock().expect("lock").push(format!("{lead}: {text}"));
        }
        super::shell::Item::new(super::shell::Tone::Plain, "Delivered follow-up")
    }));
    swarm(&mut session, "Ship it");
    settle(&mut session);
    swarm(&mut session, "Ship it");
    settle(&mut session);
    let empty = super::fixtures::fixture("live", 0, 0, 0, Vec::new()).summary;
    session.set_live(Some((empty, Vec::new())));
    let prompt: String = (session.live_lines(80).iter())
        .flat_map(|line| line.spans.iter().map(|span| span.content.to_string()))
        .collect();
    assert!(prompt.contains("Say what you want built"), "{prompt}");
    assert!(session.app.swarm_destination().is_some(), "no destination");
    for typed in "add tests".chars() {
        press(&mut session, KeyCode::Char(typed));
    }
    press(&mut session, KeyCode::Enter);
    session.settle();
    assert!(!session.dialog_open(), "the start dialog opened again");
    assert_eq!(*sent.lock().expect("lock"), vec!["codex.lead: add tests"]);
    assert!(printed(&mut session).contains("Delivered follow-up"));
}
