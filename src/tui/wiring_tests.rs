use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use super::model::{App, HostStatus, SwarmLaunch};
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

fn finish(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.launch_in_flight() {
        app.on_tick();
        std::thread::yield_now();
    }
    assert!(!app.launch_in_flight(), "launch runner did not finish");
}

#[test]
fn slash_swarm_hands_the_goal_and_one_agent_per_connected_tool_to_the_launcher() {
    let mut app = App::default()
        .with_hosts(HostStatus {
            detected: [true, true, false, false, false],
            connected: [true, true, false, false, false],
        })
        .with_launcher(std::sync::Arc::new(|_| Ok(())));
    app.start_swarm("Fix flaky tests");

    let launch = app.take_launch().expect("launch recorded");
    assert_eq!(
        launch,
        SwarmLaunch {
            goal: "Fix flaky tests".into(),
            agents: vec![(0, 1), (1, 1)],
        }
    );
    assert_eq!(launch.host_counts(), vec![("claude-code", 1), ("codex", 1)]);
    let choice = launch.to_swarm_choice().expect("swarm choice");
    assert_eq!(choice.lead, "claude-code");
    assert_eq!(choice.with, vec!["codex"]);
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

    super::launch_tests::connect_codex(&home_dir, &state_dir);
    let home = UserHome::new(Some(home_dir)).expect("explicit home");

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
    assert_eq!(app.connected, [false, true, false, false, false]);

    app.start_swarm("Launch with project hook");
    finish(&mut app);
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
    fallback_app.start_swarm("Launch with user hook");
    finish(&mut fallback_app);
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
