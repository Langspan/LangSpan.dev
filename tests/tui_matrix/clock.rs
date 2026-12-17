use langspan::{
    protocol::{Request, Response, encode, read_frame},
    store::Store,
};
use std::{
    fs,
    io::Write,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
};

pub(super) struct Fixture {
    socket: PathBuf,
    stopping: Arc<AtomicBool>,
    tick: Arc<AtomicU64>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    pub(super) fn open(dir: &Path) -> Self {
        fs::create_dir_all(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        const NOON: u64 = 1_797_422_400_000;
        let mut store =
            Store::open_with_wall_clock(&dir.join("state.sqlite3"), Box::new(|| NOON)).unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let tick = Arc::new(AtomicU64::new(
            store.state().clock_anchor().unwrap().clock_ms,
        ));
        let clock = tick.clone();
        let thread = thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                if stop.load(Ordering::Acquire) {
                    break;
                }
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let req: Request = serde_json::from_slice(&read_frame(&stream).unwrap()).unwrap();
                let mut command = req.command;
                match &mut command {
                    langspan_core::Command::StateSummary { from_ms, .. }
                    | langspan_core::Command::StatusLine { from_ms, .. }
                    | langspan_core::Command::Today { from_ms, .. } => *from_ms = NOON - 43_200_000,
                    _ => {}
                }
                let now = clock.load(Ordering::Acquire);
                let result = store
                    .execute(&req.request_id, &command, &command, now)
                    .unwrap();
                if let Some(session_id) = langspan_core::acting_session(&command)
                    && langspan_core::session_seen_due(store.state(), session_id, now)
                {
                    let seen = langspan_core::Command::SessionSeen {
                        session_id: session_id.into(),
                    };
                    let id = format!("seen-{now}-{session_id}");
                    store.execute(&id, &seen, &seen, now).unwrap();
                }
                let reply = Response {
                    version: req.version,
                    request_id: req.request_id,
                    replayed: result.replayed,
                    generation: result.generation,
                    lease_valid: result.lease_valid,
                    outcome: result.outcome,
                };
                let _ = stream.write_all(&encode(&reply).unwrap());
            }
        });
        Self {
            socket,
            stopping,
            tick,
            thread: Some(thread),
        }
    }

    pub(super) fn advance(&self) {
        self.tick.fetch_add(100, Ordering::Release);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        let _ = UnixStream::connect(&self.socket);
        if let Some(thread) = self.thread.take() {
            let result = thread.join();
            if !std::thread::panicking() {
                result.unwrap();
            }
        }
    }
}
