//! A real coordinator, its owner-only socket and, when `config.json` turns
//! it on, its loopback WebSocket, with a client of each (issues #628 and
//! #653). The tests that use it verify the operating system's sockets and
//! the coordinator's processes, so nothing here is mocked.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::{fs::PermissionsExt, net::UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

static NEXT: AtomicU64 = AtomicU64::new(0);

/// How long a test waits for one frame it expects.
pub const FRAME_WAIT: Duration = Duration::from_secs(10);

pub struct Coordinator {
    pub base: PathBuf,
    pub state: PathBuf,
    pub websocket: Option<SocketAddr>,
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
        let mut websocket = None;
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
            match event["event"].as_str() {
                Some("websocket_ready") => {
                    websocket = event["address"].as_str().map(|a| a.parse().unwrap());
                }
                Some("daemon_ready") => break,
                _ => {}
            }
        }
        Ok(Self {
            base,
            state,
            websocket,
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

    /// Runs `langspan websocket ARGS` for this state directory: its stdout.
    pub fn websocket_command(&self, args: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("websocket")
            .args(args)
            .arg("--state-dir")
            .arg(&self.state)
            .arg("--json")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    pub fn token(&self, name: &str) -> String {
        let issued: Value =
            serde_json::from_str(&self.websocket_command(&["token", name])).unwrap();
        issued["token"].as_str().unwrap().to_owned()
    }

    /// The `Host` a client names for the WebSocket.
    pub fn host(&self) -> String {
        self.websocket.unwrap().to_string()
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
    json!({"version":10,"request_id":id,"capabilities":["subscriptions","versioned_keys"],"command":command})
}

/// A file key with every key below it.
pub fn whole(path: &str) -> Value {
    json!([{"key":{"type":"file","path":path},"below":true}])
}

#[derive(Clone, Copy, Debug)]
pub enum Transport {
    Socket,
    WebSocket,
}

pub const BOTH: [Transport; 2] = [Transport::Socket, Transport::WebSocket];

/// The `config.json` of a coordinator that serves `transport`.
pub fn config_for(transport: Transport) -> Value {
    match transport {
        Transport::Socket => json!({}),
        Transport::WebSocket => json!({"websocket":{"address":"127.0.0.1:0"}}),
    }
}

/// A client holding one connection open.
pub enum Client {
    Socket(BufReader<UnixStream>),
    Web(BufReader<TcpStream>),
}

/// The handshake for the WebSocket at `address` with `headers`: the status
/// and the stream, positioned after the response head.
pub fn handshake(address: SocketAddr, headers: &[(&str, String)]) -> (u16, BufReader<TcpStream>) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(FRAME_WAIT)).unwrap();
    let mut head = String::from("GET / HTTP/1.1\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    let mut reader = BufReader::new(stream);
    let mut status = String::new();
    reader.read_line(&mut status).unwrap();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" || line.is_empty() {
            break;
        }
    }
    let code = status
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    (code, reader)
}

/// The headers a well-formed client sends, with `token`.
pub fn upgrade_headers(host: &str, token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Host", host.to_owned()),
        ("Upgrade", "websocket".into()),
        ("Connection", "Upgrade".into()),
        ("Sec-WebSocket-Version", "13".into()),
        ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==".into()),
        (
            "Sec-WebSocket-Protocol",
            format!("langspan.v1, langspan.token.{token}"),
        ),
    ]
}

impl Client {
    pub fn open(coordinator: &Coordinator, transport: Transport) -> Self {
        match transport {
            Transport::Socket => {
                let stream = UnixStream::connect(coordinator.socket_path()).unwrap();
                stream.set_read_timeout(Some(FRAME_WAIT)).unwrap();
                Self::Socket(BufReader::new(stream))
            }
            Transport::WebSocket => {
                let token =
                    coordinator.token(&format!("client-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
                let (status, reader) = handshake(
                    coordinator.websocket.unwrap(),
                    &upgrade_headers(&coordinator.host(), &token),
                );
                assert_eq!(status, 101, "the WebSocket handshake was refused");
                Self::Web(reader)
            }
        }
    }

    pub fn send(&mut self, frame: &Value) {
        match self {
            Self::Socket(reader) => writeln!(reader.get_mut(), "{frame}").unwrap(),
            Self::Web(reader) => {
                let payload = frame.to_string().into_bytes();
                let mask = [7u8, 1, 9, 3];
                let mut bytes = vec![0x81u8];
                match payload.len() {
                    length @ 0..=125 => bytes.push(0x80 | length as u8),
                    length @ 126..=0xffff => {
                        bytes.push(0x80 | 126);
                        bytes.extend((length as u16).to_be_bytes());
                    }
                    length => {
                        bytes.push(0x80 | 127);
                        bytes.extend((length as u64).to_be_bytes());
                    }
                }
                bytes.extend(mask);
                bytes.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, k)| b ^ k));
                reader.get_mut().write_all(&bytes).unwrap();
            }
        }
    }

    /// The next frame, or `None` once the coordinator closed the connection.
    pub fn next(&mut self) -> Option<Value> {
        match self {
            Self::Socket(reader) => {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(_) if !line.ends_with('\n') => None,
                    Ok(_) => {
                        Some(serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}")))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => None,
                    Err(e) => panic!("no frame within {FRAME_WAIT:?}: {e}"),
                }
            }
            Self::Web(reader) => loop {
                let mut head = [0u8; 2];
                match reader.read_exact(&mut head) {
                    Ok(()) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
                        ) =>
                    {
                        return None;
                    }
                    Err(e) => panic!("no frame within {FRAME_WAIT:?}: {e}"),
                }
                assert_eq!(head[1] & 0x80, 0, "a server frame is never masked");
                let length = match head[1] & 0x7f {
                    126 => {
                        let mut n = [0u8; 2];
                        reader.read_exact(&mut n).unwrap();
                        u64::from(u16::from_be_bytes(n))
                    }
                    127 => {
                        let mut n = [0u8; 8];
                        reader.read_exact(&mut n).unwrap();
                        u64::from_be_bytes(n)
                    }
                    n => u64::from(n),
                };
                let mut payload = vec![0u8; length as usize];
                reader.read_exact(&mut payload).unwrap();
                match head[0] & 0x0f {
                    0x1 => return Some(serde_json::from_slice(&payload).unwrap()),
                    0x8 => return None,
                    _ => {}
                }
            },
        }
    }

    /// The next frame, which must exist.
    pub fn frame(&mut self) -> Value {
        self.next().expect("the coordinator closed the connection")
    }
}
