#![cfg(unix)]

#[path = "../support/mod.rs"]
mod support;

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(60);

fn wait<T: std::fmt::Debug>(
    label: &str,
    mut read: impl FnMut() -> T,
    predicate: impl Fn(&T) -> bool,
) -> T {
    support::wait_for(label, LIMIT, || {
        let result = read();
        if predicate(&result) {
            Ok(result)
        } else {
            Err(format!("{label}: {result:?}"))
        }
    })
}

struct Lane {
    root: PathBuf,
    work: PathBuf,
    sockets: PathBuf,
    state: PathBuf,
    executable: PathBuf,
    config: PathBuf,
    daemon: Option<support::Owned>,
}

impl Lane {
    fn command(&self, program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let mut path = std::ffi::OsString::from(self.executable.parent().unwrap());
        path.push(":");
        path.push(inherited);
        command
            .current_dir(cwd)
            .env("LANGSPAN_STATE_DIR", &self.state)
            .env("TMUX_TMPDIR", &self.sockets)
            .env("PATH", path)
            .env("PS1", "swarm-demo$ ")
            .env("LANGSPAN_AUTOSTART", "off")
            .env("TERM", "xterm-256color")
            .env("SHELL", "/bin/sh");
        for key in [
            "TMUX",
            "TMUX_PANE",
            "LANGSPAN_SWARM",
            "CLAUDECODE",
            "LANGSPAN_NO_ANIMATION",
        ] {
            command.env_remove(key);
        }
        command
    }

    fn run_in(&self, cwd: &Path, args: &[&str], check: bool) -> Output {
        let program: &std::ffi::OsStr = if args[0] == "langspan" {
            self.executable.as_os_str()
        } else {
            args[0].as_ref()
        };
        let output = self
            .command(program, cwd)
            .args(&args[1..])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            !check || output.status.success(),
            "{args:?} exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn run(&self, args: &[&str], check: bool) -> String {
        String::from_utf8(self.run_in(&self.root, args, check).stdout).unwrap()
    }

    fn tmux(&self, server: &str, args: &[&str]) -> String {
        self.run(&[&["tmux", "-L", server], args].concat(), true)
    }

    fn tmux_unchecked(&self, server: &str, args: &[&str]) -> String {
        self.run(&[&["tmux", "-L", server], args].concat(), false)
    }

    fn key(&self, keys: &[&str]) {
        self.tmux(
            "recorder",
            &[&["send-keys", "-t", "screen:"], keys].concat(),
        );
    }

    fn screen(&self) -> String {
        self.tmux("recorder", &["capture-pane", "-p", "-t", "screen:"])
    }

    fn see(&self, text: &str) -> String {
        wait(text, || self.screen(), |output| output.contains(text))
    }

    fn events(&self) -> Vec<Value> {
        let out = self.run(&["langspan", "events", "--json", "--limit", "500"], true);
        let value: Value = serde_json::from_str(&out).unwrap();
        value["outcome"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["event"].clone())
            .collect()
    }

    fn owner_snapshot(&self) -> Vec<String> {
        let mut snapshot: Vec<String> = [
            vec!["show-options", "-g"],
            vec!["show-options", "-s"],
            vec!["show-options", "-gw"],
            vec!["list-keys"],
        ]
        .iter()
        .map(|args| self.tmux("owner", args))
        .collect();
        snapshot.push(fs::read_to_string(&self.config).unwrap());
        snapshot
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        let _ = self.run_in(&self.work, &["langspan", "swarm", "stop"], false);
        let recorder = self.tmux_unchecked(
            "recorder",
            &["display-message", "-p", "-t", "screen:", "#{pane_pid}"],
        );
        let recorder = recorder.trim();
        if !recorder.is_empty() && recorder.chars().all(|c| c.is_ascii_digit()) {
            let _ = self.run(&["kill", "-KILL", recorder], false);
        }
        for server in ["recorder", "owner"] {
            let _ = self.tmux_unchecked(server, &["kill-server"]);
        }
        self.daemon.take();
    }
}

fn exercise(base: &Path, inside: bool) {
    let name = if inside { "inside-still" } else { "outside" };
    let root = base.join(name);
    fs::create_dir(&root).unwrap();
    let sockets = root.join("t");
    fs::create_dir(&sockets).unwrap();
    let mut lane = Lane {
        work: root.join("checkout"),
        state: root.join("state"),
        executable: base.join("bin/langspan"),
        config: root.join("owner.conf"),
        sockets,
        root,
        daemon: None,
    };
    fs::write(
        &lane.config,
        "set -g @owner sentinel\nset -g status-right owner\nbind-key F8 display-message owner\n",
    )
    .unwrap();
    let (seed, work) = (base.join("seed"), lane.work.clone());
    let text = |path: &Path| path.to_str().unwrap().to_owned();
    lane.run(&["git", "clone", "-q", &text(&seed), &text(&work)], true);
    lane.run(
        &[
            "langspan",
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "demo",
            "--root",
            &text(&work),
            "--apply",
        ],
        true,
    );
    let starts = lane.root.join("session-starts.jsonl");
    if !inside {
        let local = work.join(".claude/settings.local.json");
        let mut settings: Value = fs::read(&local)
            .ok()
            .map_or(json!({}), |bytes| serde_json::from_slice(&bytes).unwrap());
        let quote = |word: &str| format!("'{}'", word.replace('\'', "'\\''"));
        let capture = [
            "jq",
            "-c",
            "{hook_event_name,source,session_id,pane:env.TMUX_PANE,member:env.LANGSPAN_SWARM_MEMBER}",
        ]
        .map(quote)
        .join(" ");
        let hooks = settings
            .as_object_mut()
            .unwrap()
            .entry("hooks")
            .or_insert(json!({}));
        let session_start = hooks
            .as_object_mut()
            .unwrap()
            .entry("SessionStart")
            .or_insert(json!([]));
        session_start.as_array_mut().unwrap().push(json!({
            "hooks": [{"type": "command",
                       "command": format!("{capture} >> {}", quote(&text(&starts)))}]
        }));
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        fs::write(&local, settings.to_string()).unwrap();
    }
    let mut daemon = lane.command(&lane.executable, &lane.root);
    daemon
        .arg("daemon")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    lane.daemon = Some(support::Owned::spawn(&mut daemon));
    wait(
        "coordinator ready",
        || {
            lane.run_in(&lane.root, &["langspan", "status"], false)
                .status
                .success()
        },
        |ready| *ready,
    );
    lane.tmux(
        "owner",
        &[
            "-f",
            &text(&lane.config),
            "new-session",
            "-d",
            "-x",
            "160",
            "-y",
            "50",
            "-s",
            "owner",
            "-c",
            &text(&work),
            "/bin/sh",
            "-i",
        ],
    );
    let before = lane.owner_snapshot();
    let command = if inside {
        "tmux -L owner attach -t owner"
    } else {
        "/bin/sh -i"
    };
    let cast = lane.root.join(format!("{name}.cast"));
    lane.tmux(
        "recorder",
        &[
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "screen",
            "-x",
            "160",
            "-y",
            "50",
            "-c",
            &text(&work),
            "env",
            "-u",
            "TMUX",
            "-u",
            "TMUX_PANE",
            "asciinema",
            "rec",
            "-f",
            "asciicast-v2",
            "-c",
            command,
            &text(&cast),
        ],
    );
    lane.see("$");
    let live = if inside {
        "LANGSPAN_NO_ANIMATION=1 langspan swarm view"
    } else {
        "langspan swarm view"
    };
    lane.key(&[live, "Enter"]);
    lane.see("Overview");
    lane.key(&["0"]);
    lane.see("Start a swarm");
    lane.key(&["n"]);
    lane.see("Your settings");
    lane.key(&["Enter"]);
    lane.see("go to who's waiting");
    let launch = lane
        .events()
        .into_iter()
        .find(|e| e["type"] == "swarm_opened")
        .unwrap()["terminal"]
        .clone();
    assert_eq!(launch["target"]["kind"] == "enclosing", inside, "{launch}");
    let server = if inside {
        "owner".to_owned()
    } else {
        fs::read_dir(&lane.sockets)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|dir| {
                dir.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("tmux-")
            })
            .flat_map(|dir| fs::read_dir(dir).unwrap().map(|entry| entry.unwrap()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .find(|socket| socket.starts_with("langspan-"))
            .unwrap()
    };
    let window = launch["window_id"].as_str().unwrap().to_owned();
    let panes: Vec<String> = lane
        .tmux(&server, &["list-panes", "-t", &window, "-F", "#{pane_id}"])
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(panes.len(), 3, "{panes:?}");
    let control = launch["control_pane"].as_str().unwrap().to_owned();
    let active = || {
        lane.tmux(
            &server,
            &["display-message", "-p", "-t", &window, "#{pane_id}"],
        )
        .trim()
        .to_owned()
    };
    let focus = |pane: &str| {
        for _ in &panes {
            let current = active();
            if current == pane {
                return;
            }
            lane.key(&["C-b", "o"]);
            wait("next pane", active, |selected| *selected != current);
        }
        assert_eq!(active(), pane);
    };
    let join_fixture = || {
        let joined: std::collections::BTreeSet<String> = lane
            .events()
            .iter()
            .filter(|e| e["type"] == "swarm_member_joined")
            .map(|e| e["session_id"].as_str().unwrap_or_default().to_owned())
            .collect();
        if joined.len() == 2 {
            return "joined".to_owned();
        }
        for pane in panes.iter().filter(|pane| **pane != control) {
            let dialog = lane.tmux(&server, &["capture-pane", "-p", "-t", pane]);
            if dialog.contains("Yes, I trust this folder") && dialog.contains("Enter to confirm") {
                if dialog.contains("❯ No, exit") {
                    focus(pane);
                    lane.key(&["Down"]);
                } else if dialog.contains("❯ Yes, I trust this folder") {
                    focus(pane);
                    lane.key(&["Enter"]);
                }
            }
        }
        lane.screen()
    };
    wait("two real SessionStart hooks", join_fixture, |s| {
        s == "joined"
    });
    if !inside {
        let history = lane.events();
        let roster = history
            .iter()
            .find(|e| e["type"] == "swarm_started")
            .unwrap()["members"]
            .clone();
        let member = roster
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["lead"] != true)
            .unwrap()
            .clone();
        let pane = history
            .iter()
            .find(|e| e["type"] == "swarm_member_started" && e["member"] == member["name"])
            .unwrap()["pane"]["pane_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let old = member["session_id"].as_str().unwrap().to_owned();
        lane.run(
            &[
                "langspan",
                "task",
                "add",
                "Continue after clear",
                "--session",
                &old,
                "--request-id",
                "clear-add",
            ],
            true,
        );
        lane.run(
            &[
                "langspan",
                "task",
                "claim",
                "t1",
                "--session",
                &old,
                "--request-id",
                "clear-claim",
            ],
            true,
        );
        focus(&pane);
        lane.key(&["/clear"]);
        lane.see("/clear");
        lane.key(&["Enter"]);
        let rows = wait(
            "Claude Code /clear rejoined",
            || lane.events(),
            |rows| rows.iter().any(|e| e["type"] == "swarm_member_rebound"),
        );
        let rebound: Vec<&Value> = rows
            .iter()
            .filter(|e| e["type"] == "swarm_member_rebound")
            .collect();
        let [rebound] = rebound.as_slice() else {
            panic!("one rebound: {rebound:?}");
        };
        assert!(
            rebound["from"] == old.as_str()
                && rebound["member"] == member["name"]
                && rebound["pane_id"] == pane.as_str(),
            "{rebound}"
        );
        let new = rebound["to"].as_str().unwrap().to_owned();
        assert_ne!(new, old);
        let ledger: Value = serde_json::from_str(&lane.run(
            &["langspan", "task", "list", "--session", &new, "--json"],
            true,
        ))
        .unwrap();
        let tasks = ledger["outcome"]["tasks"].as_array().unwrap();
        let [task] = tasks.as_slice() else {
            panic!("one task: {tasks:?}");
        };
        assert!(
            task["task_id"] == "t1" && task["owner"] == new.as_str() && task["state"] == "claimed",
            "{task}"
        );
        let bare = |id: &str| id.strip_prefix("claude-code.").unwrap_or(id).to_owned();
        let observed = wait(
            "native SessionStart after /clear",
            || -> Vec<Value> {
                fs::read_to_string(&starts)
                    .map(|text| {
                        text.lines()
                            .map(|line| serde_json::from_str(line).unwrap())
                            .collect()
                    })
                    .unwrap_or_default()
            },
            |records| {
                records
                    .iter()
                    .any(|r| r["source"] == "clear" && r["session_id"] == bare(&new).as_str())
            },
        );
        let member_starts: Vec<&Value> = observed
            .iter()
            .filter(|r| r["member"] == member["name"] && r["pane"] == pane.as_str())
            .collect();
        assert!(
            member_starts
                .iter()
                .any(|r| r["session_id"] == bare(&old).as_str() && r["source"] == "startup"),
            "{member_starts:?}"
        );
        assert!(
            member_starts
                .iter()
                .any(|r| r["session_id"] == bare(&new).as_str() && r["source"] == "clear"),
            "{member_starts:?}"
        );
        println!(
            "Claude Code /clear {}",
            json!({"hooks": member_starts, "event": rebound, "task": task})
        );
    }
    focus(&control);
    lane.see("● working");
    lane.key(&["X"]);
    lane.see("any other key keeps them");
    lane.key(&["y"]);
    wait(
        "swarm stopped",
        || lane.events(),
        |rows| rows.iter().any(|e| e["type"] == "swarm_stopped"),
    );
    wait(
        "swarm window closed",
        || {
            lane.tmux_unchecked(&server, &["list-windows", "-a", "-F", "#{window_id}"])
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        },
        |windows| !windows.contains(&window),
    );
    lane.see("$");
    let after = lane.owner_snapshot();
    assert_eq!(
        lane.tmux(
            "owner",
            &["list-windows", "-F", "#{session_name} #{window_id}"]
        )
        .trim(),
        "owner @0"
    );
    let labels = [
        "session options",
        "server options",
        "window options",
        "key bindings",
        "configuration",
    ];
    for ((label, original), last) in labels.iter().zip(&before).zip(&after) {
        fs::write(lane.root.join("before"), original).unwrap();
        fs::write(lane.root.join("after"), last).unwrap();
        let diff = lane.run_in(&lane.root, &["diff", "-u", "before", "after"], false);
        assert!(
            diff.status.success(),
            "owner {label}: {}",
            String::from_utf8_lossy(&diff.stdout)
        );
        println!(
            "{name}: owner {label}, diff exit 0 ({} bytes)",
            original.len()
        );
    }
    lane.key(&["exit", "Enter"]);
    wait(
        "recorder exited",
        || lane.tmux_unchecked("recorder", &["list-sessions"]),
        |sessions| sessions.is_empty(),
    );
    if let Some(target) = std::env::var_os("LANGSPAN_SWARM_EVIDENCE") {
        fs::copy(&cast, Path::new(&target).join(cast.file_name().unwrap())).unwrap();
    }
    let mut checkpoints = [
        "Start a swarm",
        "Your settings",
        "● working",
        "any other key keeps them",
    ]
    .into_iter();
    let mut expected = checkpoints.next();
    let prefix = lane.root.join("checkpoint.cast");
    let mut partial = String::new();
    for line in fs::read_to_string(&cast).unwrap().lines() {
        partial.push_str(line);
        partial.push('\n');
        fs::write(&prefix, &partial).unwrap();
        let event: Value = serde_json::from_str(line).unwrap();
        if event.is_array() && event[1] == "o" {
            let rendered = lane.run(
                &[
                    "asciinema",
                    "convert",
                    "-q",
                    "-f",
                    "txt",
                    &text(&prefix),
                    "-",
                ],
                true,
            );
            if rendered.contains(expected.unwrap()) {
                expected = checkpoints.next();
                if expected.is_none() {
                    break;
                }
            }
        }
    }
    assert!(
        expected.is_none(),
        "{name} recording did not show {expected:?}"
    );
}

#[test]
#[ignore = "opens signed-in Claude Code panes with tmux and records them with asciinema 3"]
fn start_and_stop_real_claude_panes_with_the_keyboard() {
    let binary = std::env::var_os("LANGSPAN_LIVE_BINARY").map_or_else(
        || PathBuf::from(env!("CARGO_BIN_EXE_langspan")),
        PathBuf::from,
    );
    let base = support::scratch_dir_in(Path::new("/tmp"), "ls-swarm");
    fs::create_dir(base.join("bin")).unwrap();
    let copy = base.join("bin/langspan");
    fs::copy(&binary, &copy).unwrap();
    use sha2::Digest;
    let digest = sha2::Sha256::digest(fs::read(&copy).unwrap());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    println!("LangSpan binary SHA-256: {hex}");
    let seed = base.join("seed");
    support::git(&base, &["init", "-q", "-b", "main", seed.to_str().unwrap()]);
    support::git(
        &seed,
        &[
            "-c",
            "user.name=Demo",
            "-c",
            "user.email=demo@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Initial checkout",
        ],
    );
    for inside in [false, true] {
        exercise(&base, inside);
    }
    let _ = fs::remove_dir_all(base);
}
