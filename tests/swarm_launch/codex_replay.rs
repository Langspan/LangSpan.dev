use super::*;
use std::process::Output;

const LIMIT: Duration = Duration::from_secs(8);
const ASKS: &str = "Would you like";
const WAITING: &str = "codex-1 is waiting on you: permission prompt";
const BINARY: &str = env!("CARGO_BIN_EXE_langspan");

type Env = Vec<(&'static str, OsString)>;

fn run_in(env: &Env, cwd: &Path, argv: &[&str], check: bool) -> Output {
    let mut command = Process::new(argv[0]);
    command
        .env_clear()
        .envs(env.iter().cloned())
        .args(&argv[1..])
        .current_dir(cwd);
    let result = command.output().unwrap();
    assert!(
        !check || result.status.success(),
        "{argv:?} exited {}: {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    result
}

struct Replay {
    base: PathBuf,
    root: PathBuf,
    env: Env,
    launch: Value,
    daemon: Option<support::Owned>,
}

impl Drop for Replay {
    fn drop(&mut self) {
        if let Some(socket) = self.launch["socket"].as_str() {
            let _ = run_in(
                &self.env,
                &self.root,
                &["tmux", "-L", socket, "kill-server"],
                false,
            );
        }
        self.daemon.take();
        let _ = fs::remove_dir_all(&self.base);
    }
}

struct Stop<'a>(&'a Replay, PathBuf);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        let _ = run_in(
            &self.0.env,
            &self.1,
            &[BINARY, "swarm", "stop", "--json"],
            false,
        );
    }
}

impl Replay {
    fn new() -> Option<Self> {
        if !require_tmux() {
            return None;
        }
        let base = support::scratch_dir_in(Path::new("/tmp"), "cw");
        let root = base.join("work");
        let bin = base.join("bin");
        for dir in [&root, &bin, &base.join("home/.codex"), &base.join("tmux")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(
            base.join("home/.codex/config.toml"),
            "sandbox_mode = \"danger-full-access\"\n",
        )
        .unwrap();
        codex_host::install(&bin);
        support::write_executable(
            bin.join("claude"),
            "#!/bin/sh\n[ \"$1\" = --version ] && echo '2.1.337 (Claude Code)'\n",
        );
        support::write_executable(
            bin.join("agy"),
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 'agy 1.5.25'\n",
        );
        let parent = base.join("parent");
        fs::create_dir(&parent).unwrap();
        std::os::unix::fs::symlink("/bin/sh", parent.join("langspan-parent-only")).unwrap();
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let parent_path =
            std::env::join_paths(std::iter::once(parent).chain(std::env::split_paths(&inherited)))
                .unwrap();
        for tool in ["tmux", "git"] {
            let found = Process::new("/bin/sh")
                .env("PATH", &parent_path)
                .args(["-c", &format!("command -v {tool}")])
                .output()
                .unwrap();
            assert!(
                found.status.success(),
                "The replay requires {tool} on the parent PATH"
            );
            let resolved = fs::canonicalize(String::from_utf8(found.stdout).unwrap().trim());
            std::os::unix::fs::symlink(resolved.unwrap(), bin.join(tool)).unwrap();
        }
        let env: Env = vec![
            ("PATH", format!("{}:/usr/bin:/bin", bin.display()).into()),
            ("HOME", base.join("home").into()),
            ("TERM", "xterm-256color".into()),
            ("TMUX_TMPDIR", base.join("tmux").into()),
            ("LANGSPAN_STATE_DIR", base.join("state").into()),
            ("LANGSPAN_AUTOSTART", "off".into()),
        ];
        let mut replay = Self {
            base,
            root,
            env,
            launch: Value::Null,
            daemon: None,
        };
        let probe = replay.run(&["/bin/sh", "-c", "command -v langspan-parent-only"], false);
        assert!(
            !probe.status.success(),
            "The launch PATH exposes langspan-parent-only from the parent environment"
        );
        replay.run(&["git", "init", "-q", "-b", "main"], true);
        replay.run(
            &[
                "git",
                "-c",
                "user.name=Replay",
                "-c",
                "user.email=replay@example.test",
                "commit",
                "-qm",
                "fixture",
                "--allow-empty",
            ],
            true,
        );
        let mut daemon = Process::new(BINARY);
        daemon
            .env_clear()
            .envs(replay.env.iter().cloned())
            .arg("daemon")
            .current_dir(&replay.root);
        replay.daemon = Some(support::Owned::spawn(&mut daemon));
        support::wait_until("the replay coordinator", LIMIT, || {
            replay.run(&[BINARY, "status"], false).status.success()
        });
        let root = replay.root.to_str().unwrap().to_owned();
        replay.run(
            &[
                BINARY,
                "hooks",
                "install",
                "codex",
                "--workspace",
                "replay",
                "--root",
                &root,
                "--apply",
            ],
            true,
        );
        replay.launch = replay.start(&replay.root.clone());
        let window = replay.launch["window_id"].as_str().unwrap().to_owned();
        replay.tmux(&["resize-window", "-t", &window, "-x", "180", "-y", "55"]);
        let target = replay.target();
        support::wait_until("the Codex member's prompt", LIMIT, || {
            replay.capture(&target).contains(ASKS)
        });
        Some(replay)
    }

    fn run(&self, argv: &[&str], check: bool) -> Output {
        run_in(&self.env, &self.root, argv, check)
    }

    fn start(&self, cwd: &Path) -> Value {
        let out = run_in(
            &self.env,
            cwd,
            &[BINARY, "swarm", "start", "--lead", "codex", "--json"],
            true,
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn tmux(&self, args: &[&str]) -> String {
        let socket = self.launch["socket"].as_str().unwrap();
        let out = self.run(&[&["tmux", "-L", socket], args].concat(), true);
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn capture(&self, pane: &str) -> String {
        self.tmux(&["capture-pane", "-pt", pane])
    }

    fn target(&self) -> String {
        self.launch["members"][0]["pane_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn control(&self) -> String {
        self.launch["control_pane"].as_str().unwrap().to_owned()
    }

    fn joined(&self) -> bool {
        let out = self.run(&[BINARY, "events", "--json"], true);
        let events: Value = serde_json::from_slice(&out.stdout).unwrap();
        events["outcome"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| {
                row["event"]["to"] == "codex.replay"
                    && row["event"]["type"] == "swarm_member_rebound"
            })
    }

    fn context(dir: &Path) -> String {
        let reply: Value =
            serde_json::from_slice(&fs::read(dir.join("start-reply")).unwrap()).unwrap();
        reply["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn brief(launch: &Value) -> String {
        format!(
            "LangSpan swarm {}. You are codex-1",
            launch["swarm_id"].as_str().unwrap()
        )
    }
}

#[test]
fn codex_project_joins_in_its_registered_workspace_and_receives_the_brief() {
    let Some(replay) = Replay::new() else {
        return;
    };
    assert_eq!(replay.launch["workspace_id"], "replay");
    support::wait_until(
        "The installed Codex hook must join its reservation",
        LIMIT,
        || replay.joined(),
    );
    assert!(Replay::context(&replay.root).contains(&Replay::brief(&replay.launch)));
}

#[test]
fn version_warning_keeps_both_hosts_in_the_picker() {
    let Some(replay) = Replay::new() else {
        return;
    };
    let root = replay.root.to_str().unwrap().to_owned();
    let pane = replay.tmux(&[
        "new-window",
        "-dP",
        "-F",
        "#{pane_id}",
        "-c",
        &root,
        BINARY,
        "swarm",
        "view",
    ]);
    struct Kill<'a>(&'a Replay, String);
    impl Drop for Kill<'_> {
        fn drop(&mut self) {
            let socket = self.0.launch["socket"].as_str().unwrap();
            let _ = self
                .0
                .run(&["tmux", "-L", socket, "kill-pane", "-t", &self.1], false);
        }
    }
    let _kill = Kill(&replay, pane.clone());
    let screen = || replay.capture(&pane);
    support::wait_until("the swarm control pane", LIMIT, || {
        screen().contains("Swarm control")
    });
    replay.tmux(&["send-keys", "-t", &pane, "n"]);
    let lead = || {
        screen()
            .lines()
            .find_map(|line| {
                line.split_once("Lead: ")
                    .map(|(_, name)| name.trim().to_owned())
            })
            .unwrap_or_default()
    };
    let hosts = 3;
    let select = |name: &str| {
        for _ in 0..hosts {
            let previous = lead();
            if previous.starts_with(name) {
                return;
            }
            replay.tmux(&["send-keys", "-t", &pane, "Space"]);
            support::wait_until("the picker's next host", LIMIT, || {
                let current = lead();
                !current.is_empty() && current != previous
            });
        }
        assert!(
            screen().contains(&format!("Lead: {name}")),
            "Picker exhausted its {hosts} hosts"
        );
    };
    support::wait_until("the picker's lead", LIMIT, || !lead().is_empty());
    replay.tmux(&["send-keys", "-t", &pane, "Down"]);
    select("Codex");
    support::wait_until("the Codex version warning", LIMIT, || {
        screen().contains("not verified with Codex 9.9.9")
    });
    select("Claude Code");
    assert!(!screen().contains("not verified"), "{}", screen());
    select("Codex");
    assert_eq!(
        replay.launch["notices"],
        serde_json::json!([
            "not verified with Codex 9.9.9",
            "LangSpan can't remove a Codex lead's edit and shell tools: Codex's workspace-write sandbox also blocks LangSpan's socket, and no other Codex setting is verified. LangSpan's hooks refuse the lead's edits and named shell writes of files the repository keeps, naming a worker to hand them to; other shell commands can still change files."
        ])
    );
}

#[test]
fn pane_command() {
    let Some(replay) = Replay::new() else {
        return;
    };
    let members = replay.launch["members"].as_array().unwrap();
    let [member] = members.as_slice() else {
        panic!("one member: {members:?}");
    };
    assert_eq!(member["host"], "codex");
    assert_eq!(member["name"], "codex-1");
    let session = member["session_id"].as_str().unwrap();
    let uuid = session.strip_prefix("codex.").unwrap();
    let groups: Vec<usize> = uuid.split('-').map(str::len).collect();
    assert_eq!(groups, [8, 4, 4, 4, 12], "{session}");
    assert!(
        uuid.chars()
            .all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "{session}"
    );
    let recorded: Value =
        serde_json::from_slice(&fs::read(replay.root.join("pane-command")).unwrap()).unwrap();
    assert_eq!(
        recorded,
        serde_json::json!([
            ["--no-daemon"],
            fs::canonicalize(&replay.root).unwrap().to_str().unwrap(),
            replay.launch["swarm_id"],
            member["name"]
        ])
    );
}

#[test]
fn control_shows_codex_permission() {
    let Some(replay) = Replay::new() else {
        return;
    };
    support::wait_until("the member to join", LIMIT, || replay.joined());
    let control = replay.control();
    support::wait_for("the permission prompt on the control pane", LIMIT, || {
        let screen = replay.capture(&control);
        if screen.contains(WAITING) {
            Ok(())
        } else {
            Err(screen)
        }
    });
}

#[test]
fn inherited_codex_hook_joins_the_linked_worktrees_own_workspace() {
    let Some(replay) = Replay::new() else {
        return;
    };
    let linked = replay.base.join("linked");
    let path = linked.to_str().unwrap().to_owned();
    replay.run(&["git", "worktree", "add", "--detach", &path], true);
    replay.run(
        &[
            BINARY,
            "hooks",
            "install",
            "codex",
            "--workspace",
            "linked-team",
            "--root",
            &path,
            "--apply",
        ],
        true,
    );
    let launch = replay.start(&linked);
    let _stop = Stop(&replay, linked.clone());
    assert_eq!(launch["workspace_id"], "linked-team");
    assert_ne!(launch["swarm_id"], replay.launch["swarm_id"]);
    let pane = launch["members"][0]["pane_id"].as_str().unwrap().to_owned();
    support::wait_until("the linked member's prompt", LIMIT, || {
        replay.capture(&pane).contains(ASKS)
    });
    assert!(Replay::context(&linked).contains(&Replay::brief(&launch)));
}

#[test]
fn preflight_refuses_changed_untrusted_and_disabled_hooks() {
    let Some(replay) = Replay::new() else {
        return;
    };
    let marker = replay.root.join("inspection-mode");
    for mode in ["modified", "untrusted", "off"] {
        fs::write(&marker, mode).unwrap();
        let result = replay.run(
            &[BINARY, "swarm", "start", "--lead", "codex", "--json"],
            false,
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{mode}");
        assert!(stderr.contains("/hooks"), "{mode}: {stderr}");
        assert!(stderr.contains("features.hooks"), "{mode}: {stderr}");
    }
    let _ = fs::remove_file(marker);
}

#[test]
fn user_hook_adopts_the_launchers_project_workspace() {
    let Some(replay) = Replay::new() else {
        return;
    };
    let other = replay.base.join("other");
    fs::create_dir(&other).unwrap();
    run_in(
        &replay.env,
        &other,
        &["git", "init", "-q", "-b", "main"],
        true,
    );
    let (path, home, state) = (
        other.to_str().unwrap().to_owned(),
        replay.base.join("home"),
        replay.base.join("state"),
    );
    replay.run(
        &[
            BINARY,
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "claude-project",
            "--root",
            &path,
            "--apply",
        ],
        true,
    );
    replay.run(
        &[
            BINARY,
            "install",
            "--hosts",
            "codex",
            "--home",
            home.to_str().unwrap(),
            "--state-dir",
            state.to_str().unwrap(),
            "--apply",
        ],
        true,
    );
    let launch = replay.start(&other);
    let _stop = Stop(&replay, other.clone());
    assert_eq!(launch["workspace_id"], "claude-project");
    let pane = launch["members"][0]["pane_id"].as_str().unwrap().to_owned();
    support::wait_until("the other project's member prompt", LIMIT, || {
        replay.capture(&pane).contains(ASKS)
    });
    assert!(Replay::context(&other).contains(&Replay::brief(&launch)));
}

#[test]
fn w_focuses_codex_permission() {
    let Some(replay) = Replay::new() else {
        return;
    };
    support::wait_until("the member to join", LIMIT, || replay.joined());
    let control = replay.control();
    support::wait_until("the permission prompt on the control pane", LIMIT, || {
        replay.capture(&control).contains(WAITING)
    });
    replay.tmux(&["select-pane", "-t", &control]);
    replay.tmux(&["send-keys", "-t", &control, "w"]);
    let window = replay.launch["window_id"].as_str().unwrap().to_owned();
    let target = replay.target();
    support::wait_for("w to focus the waiting member", LIMIT, || {
        let active = replay.tmux(&["display-message", "-pt", &window, "#{pane_id}"]);
        if active == target {
            Ok(())
        } else {
            Err(format!("w left {active} active, expected {target}"))
        }
    });
}
