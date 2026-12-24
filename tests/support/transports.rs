//! A real coordinator and a client of its owner-only socket (issue #628).
//! The tests that use it verify the operating system's sockets and the
//! coordinator's processes, so nothing here is mocked.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// How long a test waits for one frame it expects.
pub const FRAME_WAIT: Duration = Duration::from_secs(10);

pub struct Coordinator {
    pub base: PathBuf,
    pub state: PathBuf,
    child: Child,
    /// The last seq `edit` found: the next looks after it.
    seen: std::cell::Cell<u64>,
}

impl Drop for Coordinator {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn private_dir(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

impl Coordinator {
    /// A coordinator of its own with `config` as its `config.json`, once it
    /// is ready; its stderr when it stops before that.
    pub fn try_start(config: Value) -> Result<Self, String> {
        let base = super::support::scratch_dir("ls-tr");
        let state = base.join("state");
        private_dir(&base);
        private_dir(&state);
        let path = state.join("config.json");
        std::fs::write(&path, config.to_string()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_CLOCK_AHEAD", base.join("clock-ahead"))
            .args(["daemon", "--state-dir"])
            .arg(super::support::socket_fits(&state))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Read on a thread of its own until the end, so the coordinator never
        // blocks on a full pipe.
        let stderr = child.stderr.take().unwrap();
        let (lines, read) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = lines.send(line);
            }
        });
        let mut seen = String::new();
        loop {
            let Ok(line) = read.recv_timeout(Duration::from_secs(20)) else {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_dir_all(&base);
                return Err(seen);
            };
            seen.push_str(&line);
            seen.push('\n');
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if event["event"] == "daemon_ready" {
                break;
            }
        }
        Ok(Self {
            base,
            state,
            child,
            seen: std::cell::Cell::new(0),
        })
    }

    pub fn start(config: Value) -> Self {
        Self::try_start(config)
            .unwrap_or_else(|stderr| panic!("the coordinator did not start: {stderr}"))
    }

    /// Moves the coordinator's clock to `ms` ahead of the machine's.
    pub fn set_clock_ahead(&self, ms: u64) {
        std::fs::write(self.base.join("clock-ahead"), ms.to_string()).unwrap();
    }

    pub fn socket_path(&self) -> PathBuf {
        std::fs::canonicalize(&self.state)
            .unwrap()
            .join("daemon.sock")
    }

    /// One request on a connection of its own, as a hook sends it.
    pub fn call(&self, request: &Value) -> Value {
        let mut stream = UnixStream::connect(self.socket_path()).unwrap();
        stream.set_read_timeout(Some(FRAME_WAIT)).unwrap();
        writeln!(stream, "{request}").unwrap();
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply).unwrap();
        serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply:?}"))
    }

    /// A Git checkout holding `files`, registered as `id`.
    pub fn workspace(&self, id: &str, files: &[&str]) -> PathBuf {
        let texts: Vec<(&str, &str)> = files.iter().map(|file| (*file, "fn f() {}\n")).collect();
        self.workspace_of(id, &texts)
    }

    /// A Git checkout holding each path with its text, registered as `id`.
    pub fn workspace_of(&self, id: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = self.base.join(id);
        for (file, text) in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        for args in [
            &["init", "--quiet", "--initial-branch=main"][..],
            &["add", "."],
            &["commit", "--quiet", "--allow-empty", "-m", "init"],
        ] {
            let status = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        }
        let reply = self.call(&request(
            &format!("register-{id}"),
            json!({"op":"workspace_register","workspace_id":id,"root":root}),
        ));
        assert_eq!(reply["outcome"]["type"], "workspace", "{reply}");
        root
    }

    pub fn session(&self, id: &str, workspace: &str) {
        let reply = self.call(&request(
            &format!("session-{id}"),
            json!({"op":"session_register","session_id":id,"workspace_id":workspace}),
        ));
        assert_eq!(reply["outcome"]["type"], "session", "{reply}");
    }

    /// Admits `path` for `session` and completes the lease: the seq of the
    /// `lease_granted` event.
    pub fn edit(&self, id: &str, session: &str, path: &str) -> u64 {
        let admitted = self.call(&request(
            id,
            json!({"op":"admit","session_id":session,"paths":[path],"ttl_ms":60000}),
        ));
        assert_eq!(admitted["outcome"]["type"], "admitted", "{admitted}");
        let lease = admitted["outcome"]["lease"]["lease_id"].clone();
        let completed = self.call(&request(
            &format!("{id}-done"),
            json!({"op":"complete","session_id":session,"lease_id":lease}),
        ));
        assert_eq!(completed["outcome"]["type"], "completed", "{completed}");
        loop {
            let events = self.call(&request(
                &format!("{id}-events"),
                json!({"op":"events","after":self.seen.get(),"limit":1000}),
            ));
            let events = events["outcome"]["events"].as_array().unwrap().clone();
            let last = events.last().and_then(|recorded| recorded["seq"].as_u64());
            if let Some(found) = events
                .iter()
                .find(|recorded| recorded["event"]["lease"]["lease_id"] == lease)
                .and_then(|recorded| recorded["seq"].as_u64())
            {
                self.seen.set(found);
                return found;
            }
            self.seen
                .set(last.expect("the lease's event is in the log"));
        }
    }
}

pub fn request(id: &str, command: Value) -> Value {
    json!({"version":10,"request_id":id,"command":command})
}

/// A `subscribe` request naming the `subscriptions` capability.
pub fn subscribe(
    id: &str,
    workspace: &str,
    session: &str,
    keys: Value,
    after_seq: Option<u64>,
) -> Value {
    let mut command =
        json!({"op":"subscribe","workspace_id":workspace,"session_id":session,"keys":keys});
    if let Some(after) = after_seq {
        command["after_seq"] = after.into();
    }
    json!({"version":10,"request_id":id,"capabilities":["subscriptions"],"command":command})
}

/// A file key with every key below it.
pub fn whole(path: &str) -> Value {
    json!([{"key":{"type":"file","path":path},"below":true}])
}

/// A client holding one connection open.
pub struct Client(pub BufReader<UnixStream>);

impl Client {
    pub fn open(coordinator: &Coordinator) -> Self {
        let stream = UnixStream::connect(coordinator.socket_path()).unwrap();
        stream.set_read_timeout(Some(FRAME_WAIT)).unwrap();
        Self(BufReader::new(stream))
    }

    pub fn send(&mut self, frame: &Value) {
        writeln!(self.0.get_mut(), "{frame}").unwrap();
    }

    /// The next frame, or `None` once the coordinator closed the connection.
    pub fn next(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.0.read_line(&mut line) {
            Ok(_) if !line.ends_with('\n') => None,
            Ok(_) => Some(serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"))),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => None,
            Err(e) => panic!("no frame within {FRAME_WAIT:?}: {e}"),
        }
    }

    /// The next frame, which must exist.
    pub fn frame(&mut self) -> Value {
        self.next().expect("the coordinator closed the connection")
    }
}
