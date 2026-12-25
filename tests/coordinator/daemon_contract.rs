//! The daemon's contract through a real socket (issue #327): every request
//! type in every protocol version the daemon answers, the answer to a
//! version it does not, the frame limits `serve_connection` reads to, the
//! checks `prepare_move` makes before it hands a request on, and the answers `fit_frame` cuts to one
//! frame. Replies that are the same on every run are pinned in
//! `tests/golden/frames/`; to change one on purpose, see
//! `tests/support/golden.rs`.
#![cfg(unix)]

use crate::support;

use crate::golden;

use langspan::ipc::client;
use langspan::protocol::{MAX_FRAME_BYTES, PROTOCOL_VERSION, Request, Response};
use langspan_core::{Command, Outcome};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::time::{Duration, Instant};
use std::{fs, net::Shutdown};

/// How long a test waits for a coordinator it started, at most: a guard
/// against a hang, not a margin; on a busy machine a start can take far
/// longer than any fixed margin, and no test here checks how long (#887).
const START_HANG: Duration = Duration::from_secs(150);

/// A daemon of its own, on a state directory and a workspace directory of
/// the test's own.
struct Daemon {
    base: PathBuf,
    child: Child,
}

impl Daemon {
    fn start() -> Self {
        Self::start_by(&mut Process::new(env!("CARGO_BIN_EXE_langspan")))
    }

    fn start_by(program: &mut Process) -> Self {
        let base = support::scratch_dir("ls-contract");
        let state = base.join("state");
        fs::create_dir_all(&state).unwrap();
        for dir in [&base, &state] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let config = state.join("config.json");
        fs::write(&config, r#"{"io_timeout_ms":100,"owner_grants":true}"#).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        let child = program
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(&state))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut daemon = Self { base, child };
        let deadline = Instant::now() + START_HANG;
        while client::call(&state, &Request::new("ready", Command::Status)).is_err() {
            assert!(daemon.child.try_wait().unwrap().is_none(), "daemon exited");
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        daemon
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    /// Write `bytes` to a new connection, close the writing half, and read
    /// what the daemon answers until it closes the connection.
    fn exchange(&self, bytes: &[u8]) -> String {
        let socket = fs::canonicalize(self.state()).unwrap().join("daemon.sock");
        let mut stream = UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        stream.write_all(bytes).unwrap();
        // The daemon may have answered and closed already; macOS then
        // refuses the shutdown as not connected.
        let _ = stream.shutdown(Shutdown::Write);
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        reply
    }

    fn call(&self, id: &str, command: Command) -> Outcome {
        client::call(&self.state(), &Request::new(id, command))
            .unwrap()
            .outcome
    }

    /// A Git checkout at `base/name` holding `files`, registered as `id`.
    fn checkout(&self, id: &str, name: &str, files: &[(String, String)]) -> PathBuf {
        let root = self.base.join(name);
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let commit = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "init",
        ];
        for args in [
            &["init", "--quiet", "--initial-branch=main"][..],
            &["add", "."],
            &commit,
        ] {
            let status = Process::new("git").arg("-C").arg(&root).args(args).status();
            assert!(status.unwrap().success(), "git {args:?}");
        }
        let register = Command::WorkspaceRegister {
            workspace_id: id.into(),
            root: root.to_str().unwrap().into(),
        };
        let outcome = self.call(&format!("register-{id}"), register);
        assert!(matches!(outcome, Outcome::Workspace { .. }), "{outcome:?}");
        root
    }

    /// Ask `command` until its coverage says `files` are indexed whole.
    fn indexed(&self, command: &Command, files: u32) -> (String, Value) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let frame = self.exchange(&frame(
                &serde_json::to_value(Request::new("q", command.clone())).unwrap(),
            ));
            let reply: Value = serde_json::from_str(&frame).unwrap();
            let coverage = &reply["outcome"]["coverage"];
            if coverage["current_files"] == files && coverage["indexable_files"] == files {
                return (frame, reply);
            }
            assert!(Instant::now() < deadline, "never indexed: {reply}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn frame(request: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(request).unwrap();
    bytes.push(b'\n');
    bytes
}

/// Pin one reply frame as `tests/golden/frames/NAME.json`, byte for byte
/// but for its generation: that counts what the daemon recorded since it
/// started, such as its first check of the agent hosts, so it is set to 0.
fn pin(name: &str, reply: &str) {
    assert!(
        reply.len() <= MAX_FRAME_BYTES && reply.ends_with('\n'),
        "{reply}"
    );
    let mut value: Value = serde_json::from_str(reply).unwrap();
    assert!(value["generation"].is_u64(), "{reply}");
    value["generation"] = json!(0);
    let pinned = format!("{}\n", serde_json::to_string(&value).unwrap());
    golden::check(&format!("frames/{name}.json"), &pinned);
}

/// The length of `frame` with each number that differs between machines
/// counted as the one digit `0`: the generation (see `pin`) and a partial
/// file's `since_ms`, which is on the coordinator's boot-relative clock, so
/// it has fewer digits on a machine that started more recently.
fn steady_len(frame: &str) -> usize {
    let mut len = frame.len();
    for key in ["\"generation\":", "\"since_ms\":"] {
        for (at, _) in frame.match_indices(key) {
            let digits = frame[at + key.len()..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count();
            assert!(digits > 0, "{key} without a number in {frame}");
            len -= digits - 1;
        }
    }
    len
}

#[test]
fn steady_len_counts_each_varying_number_as_one_digit() {
    let at = |generation: &str, since: &str| {
        format!(
            r#"{{"generation":{generation},"outcome":{{"partial":[{{"path":"a","since_ms":{since}}}]}}}}"#
        )
    };
    let short = at("1", "123456");
    assert_eq!(steady_len(&short), short.len() - 5);
    assert_eq!(steady_len(&at("12", "1795521906123")), steady_len(&short));
}

#[test]
fn a_coordinator_short_of_open_files_answers_every_connection() {
    let mut program = Process::new("/bin/sh");
    let limited = r#"ulimit -n 64 && exec "$0" "$@""#;
    program.args(["-c", limited, env!("CARGO_BIN_EXE_langspan")]);
    let daemon = Daemon::start_by(&mut program);
    let socket = fs::canonicalize(daemon.state())
        .unwrap()
        .join("daemon.sock");
    let connect = |_| loop {
        if let Ok(stream) = UnixStream::connect(&socket) {
            break stream;
        }
        std::thread::yield_now();
    };
    let open: Vec<_> = (0..120).map(connect).collect();
    let status = daemon.call("while-full", Command::Status);
    assert!(matches!(status, Outcome::Status { .. }), "{status:?}");
    for (at, mut stream) in open.into_iter().enumerate() {
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.contains("read_timeout"), "connection {at}: {reply:?}");
    }
}

fn error_code(outcome: &Outcome) -> &str {
    match outcome {
        Outcome::Error { code, .. } => code,
        _ => "",
    }
}

/// `graph references NAME --limit LIMIT` in workspace `app`.
fn references(name: &str, limit: u32) -> Command {
    Command::GraphReferences {
        workspace_id: "app".into(),
        name: name.into(),
        limit,
    }
}

/// The request vectors of `command_vectors.rs`, one per wire request type.
fn vectors() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut vectors: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_str().unwrap().ends_with("-command-v12.json"))
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (
                name,
                serde_json::from_slice(&fs::read(path).unwrap()).unwrap(),
            )
        })
        .collect();
    vectors.sort_by(|a, b| a.0.cmp(&b.0));
    vectors
}

#[test]
fn every_request_type_is_answered_through_the_socket_in_every_version_the_daemon_reads() {
    let daemon = Daemon::start();
    let vectors = vectors();
    assert!(vectors.len() >= 60, "the request vectors moved");
    let unread = [
        "invalid_request",
        "invalid_frame",
        "read_timeout",
        "unsupported_version",
    ];
    for (name, vector) in &vectors {
        let mut request = vector.clone();
        let id = "contract";
        request["request_id"] = json!(id);
        let reply = daemon.exchange(&frame(&request));
        let case = format!("{name}: {reply}");
        assert!(
            reply.len() <= MAX_FRAME_BYTES && reply.ends_with('\n'),
            "{case}"
        );
        assert_eq!(reply.matches('\n').count(), 1, "{case}");
        let response: Response = serde_json::from_str(&reply).expect(&case);
        assert_eq!(response.version, PROTOCOL_VERSION, "{case}");
        assert_eq!(response.request_id, id, "{case}");
        assert!(!unread.contains(&error_code(&response.outcome)), "{case}");
    }
}

#[test]
fn a_version_the_daemon_does_not_answer_is_refused() {
    let daemon = Daemon::start();
    let status = json!({"request_id": "old", "command": {"op": "status"}});
    for (name, request, version) in [
        ("unsupported-older", &status, PROTOCOL_VERSION - 1),
        ("unsupported-newer", &status, PROTOCOL_VERSION + 1),
    ] {
        let mut request = request.clone();
        request["version"] = json!(version);
        pin(name, &daemon.exchange(&frame(&request)));
    }
}

#[test]
fn serve_connection_reads_one_frame_of_at_most_64_kib_and_answers_every_other_shape() {
    let daemon = Daemon::start();
    let mut largest =
        br#"{"version":12,"request_id":"largest","command":{"op":"workspace_list"}}"#.to_vec();
    largest.resize(MAX_FRAME_BYTES - 1, b' ');
    largest.push(b'\n');
    let mut over = largest.clone();
    over.insert(MAX_FRAME_BYTES - 2, b' ');
    let cases: [(&str, &[u8]); 5] = [
        ("largest-request", &largest),
        ("request-over-64-kib", &over),
        (
            "request-without-newline",
            br#"{"version":12,"request_id":"r","command":{"op":"status"}}"#,
        ),
        (
            "request-not-read",
            b"{\"version\":7,\"request_id\":\"r\",\"command\":{\"op\":\"nope\"}}\n",
        ),
        ("request-not-json", b"not json\n"),
    ];
    for (name, bytes) in cases {
        pin(name, &daemon.exchange(bytes));
    }
    let socket = fs::canonicalize(daemon.state())
        .unwrap()
        .join("daemon.sock");
    let mut silent = UnixStream::connect(socket).unwrap();
    silent
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let mut reply = String::new();
    silent.read_to_string(&mut reply).unwrap();
    pin("read-timeout", &reply);
}

#[test]
fn a_session_older_than_the_coordinator_hears_to_restart() {
    let daemon = Daemon::start();
    let older = PROTOCOL_VERSION - 1;
    let status = json!({"version": older, "request_id": "r", "command": {"op": "status"}});
    let mut unread = status.clone();
    unread["capabilities"] = json!(["swarms"]);
    let hook_of_0_71_0 = [
        json!({"op": "forget_told", "session_id": "s", "keys": [1]}),
        json!({"op": "interface_shown", "session_id": "s", "notice_ids": ["n"]}),
        json!({"op": "status_line", "root": "/app", "from_ms": 0}),
    ];
    let hook_of_0_71_0 = hook_of_0_71_0
        .map(|command| json!({"version": older, "request_id": "r", "command": command}));
    for request in [status, unread].into_iter().chain(hook_of_0_71_0) {
        let reply = daemon.exchange(&frame(&request));
        let response: Response = serde_json::from_str(&reply).unwrap();
        assert_eq!(response.version, older, "{reply}");
        let code = error_code(&response.outcome);
        let refused = code == "unsupported_version"
            || code == "invalid_request" && response.request_id.is_empty();
        assert!(refused, "{reply}");
        let sentence = "This session started before LangSpan was updated. Restart the session.";
        assert!(reply.contains(sentence), "{reply}");
    }
}

#[test]
fn no_answer_but_the_sentence_to_restart_goes_out_in_an_older_version() {
    let daemon = Daemon::start();
    support::owner_grants(&daemon.state(), false);
    let older = PROTOCOL_VERSION - 1;
    let owners = json!({"op": "workspace_remove", "workspace_id": "w", "apply": true});
    let owners = json!({"version": older, "request_id": "r", "command": owners});
    let mut torn = frame(&owners);
    torn.pop();
    for (request, code) in [(frame(&owners), "owner_grant_off"), (torn, "invalid_frame")] {
        let reply = daemon.exchange(&request);
        let response: Response = serde_json::from_str(&reply).unwrap();
        assert_eq!(error_code(&response.outcome), code, "{reply}");
        assert_eq!(response.version, PROTOCOL_VERSION, "{reply}");
    }
}

#[test]
fn prepare_move_refuses_each_root_it_cannot_verify_and_changes_nothing() {
    let daemon = Daemon::start();
    let file = vec![("lib.rs".to_owned(), "pub fn one() {}\n".to_owned())];
    let old = daemon.checkout("app", "app", &file);
    let unrelated = vec![("lib.rs".to_owned(), "pub fn two() {}\n".to_owned())];
    let other = daemon.checkout("other", "other", &unrelated);
    fs::create_dir_all(old.join("sub")).unwrap();
    let plain = daemon.base.join("plain");
    fs::create_dir(&plain).unwrap();
    let text = |path: &Path| path.to_str().unwrap().to_owned();
    let long = format!("/{}", "a".repeat(4096));
    let cases = [
        (long.clone(), false, "invalid_root"),
        (text(&daemon.base.join("missing")), false, "invalid_root"),
        (text(&old.join("lib.rs")), false, "invalid_root"),
        (text(&plain), false, "not_checkout_top"),
        (text(&old.join("sub")), false, "not_checkout_top"),
        (text(&other), false, "old_root_exists"),
        (text(&other), true, "different_repository"),
    ];
    for (root, switch, code) in cases {
        let command = Command::WorkspaceMove {
            workspace_id: "app".into(),
            root: root.clone(),
            switch,
        };
        let outcome = daemon.call("move", command);
        assert_eq!(
            error_code(&outcome),
            code,
            "{root} switch={switch}: {outcome:?}"
        );
    }
    let clone = |name: &str| {
        let root = daemon.base.join(name);
        let from = ["clone", "--quiet", old.to_str().unwrap()];
        let status = Process::new("git").args(from).arg(&root).status();
        assert!(status.unwrap().success());
        fs::canonicalize(root).unwrap()
    };
    let switch = |id: &str, root: &Path| {
        let command = Command::WorkspaceMove {
            workspace_id: "app".into(),
            root: text(root),
            switch: true,
        };
        daemon.call(id, command)
    };
    let taken = clone("taken");
    let register = Command::WorkspaceRegister {
        workspace_id: "taken".into(),
        root: text(&taken),
    };
    daemon.call("register-taken", register);
    assert_eq!(
        error_code(&switch("to-taken", &taken)),
        "workspace_conflict"
    );
    let root_of_app = || {
        let list = Command::WorkspaceList { after: None };
        let Outcome::Workspaces { workspaces, .. } = daemon.call("list", list) else {
            panic!("no workspaces")
        };
        let app = workspaces.iter().find(|w| w.workspace_id == "app");
        app.unwrap().root.clone()
    };
    assert_eq!(root_of_app(), text(&old), "nothing changed");
    let second = clone("second");
    for (id, root) in [("switch-away", &second), ("switch-back", &old)] {
        let outcome = switch(id, root);
        let switched = matches!(outcome, Outcome::WorkspaceMoved { .. });
        assert!(switched, "{outcome:?}");
        assert_eq!(root_of_app(), text(root));
    }
    let moved = daemon.base.join("moved");
    fs::rename(&old, &moved).unwrap();
    let to = |switch| Command::WorkspaceMove {
        workspace_id: "app".into(),
        root: text(&moved),
        switch,
    };
    assert_eq!(
        error_code(&daemon.call("switch", to(true))),
        "old_root_missing"
    );
    let outcome = daemon.call("follow", to(false));
    assert!(
        matches!(outcome, Outcome::WorkspaceMoved { .. }),
        "{outcome:?}"
    );
    let unknown = Command::WorkspaceMove {
        workspace_id: "nobody".into(),
        root: text(&moved),
        switch: false,
    };
    assert_eq!(
        error_code(&daemon.call("unknown", unknown)),
        "workspace_not_found"
    );
}

/// Long paths, 210 definitions of `target` and 200 files with a syntax
/// error: more than one frame holds of either.
fn long_paths() -> Vec<(String, String)> {
    let deep = format!("{}/{}", "d".repeat(200), "e".repeat(200));
    let mut files: Vec<_> = (0..210)
        .map(|n| {
            (
                format!("{deep}/good_{n:03}.rs"),
                "pub fn target() {}\n".to_owned(),
            )
        })
        .collect();
    files.extend((0..200).map(|n| {
        (
            format!("{deep}/bad_{n:03}.rs"),
            "pub fn broken( {\n".to_owned(),
        )
    }));
    files
}

#[test]
fn answers_longer_than_one_frame_are_cut_to_fit_and_say_so() {
    let daemon = Daemon::start();
    daemon.checkout("app", "app", &long_paths());
    let (frame, reply) = daemon.indexed(&references("target", 200), 410);
    assert!(frame.len() <= MAX_FRAME_BYTES, "{}", frame.len());
    let kept = reply["outcome"]["symbols"].as_array().unwrap().len();
    let summary = format!(
        "graph references: {} bytes, {kept} of 210 definitions, truncated {}\n",
        steady_len(&frame),
        reply["outcome"]["truncated"]
    );
    golden::check("frames/cut-to-one-frame.txt", &summary);
}

#[test]
fn the_summary_vector_reads_counts() {
    let daemon = Daemon::start();
    let vector = include_bytes!("../../fixtures/state-summary-command-v12.json");
    let mut request: Value = serde_json::from_slice(vector).unwrap();
    let reply = daemon.exchange(&frame(&request));
    assert!(reply.contains("unknown_workspace"), "{reply}");
    let root = daemon.checkout("app", "app", &[("a.rs".into(), "fn a() {}\n".into())]);
    request["command"]["root"] = root.to_string_lossy().into();
    let reply = daemon.exchange(&frame(&request));
    let response: Response = serde_json::from_str(&reply).unwrap();
    assert!(
        matches!(response.outcome, Outcome::StateSummary { .. }),
        "{reply}"
    );
}
