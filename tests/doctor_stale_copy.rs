#![cfg(unix)]
//! End-to-end tests for `langspan doctor` and `langspan doctor restore` on
//! working copies that lack lines `HEAD` gained, with no live session owning
//! the edit (issue #899).

mod support;

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct Harness {
    base: PathBuf,
    home: PathBuf,
    state: PathBuf,
    repo: PathBuf,
    _daemon: support::Owned,
}

impl Harness {
    fn new(name: &str) -> Self {
        let base = support::scratch_dir(&format!("ls-d899-{name}"));
        let home = base.join("home");
        let state = base.join("state");
        let repo = base.join("repo");
        fs::create_dir_all(&home).unwrap();
        support::private_dir(&state);
        fs::create_dir_all(&repo).unwrap();

        support::git(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("a.rs"), "fn base_a() {}\nfn keep_a() {}\n").unwrap();
        fs::write(repo.join("b.rs"), "fn base_b() {}\nfn keep_b() {}\n").unwrap();
        fs::write(repo.join("c.rs"), "fn base_c() {}\nfn keep_c() {}\n").unwrap();
        support::git(&repo, &["add", "."]);
        support::git(&repo, &["commit", "-m", "initial"]);

        let mut daemon_cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut daemon_cmd, &home)
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(&state))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let mut daemon = support::Owned::spawn(&mut daemon_cmd);
        support::daemon_started(&state, &mut daemon);

        let harness = Self {
            base,
            home,
            state,
            repo,
            _daemon: daemon,
        };
        let added = harness.cli(&[
            "workspace",
            "add",
            "w1",
            harness.repo.to_str().unwrap(),
            "--request-id",
            "ws-add",
        ]);
        assert!(added.status.success(), "{added:?}");
        harness
    }

    fn cli(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home)
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.output().expect("run langspan")
    }

    fn send_hook(&self, event: &str, payload: &Value) {
        let mut full = payload.clone();
        full["hook_event_name"] = json!(event);
        let output = support::hook_call(
            &self.state,
            "claude-code",
            "w1",
            &self.repo,
            &["--budget-ms", "4000"],
            &full,
        );
        assert!(
            output.status.success(),
            "hook {event} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Record a real read + edit write through Claude Code hooks so both the
    /// coordinator and the local line journal record `session`'s edit of `rel`.
    fn session_edit(&self, session: &str, tool_id: &str, rel: &str, new_content: &str) {
        let file = self.repo.join(rel);
        let file_str = file.to_str().unwrap();
        self.send_hook(
            "PostToolUse",
            &json!({
                "session_id": session,
                "cwd": self.repo,
                "tool_name": "Read",
                "tool_use_id": format!("{tool_id}-read"),
                "tool_input": {"file_path": file_str}
            }),
        );
        self.send_hook(
            "PreToolUse",
            &json!({
                "session_id": session,
                "cwd": self.repo,
                "tool_name": "Edit",
                "tool_use_id": tool_id,
                "tool_input": {"file_path": file_str, "old_string": "a", "new_string": "b"}
            }),
        );
        fs::write(&file, new_content).unwrap();
        self.send_hook(
            "PostToolUse",
            &json!({
                "session_id": session,
                "cwd": self.repo,
                "tool_name": "Edit",
                "tool_use_id": tool_id,
                "tool_input": {"file_path": file_str, "old_string": "a", "new_string": "b"}
            }),
        );
    }

    fn end_session(&self, session: &str) {
        self.send_hook(
            "SessionEnd",
            &json!({
                "session_id": session,
                "cwd": self.repo
            }),
        );
    }

    fn doctor_json(&self) -> Value {
        let out = self.cli(&["doctor", "--json"]);
        serde_json::from_slice(&out.stdout).expect("doctor json")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn doctor_flags_ended_session_stale_copy_and_restore_saves_leftover_first() {
    let h = Harness::new("ended");
    let leftover = "fn base_a() {}\nfn keep_a() {}\nfn leftover_from_ended() {}\n";
    h.session_edit("s-ended", "edit-a-1", "a.rs", leftover);
    h.end_session("s-ended");

    let head_a =
        "fn base_a() {}\nfn keep_a() {}\nfn gained_by_head_one() {}\nfn gained_by_head_two() {}\n";
    fs::write(h.repo.join("a.rs"), head_a).unwrap();
    support::git(&h.repo, &["add", "a.rs"]);
    support::git(&h.repo, &["commit", "-m", "head gains lines in a.rs"]);
    let staged = format!("{head_a}fn staged_only() {{}}\n");
    fs::write(h.repo.join("a.rs"), &staged).unwrap();
    support::git(&h.repo, &["add", "a.rs"]);
    fs::write(h.repo.join("a.rs"), leftover).unwrap();

    fs::write(
        h.repo.join("b.rs"),
        "fn base_b() {}\nfn keep_b() {}\nfn benign_addition() {}\n",
    )
    .unwrap();

    let report = h.doctor_json();
    let findings = report["findings"].as_array().unwrap();
    let stale: Vec<&Value> = findings
        .iter()
        .filter(|f| f["detail"].as_str().is_some_and(|d| d.contains("lacks")))
        .collect();
    assert_eq!(stale.len(), 1, "expected only a.rs flagged: {findings:?}");
    let detail = stale[0]["detail"].as_str().unwrap();
    assert_eq!(stale[0]["ok"], json!(false));
    assert!(detail.contains("a.rs"), "{detail}");
    assert!(detail.contains("claude-code.s-ended"), "{detail}");
    assert!(detail.contains("ended"), "{detail}");
    assert!(detail.contains("doctor restore"), "{detail}");

    let dry = h.cli(&[
        "doctor",
        "restore",
        "--root",
        h.repo.to_str().unwrap(),
        "--json",
    ]);
    assert!(dry.status.success(), "{dry:?}");
    let dry_json: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(dry_json["applied"], json!(false));
    assert_eq!(dry_json["files"][0]["path"], json!("a.rs"));
    assert_eq!(dry_json["files"][0]["action"], json!("would_restore"));
    assert_eq!(dry_json["files"][0]["writer_status"], json!("ended"));
    assert_eq!(fs::read_to_string(h.repo.join("a.rs")).unwrap(), leftover);
    assert!(!h.state.join("backups").exists());

    let applied = h.cli(&[
        "doctor",
        "restore",
        "--root",
        h.repo.to_str().unwrap(),
        "--apply",
        "--json",
    ]);
    assert!(applied.status.success(), "{applied:?}");
    let applied_json: Value = serde_json::from_slice(&applied.stdout).unwrap();
    assert_eq!(applied_json["applied"], json!(true));
    assert_eq!(applied_json["files"][0]["action"], json!("restored"));
    let saved_to = PathBuf::from(applied_json["files"][0]["saved_to"].as_str().unwrap());
    let patch_path = PathBuf::from(applied_json["patch"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&saved_to).unwrap(), leftover);
    let patch = fs::read_to_string(&patch_path).unwrap();
    assert!(patch.contains("leftover_from_ended"), "{patch}");
    assert!(patch.contains("gained_by_head_one"), "{patch}");
    assert_eq!(fs::read_to_string(h.repo.join("a.rs")).unwrap(), head_a);

    assert_eq!(
        support::git(&h.repo, &["show", ":a.rs"]),
        staged,
        "restore changed the index"
    );

    let after = h.doctor_json();
    let remaining: Vec<&Value> = after["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["detail"].as_str().is_some_and(|d| d.contains("lacks")))
        .collect();
    assert!(
        remaining.is_empty(),
        "a.rs should be clean now: {remaining:?}"
    );
}

#[test]
fn restore_preserves_the_edit_when_it_cannot_check_the_coordinator() {
    let mut h = Harness::new("offline");
    let file = h.repo.join("a.rs");
    let leftover = fs::read(&file).unwrap();
    fs::write(&file, "fn base_a() {}\nfn keep_a() {}\nfn gained() {}\n").unwrap();
    support::git(&h.repo, &["commit", "-am", "gain line"]);
    fs::write(&file, &leftover).unwrap();
    h._daemon.stop();

    let out = h.cli(&[
        "doctor",
        "restore",
        "--root",
        h.repo.to_str().unwrap(),
        "--apply",
        "a.rs",
    ]);
    assert!(
        !out.status.success(),
        "restore accepted an unavailable coordinator"
    );
    assert_eq!(fs::read(file).unwrap(), leftover);
}

/// The status view leaves out open admissions that do not fit one frame. The
/// one on the file to restore is still found.
#[test]
fn restore_leaves_a_held_file_alone_however_many_files_are_held() {
    let h = Harness::new("crowded");
    let file = h.repo.join("a.rs");
    let leftover = fs::read(&file).unwrap();
    fs::write(&file, "fn base_a() {}\nfn keep_a() {}\nfn gained() {}\n").unwrap();
    support::git(&h.repo, &["commit", "-am", "gain line"]);
    fs::write(&file, &leftover).unwrap();
    let ask = |id: &str, command: langspan_core::Command| {
        let request = langspan::protocol::Request::new(id, command);
        langspan::ipc::client::call(&h.state, &request)
            .unwrap()
            .outcome
    };
    let register = langspan_core::Command::SessionRegister {
        session_id: "holder".into(),
        workspace_id: "w1".into(),
        parent: None,
        headless: false,
    };
    ask("register", register);
    let admit = |id: &str, paths: Vec<String>| {
        let outcome = ask(
            id,
            langspan_core::Command::Admit {
                session_id: "holder".into(),
                paths,
                ttl_ms: 60_000,
            },
        );
        assert!(
            matches!(outcome, langspan_core::Outcome::Admitted { .. }),
            "{outcome:?}"
        );
    };
    for n in 0..8 {
        let long = "d".repeat(200);
        admit(
            &format!("a-{n}"),
            (0..64).map(|i| format!("{long}/{n}/{i}")).collect(),
        );
    }
    admit("z", vec!["a.rs".into()]);
    match ask("view", langspan_core::Command::Status) {
        langspan_core::Outcome::Status { state, summary } => {
            assert!(!state.leases().contains_key("z"), "the view has room");
            assert!(summary.unwrap().omitted_open > 0);
        }
        other => panic!("{other:?}"),
    }

    let root = h.repo.to_str().unwrap();
    let out = h.cli(&["doctor", "restore", "--root", root, "--apply", "a.rs"]);
    assert_eq!(fs::read(&file).unwrap(), leftover, "{out:?}");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("session holder holds an active admission"),
        "{out:?}"
    );
}

/// Which sessions are live is asked by name, after the records are read. When
/// that question fails, nobody can say whose edit it is, so nothing is
/// restored; once it is answered, the same command goes through.
#[test]
fn restore_refuses_when_it_cannot_tell_whether_the_last_writer_is_live() {
    let h = Harness::new("unsure");
    let file = h.repo.join("a.rs");
    let leftover = "fn base_a() {}\nfn keep_a() {}\nfn written_by_a_session() {}\n";
    h.session_edit("s-writer", "edit-1", "a.rs", leftover);
    fs::write(&file, "fn base_a() {}\nfn keep_a() {}\nfn gained() {}\n").unwrap();
    support::git(&h.repo, &["commit", "-am", "gain line"]);
    fs::write(&file, leftover).unwrap();

    let failing = Arc::new(AtomicBool::new(true));
    fail_questions_by_name(&h.state, Arc::clone(&failing));
    let root = h.repo.to_str().unwrap();
    let restore = || h.cli(&["doctor", "restore", "--root", root, "--apply", "a.rs"]);
    let out = restore();
    assert_eq!(fs::read_to_string(&file).unwrap(), leftover, "{out:?}");
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Cannot check which sessions are live"),
        "{out:?}"
    );
    assert!(!h.state.join("backups").exists());

    failing.store(false, Ordering::Relaxed);
    let out = restore();
    assert!(out.status.success(), "{out:?}");
    assert!(fs::read_to_string(&file).unwrap().contains("gained"));
}

/// Stand between the coordinator at `state` and its callers: while `failing`,
/// a question that starts at a named record is answered with an error.
fn fail_questions_by_name(state: &Path, failing: Arc<AtomicBool>) {
    let socket = state.join("daemon.sock");
    let real = state.join("real.sock");
    fs::rename(&socket, &real).unwrap();
    let proxy = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let frame = |stream: &UnixStream| {
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line
    };
    std::thread::spawn(move || {
        for stream in proxy.incoming() {
            let mut stream = stream.unwrap();
            let asked = frame(&stream);
            if asked.is_empty() {
                continue;
            }
            let mut daemon = UnixStream::connect(&real).unwrap();
            daemon.write_all(asked.as_bytes()).unwrap();
            let mut reply = frame(&daemon);
            if failing.load(Ordering::Relaxed) && asked.contains(":0+0+0:") {
                let mut failed: Value = serde_json::from_str(&reply).unwrap();
                failed["outcome"] = serde_json::to_value(langspan_core::Outcome::Error {
                    code: "storage".into(),
                    message: "planted".into(),
                })
                .unwrap();
                reply = format!("{failed}\n");
            }
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
}

#[test]
fn doctor_respects_live_owner_and_flags_live_writer_when_sync_moves_head() {
    let h = Harness::new("live");
    support::git(&h.repo, &["checkout", "-b", "upstream"]);
    let head_b = "fn base_b() {}\nfn keep_b() {}\nfn upstream_b_line() {}\n";
    let head_c = "fn base_c() {}\nfn keep_c() {}\nfn upstream_c_line() {}\n";
    fs::write(h.repo.join("b.rs"), head_b).unwrap();
    fs::write(h.repo.join("c.rs"), head_c).unwrap();
    support::git(&h.repo, &["add", "b.rs", "c.rs"]);
    support::git(&h.repo, &["commit", "-m", "upstream additions"]);

    support::git(&h.repo, &["checkout", "main"]);
    fs::write(h.repo.join("main_only.rs"), "fn main_only() {}\n").unwrap();
    support::git(&h.repo, &["add", "main_only.rs"]);
    support::git(&h.repo, &["commit", "-m", "main commit"]);

    let stale_c = "fn base_c() {}\nfn keep_c() {}\nfn live_c_work() {}\n";
    h.session_edit("s-live-c", "edit-c-1", "c.rs", stale_c);
    support::git(&h.repo, &["checkout", "HEAD", "--", "c.rs"]);
    support::git(
        &h.repo,
        &["merge", "--no-ff", "upstream", "-m", "sync upstream"],
    );
    fs::write(h.repo.join("c.rs"), stale_c).unwrap();

    h.session_edit(
        "s-live-b",
        "edit-b-1",
        "b.rs",
        "fn base_b() {}\nfn keep_b() {}\n",
    );

    let report = h.doctor_json();
    let stale: Vec<String> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["detail"].as_str())
        .filter(|d| d.contains("lacks"))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        stale.len(),
        1,
        "only c.rs should be flagged (not b.rs): {stale:?}"
    );
    assert!(stale[0].contains("c.rs"), "{}", stale[0]);
    assert!(stale[0].contains("claude-code.s-live-c"), "{}", stale[0]);
    assert!(stale[0].contains("still live"), "{}", stale[0]);

    let bulk = h.cli(&[
        "doctor",
        "restore",
        "--root",
        h.repo.to_str().unwrap(),
        "--apply",
        "--json",
    ]);
    assert!(bulk.status.success(), "{bulk:?}");
    let bulk_json: Value = serde_json::from_slice(&bulk.stdout).unwrap();
    assert_eq!(bulk_json["applied"], json!(false));
    assert_eq!(bulk_json["files"][0]["path"], json!("c.rs"));
    assert_eq!(bulk_json["files"][0]["action"], json!("skipped"));
    assert_eq!(fs::read_to_string(h.repo.join("c.rs")).unwrap(), stale_c);

    let admit = h.cli(&[
        "admit",
        "claude-code.s-live-c",
        "c.rs",
        "--ttl-ms",
        "30000",
        "--request-id",
        "admit-c-1",
        "--json",
    ]);
    assert!(admit.status.success(), "{admit:?}");
    let blocked = h.cli(&[
        "doctor",
        "restore",
        "--root",
        h.repo.to_str().unwrap(),
        "--apply",
        "--json",
        "c.rs",
    ]);
    assert_eq!(blocked.status.code(), Some(1), "{blocked:?}");
    let blocked_json: Value = serde_json::from_slice(&blocked.stdout).unwrap();
    assert_eq!(blocked_json["files"][0]["action"], json!("skipped"));
    assert!(
        blocked_json["files"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("active admission lease")
    );
    assert_eq!(fs::read_to_string(h.repo.join("c.rs")).unwrap(), stale_c);

    let admit_json: Value = serde_json::from_slice(&admit.stdout).unwrap();
    let lease_id = admit_json["outcome"]["lease"]["lease_id"].as_str().unwrap();
    let completed = h.cli(&[
        "complete",
        "claude-code.s-live-c",
        lease_id,
        "--request-id",
        "complete-c-1",
    ]);
    assert!(completed.status.success(), "{completed:?}");

    let explicit = h.cli(&[
        "doctor",
        "restore",
        "--root",
        h.repo.to_str().unwrap(),
        "--apply",
        "--json",
        "c.rs",
    ]);
    assert!(explicit.status.success(), "{explicit:?}");
    let explicit_json: Value = serde_json::from_slice(&explicit.stdout).unwrap();
    assert_eq!(explicit_json["applied"], json!(true));
    assert_eq!(explicit_json["files"][0]["action"], json!("restored"));
    let saved_to = PathBuf::from(explicit_json["files"][0]["saved_to"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&saved_to).unwrap(), stale_c);
    assert_eq!(fs::read_to_string(h.repo.join("c.rs")).unwrap(), head_c);
}
