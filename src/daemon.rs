//! Bounded local transport; one dedicated owner applies and persists all state.

pub use crate::ids::registration::Registration;

mod connection;
mod endpoint;
mod first_picture;
mod host_worker;
mod index_queries;
mod index_worker;
mod line_worker;
mod liveness_worker;
mod prepare;
mod repository;
mod request_id;
mod request_validation;
mod scan_worker;
mod seen;
mod upkeep;
mod workspace_reader;

/// The state owner and its workers.
mod unix {
    use super::Registration;
    use super::connection::{Context, accept_socket};
    use super::host_worker::host_worker;
    use super::index_queries::{
        checked_calls, graph_context, graph_query, inflight_worktrees, prepare_admit, prepare_brief,
    };
    use super::index_worker::{
        IndexJob, IndexWork, PruneJob, PruneResult, index_worker, open_index,
    };
    use super::line_worker::start_line_workers;
    use super::liveness_worker::{Probed, Worker as LivenessWorker};
    use super::prepare::prepare;
    use super::scan_worker::{self, ScanResult};
    use super::workspace_reader::{Completed, Inputs, Reader};
    use crate::fs::local;
    use crate::{
        protocol::{PROTOCOL_VERSION, Request, Response},
        store::{Execution, Store},
    };
    use langspan_core::{Command, ErrorCode, Outcome, Route, State};
    use serde::Deserialize;
    use std::{
        collections::BTreeMap,
        fs,
        io::{self, Read},
        path::{Path, PathBuf},
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };
    use tokio::sync::oneshot;

    #[derive(Debug, Clone, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub(super) struct Config {
        pub(super) io_timeout_ms: u64,
        pub(super) request_timeout_ms: u64,
        /// The daemon compacts the event log when it starts and once a day,
        /// keeping this many days (ADR 0025, J7).
        retention_days: u32,
        /// How often the agent hosts on this machine are checked for a
        /// LangSpan install (roadmap A7). The first check is at start.
        host_check_ms: u64,
        /// Owner-grant commands are carried out only while this is on
        /// (issue #335, ADR 0039). Read again for each one, never at start.
        pub(super) owner_grants: bool,
    }
    impl Default for Config {
        fn default() -> Self {
            Self {
                io_timeout_ms: 2000,
                request_timeout_ms: 4000,
                retention_days: langspan_core::MIN_RETENTION_DAYS,
                host_check_ms: 3_600_000,
                owner_grants: false,
            }
        }
    }
    impl Config {
        fn parse_or_name_all_unknown(
            path: &Path,
            mut text: serde_json::Value,
        ) -> Result<Self, crate::Error> {
            let mut unknown = Vec::new();
            loop {
                let error = match serde_json::from_value(text.clone()) {
                    Ok(config) if unknown.is_empty() => return Ok(config),
                    Ok(_) => break,
                    Err(error) => error,
                };
                let key = crate::text::unknown_name(&error);
                let was_there = |key: &String| {
                    let keys = text.as_object_mut();
                    keys.is_some_and(|keys| keys.remove(key).is_some())
                };
                match key.filter(was_there) {
                    Some(key) => unknown.push(format!("`{key}`")),
                    None if unknown.is_empty() => return Err(error.into()),
                    None => break,
                }
            }
            let unknown = unknown.join(", ");
            Err(format!("{} has settings this version of LangSpan doesn't know; another version of LangSpan may have written them. Remove them from the file: {unknown}", path.display()).into())
        }

        pub(super) fn read(directory: &Path) -> Result<Self, crate::Error> {
            let path = directory.join("config.json");
            let result = match local::private_file(&path, false) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    file.take(8193).read_to_end(&mut bytes)?;
                    if bytes.len() > 8192 {
                        return Err("config.json exceeds 8 KiB".into());
                    }
                    Self::parse_or_name_all_unknown(&path, serde_json::from_slice(&bytes)?)?
                }
                Err(error)
                    if error
                        .downcast_ref::<io::Error>()
                        .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
                {
                    Self::default()
                }
                Err(error) => return Err(error),
            };
            if !(100..=5000).contains(&result.io_timeout_ms)
                || !(100..=5000).contains(&result.request_timeout_ms)
                || !(100..=86_400_000).contains(&result.host_check_ms)
                || !(langspan_core::MIN_RETENTION_DAYS..=langspan_core::MAX_RETENTION_DAYS)
                    .contains(&result.retention_days)
            {
                return Err(
                    "config limits: io_timeout_ms/request_timeout_ms 100..5000, host_check_ms 100..86400000, retention_days 7..3650"
                        .into(),
                );
            }
            Ok(result)
        }
    }
    pub(super) struct Job {
        pub(super) request: Request,
        pub(super) reply: oneshot::Sender<Response>,
        /// A worker's report about one registration of a workspace: refused,
        /// unhandled, once the workspace is no longer in it.
        of: Option<Registration>,
        pub(super) completed: Option<Completed>,
        pub(super) probed: Option<Probed>,
    }
    impl Job {
        /// A client's request, answered on `reply`.
        pub(super) fn new(request: Request, reply: oneshot::Sender<Response>) -> Self {
            let of = None;
            Self {
                request,
                reply,
                of,
                completed: None,
                probed: None,
            }
        }
    }

    /// How often the daemon compacts.
    const COMPACTION_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

    /// How often the state owner checks that its state directory is still
    /// the one it started with, and whether it has been idle too long.
    const WATCH_EVERY: Duration = Duration::from_secs(1);

    /// The state directory the daemon started with, by identity, so that a
    /// folder made later at the same path is not taken for it (issue #239).
    struct StateAnchor {
        path: PathBuf,
        identity: (u64, u64),
    }
    impl StateAnchor {
        fn of(path: &Path) -> io::Result<Self> {
            Ok(Self {
                path: path.to_owned(),
                identity: crate::fs::identity::of_path(path)?,
            })
        }

        /// Why the daemon must stop serving this directory, if it must: it
        /// was removed, replaced by another folder, or is no longer
        /// owner-only. The reason code and a detail for the log.
        fn lost(&self) -> Option<(&'static str, String)> {
            match crate::fs::identity::of_path(&self.path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Some((
                    "state_directory_removed",
                    format!("{} no longer exists", self.path.display()),
                )),
                Err(_) => None,
                Ok(identity) if identity != self.identity => Some((
                    "state_directory_replaced",
                    format!("{} is now another folder", self.path.display()),
                )),
                Ok(_) => local::check_private_directory(&self.path)
                    .err()
                    .map(|error| ("state_directory_not_private", error.to_string())),
            }
        }
    }

    /// How long nobody needs a coordinator before it ends (ADR 0040).
    const IDLE_LIMIT: Duration = Duration::from_secs(300);
    fn idle_limit() -> Option<Duration> {
        let set = crate::text::test_setting::var("LANGSPAN_TEST_IDLE_EXIT_MS").ok();
        let is_started_by_hand = crate::ipc::autostart::disabled() && !cfg!(debug_assertions);
        idle_limit_of(set.as_deref(), is_started_by_hand)
    }
    fn idle_limit_of(value: Option<&str>, is_started_by_hand: bool) -> Option<Duration> {
        match value.and_then(|text| text.trim().parse::<u64>().ok()) {
            None => (!is_started_by_hand).then_some(IDLE_LIMIT),
            Some(0) => None,
            Some(ms) => Some(Duration::from_millis(ms.max(100))),
        }
    }

    /// The longest rest between two quick Git scans, and how long after a
    /// workspace's last scan a hook's urgent rescan may run (#146): 2 s and
    /// 5 s, or `LANGSPAN_TEST_SCAN_EVERY_MS` (50 to 2000 ms) with the urgent
    /// wait kept at 5/2 of it, so a test need not sit through real scan
    /// rounds (#455). It can only shorten the defaults; a value that is not
    /// a number keeps them. Read in every build, since the integration tests
    /// run the real binary.
    fn scan_timing_of(value: Option<&str>) -> (Duration, Duration) {
        let every = value
            .and_then(|text| text.trim().parse::<u64>().ok())
            .map_or(2000, |ms| ms.clamp(50, 2000));
        (
            Duration::from_millis(every),
            Duration::from_millis(every * 5 / 2),
        )
    }

    /// Whether the writer starts a Git scan at `now`: never while one is
    /// running, and otherwise when an urgent rescan is due or the tick at
    /// `next_scan` has come.
    fn scan_due(now: Instant, next_scan: Instant, scan_pending: bool, urgent_due: bool) -> bool {
        !scan_pending && (urgent_due || now >= next_scan)
    }

    /// How long to rest after a scan that took `took`: `times` as long, and
    /// never longer than `most`.
    fn rest_after(took: Duration, times: u32, most: Duration) -> Duration {
        (took * times).clamp(most / 40, most)
    }

    /// When a client last connected or finished, for the idle limit.
    #[derive(Clone)]
    pub(super) struct Activity(Arc<std::sync::Mutex<Instant>>);
    impl Activity {
        pub(super) fn new() -> Self {
            Self(Arc::new(std::sync::Mutex::new(Instant::now())))
        }
        pub(super) fn touch(&self) {
            self.touch_at(Instant::now());
        }
        fn touch_at(&self, now: Instant) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = now;
        }
        fn idle_at(&self, now: Instant) -> Duration {
            now.saturating_duration_since(*self.0.lock().unwrap_or_else(|e| e.into_inner()))
        }
    }

    /// Logs why the daemon is stopping and ends the process. Called by the
    /// state owner between requests, so no transaction of its own is open.
    fn stop(level: &str, reason: &str, detail: &str, code: i32) -> ! {
        stopping(&mut std::io::stderr().lock(), level, reason, detail);
        std::process::exit(code)
    }

    fn stopping(out: &mut impl std::io::Write, level: &str, reason: &str, detail: &str) {
        let _ = crate::text::log_line::write_json_line(
            out,
            &serde_json::json!({"level":level,"event":"daemon_stopping","reason":reason,"detail":detail}),
        );
    }

    /// The signal that asked the coordinator to stop, once one has.
    type AskedToStop = Arc<std::sync::OnceLock<&'static str>>;

    /// Catches SIGTERM (`uninstall`, a service manager), SIGINT and SIGHUP
    /// (a terminal) so the state owner stops through [`stop`] (issue #292).
    /// Replaces an inherited ignored disposition too. Called before the
    /// socket exists, so no client learns this process's id while a signal
    /// would still end it at once.
    fn stop_on_signal() -> Result<AskedToStop, crate::Error> {
        use tokio::signal::unix::{SignalKind, signal};
        let asked = AskedToStop::default();
        for (kind, name) in [
            (SignalKind::terminate(), "SIGTERM"),
            (SignalKind::interrupt(), "SIGINT"),
            (SignalKind::hangup(), "SIGHUP"),
        ] {
            let mut stream =
                signal(kind).map_err(|e| format!("listen for {name} to stop cleanly: {e}"))?;
            let asked = asked.clone();
            tokio::spawn(async move {
                if stream.recv().await.is_some() {
                    let _ = asked.set(name);
                }
            });
        }
        Ok(asked)
    }

    /// Each connection is an open file, and launchd starts a process with 256.
    fn allow_open_files() {
        use rustix::process::{Resource, getrlimit, setrlimit};
        let mut files = getrlimit(Resource::Nofile);
        let most = files.maximum.map_or(10_240, |most| most.min(10_240));
        if files.current.is_some_and(|now| now < most) {
            files.current = Some(most);
            let _ = setrlimit(Resource::Nofile, files);
        }
    }

    /// Makes a panic on any of the coordinator's threads end the process
    /// with status 1 (issue #329). Unwinding would end only that thread and
    /// leave the socket accepting requests nobody answers; a removed
    /// socket lets a hook start one. Writes one structured line in place of
    /// the default message. Only `langspan daemon` installs it: the hooks
    /// keep their own panic fallback (`main.rs`).
    fn stop_on_panic(directory: PathBuf) {
        std::panic::set_hook(Box::new(move |info| {
            super::endpoint::remove(&directory);
            let thread = std::thread::current();
            let detail = format!(
                "{} at {}",
                info.payload_as_str().unwrap_or("a panic with no message"),
                info.location()
                    .map_or_else(|| "an unknown location".to_owned(), ToString::to_string)
            );
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"error","event":"daemon_stopping","reason":"panic","thread":thread.name().unwrap_or("unnamed"),"detail":detail}),
            );
            std::process::exit(1)
        }));
    }

    /// For tests only, in a debug build: the state owner panics on the
    /// request whose ID `LANGSPAN_TEST_PANIC_ON_REQUEST` names, so a test can
    /// see what a panic in a coordinator thread does (issue #329). A release
    /// build never reads the variable.
    #[cfg(debug_assertions)]
    #[allow(clippy::panic, reason = "the test-only switch exists to panic")]
    fn panic_for_test(request_id: &str) {
        if crate::text::test_setting::var("LANGSPAN_TEST_PANIC_ON_REQUEST").as_deref()
            == Ok(request_id)
        {
            panic!("LANGSPAN_TEST_PANIC_ON_REQUEST named request {request_id}");
        }
    }
    #[cfg(not(debug_assertions))]
    fn panic_for_test(_: &str) {}

    fn running_version() -> String {
        crate::text::test_setting::var("LANGSPAN_TEST_VERSION")
            .unwrap_or_else(|_| crate::install::binary_version::VERSION.into())
    }

    /// Opens, or creates, an owner-only file in the state directory for
    /// writing. Refused for its permissions, it names the file and what to
    /// do (issue #339); other refusals, such as a wrong owner, keep their own.
    fn open_private(path: &Path) -> Result<fs::File, crate::Error> {
        local::private_file(path, true).map_err(|e| match e.downcast_ref::<io::Error>() {
            Some(io)
                if matches!(
                    io.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
                ) =>
            {
                format!(
                    "cannot open {} for writing: {e}; make the state directory and its files writable by you, then start the coordinator again",
                    path.display()
                )
                .into()
            }
            _ => e,
        })
    }

    /// Why a read or write of the store failed, for the client: which store,
    /// SQLite's reason, and what to do (issue #339).
    pub(super) fn store_failed(state_dir: &Path, error: impl std::fmt::Display) -> String {
        format!(
            "the coordinator could not read or write its store in {}: {error}; free disk space or make the directory and its files writable, then retry (a write that failed was not recorded)",
            state_dir.display()
        )
    }

    pub async fn run(state_dir: PathBuf) -> Result<(), crate::Error> {
        let starting = std::time::Instant::now();
        let phase = |name: &str| {
            crate::text::log_line::log_json(&serde_json::json!({
                "level": "info", "event": "daemon_starting", "phase": name,
                "ms": starting.elapsed().as_millis() as u64,
            }));
        };
        crate::text::log_line::stamp_records(|| {
            let ms = crate::store::wall_now_ms();
            crate::time::clock::utc(ms).replace('Z', &format!(".{:03}Z", ms % 1000))
        });
        let directory = local::prepare_directory(&state_dir)
            .map_err(|e| format!("prepare state directory: {e}"))?;
        let anchor =
            StateAnchor::of(&directory).map_err(|e| format!("read the state directory: {e}"))?;
        let idle_limit = idle_limit();
        let activity = Activity::new();
        let is_landing = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let lock = open_private(&directory.join("daemon.lock"))?;
        crate::ipc::autostart::take_or_replace(&directory, &lock)?;
        super::endpoint::remove(&directory);
        let config =
            Config::read(&directory).map_err(|e| format!("read daemon configuration: {e}"))?;
        let asked_to_stop = stop_on_signal()?;
        allow_open_files();
        let earlier = || crate::store::earlier_format(&directory.join("state.sqlite3"));
        if let Some(to) = crate::fs::set_aside::set_aside_or_finish(&directory, earlier)
            .map_err(|e| format!("set the earlier coordination store aside: {e}"))?
        {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"info","event":"store_set_aside","to":to}),
            );
        }
        open_private(&directory.join("state.sqlite3"))?;
        let graph_path = directory.join("graph.sqlite3");
        open_private(&graph_path)?;
        for db in ["state.sqlite3", "graph.sqlite3"] {
            local::check_existing_file(&directory.join(format!("{db}-wal")))?;
            local::check_existing_file(&directory.join(format!("{db}-shm")))?;
        }
        let database = directory.join("state.sqlite3");
        let store = Store::open(&database).map_err(|e| format!("open coordination store: {e}"))?;
        phase("store_opened");
        let retention_days = config.retention_days;
        let generation = store.state().generation();
        let listener = super::endpoint::Listener::bind(&directory)?;
        stop_on_panic(directory.clone());
        let (sender, receiver) = mpsc::channel::<Job>();
        let workspace_reader = Reader::start(directory.clone(), sender.clone())?;
        let liveness_worker = LivenessWorker::start(
            sender.clone(),
            std::sync::Arc::new(crate::process::HostProcessTable),
        )?;
        let (scan_sender, scan_receiver) = mpsc::sync_channel(1);
        let (scan_result_sender, scan_results) = mpsc::sync_channel::<ScanResult>(1);
        scan_worker::start(directory.clone(), scan_receiver, scan_result_sender)?;
        let (index_sender, index_receiver) = mpsc::sync_channel::<IndexWork>(1);
        let index_ready = {
            let sender = sender.clone();
            let (index, index_ready) = open_index(&graph_path);
            phase("index_opened");
            std::thread::Builder::new()
                .name("langspan-indexer".into())
                .spawn(move || index_worker(index_receiver, sender, index, generation))?;
            index_ready
        };
        let owner_directory = directory.clone();
        let connected = Arc::new(());
        let clients = Arc::downgrade(&connected);
        let owner_activity = activity.clone();
        struct OwnerGuard {
            _lock: std::fs::File,
            _index_ready: super::index_worker::IndexSchemaReady,
        }
        let owner_guard = OwnerGuard {
            _lock: lock,
            _index_ready: index_ready,
        };
        let parts = owner::Parts {
            store,
            database: database.clone(),
            graph_path,
            directory: owner_directory,
            liveness_worker,
            workspace_reader,
            scan_sender,
            scan_results,
            index_sender,
            asked_to_stop,
            anchor,
            idle_limit,
            clients,
            activity: owner_activity,
            is_landing: is_landing.clone(),
            retention_days,
        };
        std::thread::Builder::new()
            .name("langspan-owner".into())
            .spawn(move || {
                let _owner_guard = owner_guard;
                let clock = crate::time::clock::HostClock;
                let mut owner = owner::Owner::start(parts, &clock);
                loop {
                    let job = match receiver.recv_timeout(owner.wait()) {
                        Ok(job) => Some(job),
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                    };
                    if let owner::Flow::Stop {
                        level,
                        reason,
                        detail,
                        code,
                    } = owner.step(&clock, job)
                    {
                        stop(level, reason, &detail, code);
                    }
                }
            })?;
        {
            let (sender, directory) = (sender.clone(), directory.clone());
            let every = Duration::from_millis(config.host_check_ms);
            start_line_workers(sender.clone(), directory.clone(), is_landing)?;
            std::thread::Builder::new()
                .name("langspan-hosts".into())
                .spawn(move || host_worker(sender, directory, generation, every))?;
        }
        let context = Context {
            sender,
            config,
            directory,
            activity,
        };
        super::upkeep::count_unreadable_receipts(database.clone())?;
        crate::text::log_line::log_json(
            &serde_json::json!({"level":"info","event":"daemon_ready","generation":generation,"ms":starting.elapsed().as_millis() as u64}),
        );
        accept_socket(listener, context, connected).await
    }

    /// Ask the single state owner, exactly as a socket client would.
    pub(super) fn ask(
        sender: &mpsc::Sender<Job>,
        request_id: String,
        command: Command,
    ) -> Option<Outcome> {
        ask_as(sender, None, request_id, command)
    }

    /// Ask the state owner to record what a worker learned during the
    /// registration `of`: refused if the workspace is no longer in it.
    pub(super) fn ask_as(
        sender: &mpsc::Sender<Job>,
        of: Option<Registration>,
        request_id: String,
        command: Command,
    ) -> Option<Outcome> {
        let (reply, receive) = oneshot::channel();
        sender
            .send(Job {
                request: Request::new(request_id, command),
                reply,
                of,
                completed: None,
                probed: None,
            })
            .ok()?;
        receive
            .blocking_recv()
            .ok()
            .map(|response| response.outcome)
    }

    /// The refusal of a worker's report about a registration the workspace
    /// has left: moved or switched to another root, or removed (and perhaps
    /// registered again). Nothing is handled or recorded; the worker's next
    /// pass, of the current registration, says what is true now.
    fn stale_report(state: &State, job: &Job) -> Option<Response> {
        let of = job.of.as_ref().filter(|of| !of.is_current(state))?;
        Some(error(
            job.request.request_id.clone(),
            state.generation(),
            ErrorCode::WorkspaceChanged,
            format!(
                "workspace {} was moved, switched or removed after this was observed in {}; nothing was recorded",
                of.workspace_id,
                of.root.display()
            ),
        ))
    }

    /// Why a request of another protocol version is refused.
    pub(super) fn unsupported_version(asked: u16) -> String {
        let what = if asked < PROTOCOL_VERSION {
            "This session started before LangSpan was updated. Restart the session."
        } else {
            "LangSpan was updated while this coordinator ran. Restart the daemon."
        };
        format!(
            "{what} (The request is of protocol version {asked}; this coordinator reads {PROTOCOL_VERSION}.)"
        )
    }

    pub(super) fn is_question(command: &Command) -> bool {
        use langspan_core::Route;
        match command.route() {
            Route::Read | Route::Index | Route::Internal => true,
            Route::Decide => false,
            Route::Store => matches!(
                command,
                Command::Events { .. } | Command::StatusRecords { .. }
            ),
        }
    }

    pub(super) fn too_busy(id: String, question: bool, why: &str) -> Response {
        let again = if question {
            "ask again".into()
        } else {
            format!("send it again with the same request ID, {id:?}")
        };
        let text = format!("{why}; {again}");
        error(id, 0, ErrorCode::CoordinationUnavailable, text)
    }
    pub(super) fn error(
        id: String,
        generation: u64,
        code: ErrorCode,
        message: impl Into<String>,
    ) -> Response {
        relayed(id, generation, code.into(), message.into())
    }

    /// A refusal whose code was written elsewhere: by the core, or in an
    /// outcome the store returned.
    pub(super) fn relayed(id: String, generation: u64, code: String, message: String) -> Response {
        Response {
            version: PROTOCOL_VERSION,
            request_id: id,
            replayed: false,
            generation,
            lease_valid: None,
            outcome: Outcome::Error { code, message },
        }
    }
    fn response(id: String, execution: Execution) -> Response {
        Response {
            version: PROTOCOL_VERSION,
            request_id: id,
            replayed: execution.replayed,
            generation: execution.generation,
            lease_valid: execution.lease_valid,
            outcome: execution.outcome,
        }
    }
    /// The time the core is told: see `crate::time::clock` for why it counts sleep.
    pub(super) fn now_ms() -> u64 {
        crate::time::clock::now_ms()
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Want {
        Whole,
        WholeIfOld,
        WholeInTurn,
        Files(Vec<String>),
    }

    fn of_edit(operation: &langspan_core::ToolIdentity, paths: &[String]) -> Want {
        if operation.tool == langspan_core::SHELL_TOOL || paths.is_empty() {
            Want::Whole
        } else {
            Want::Files(paths.to_vec())
        }
    }

    /// What a hook tells of an edit after the edit itself asks for no look.
    fn touched_workspaces(state: &State, command: &Command) -> (Vec<String>, Want) {
        let of_session = |id: &str| {
            let session = state.sessions().get(id);
            session.map(|session| session.workspace_id.clone())
        };
        let there = |id: &str| of_session(id).into_iter().collect();
        match command {
            Command::WorkspaceRegister { workspace_id, .. }
            | Command::WorkspaceMove { workspace_id, .. } => {
                (vec![workspace_id.clone()], Want::Whole)
            }
            Command::SessionRegister {
                session_id,
                workspace_id,
                ..
            } if langspan_core::live_sessions(state, workspace_id).contains(session_id) => {
                (Vec::new(), Want::WholeIfOld)
            }
            Command::SessionRegister { workspace_id, .. }
            | Command::GraphReferences { workspace_id, .. }
            | Command::GraphContext { workspace_id, .. } => {
                (vec![workspace_id.clone()], Want::WholeIfOld)
            }
            Command::AdmitTool {
                session_id,
                operation,
                paths,
                ..
            }
            | Command::ObserveTool {
                session_id,
                operation,
                paths,
                ..
            } => (there(session_id), of_edit(operation, paths)),
            Command::SessionPrompt { session_id, .. } => (there(session_id), Want::Whole),
            Command::SessionSeen { session_id }
            | Command::Brief {
                session_id,
                after_shell: true,
                ..
            } => (there(session_id), Want::WholeInTurn),
            Command::CheckCalls {
                session_id,
                renamed,
                ..
            } if !renamed.is_empty() => {
                let own = of_session(session_id).unwrap_or_default();
                let others = inflight_worktrees(state, &own).into_iter();
                (
                    others.map(|(other, _)| other.clone()).collect(),
                    Want::WholeIfOld,
                )
            }
            Command::Complete { lease_id, .. }
                if (state.leases().get(lease_id))
                    .and_then(|lease| lease.operation.as_ref())
                    .is_some_and(|operation| operation.tool != langspan_core::SHELL_TOOL) =>
            {
                (Vec::new(), Want::WholeIfOld)
            }
            Command::ObserveSource { origin, .. }
                if *origin != langspan_core::SourceOrigin::Read =>
            {
                (Vec::new(), Want::WholeIfOld)
            }
            Command::ObserveSessionLiveness { .. }
            | Command::CheckCalls { .. }
            | Command::Brief { .. }
            | Command::ConfirmMessageOutput { .. }
            | Command::RecordRefusal { .. }
            | Command::RecordWait { .. }
            | Command::ObserveToolBatch { .. } => (Vec::new(), Want::WholeIfOld),
            _ => {
                let acting = langspan_core::acting_session(command);
                (acting.map(there).unwrap_or_default(), Want::WholeIfOld)
            }
        }
    }

    /// In ID order and wrapping around. One whose root is missing, such as a
    /// removed worktree or one on an unmounted volume, is not scanned until
    /// it is back.
    pub(super) fn next_workspace(
        state: &State,
        live: &BTreeMap<&str, Vec<&str>>,
        after: Option<&str>,
    ) -> Option<(String, PathBuf)> {
        use std::ops::Bound::{Excluded, Unbounded};
        let later = after.into_iter().flat_map(|cursor| {
            state
                .workspaces()
                .range::<str, _>((Excluded(cursor), Unbounded))
        });
        later
            .chain(state.workspaces())
            .find(|(id, workspace)| {
                live.contains_key(id.as_str()) && Path::new(&workspace.root).is_dir()
            })
            .map(|(id, workspace)| (id.to_string(), PathBuf::from(&workspace.root)))
    }

    /// Whether a workspace's root is gone for good: missing while the
    /// directory that held it is there. A root under a missing directory,
    /// such as an unmounted volume, is only unavailable, and keeps its index.
    pub(super) fn retired(root: &Path) -> bool {
        !root.exists() && root.parent().is_some_and(Path::is_dir)
    }

    /// The workspaces whose source index is kept: every registered one
    /// whose root is not retired.
    fn indexed_workspaces(state: &State) -> Vec<String> {
        state
            .workspaces()
            .iter()
            .filter(|(_, workspace)| !retired(Path::new(&workspace.root)))
            .map(|(id, _)| id.as_str().to_owned())
            .collect()
    }
    /// An unchanged process observation younger than this is not recorded
    /// again, nor re-probed when a hook reports it.
    pub(super) const LIVENESS_COALESCE_MS: u64 = 15_000;
    fn current_response(store: &Store, id: String, mut execution: Execution) -> Response {
        if let Outcome::Admitted { .. } = &execution.outcome {
            let now = now_ms();
            execution.lease_valid =
                crate::store::lease_valid(store.state(), &execution.outcome, now);
        }
        response(id, execution)
    }
    /// An event page read again so that the links it is sent with
    /// `chained_events` fit the frame.
    fn chained_events(store: &Store, state_dir: &Path, command: &Command, outcome: &mut Outcome) {
        if let (Command::Events { after, limit }, Outcome::Events { .. }) = (command, &outcome) {
            let page = store.chained_events(*after, *limit);
            *outcome = page.unwrap_or_else(|e| Outcome::Error {
                code: ErrorCode::StorageError.into(),
                message: store_failed(state_dir, e),
            });
        }
    }
    fn handle(
        store: &mut Store,
        graph: Option<&crate::graph::Index>,
        state_dir: &Path,
        request: Request,
        inputs: Inputs,
    ) -> Response {
        let acting = langspan_core::acting_session(&request.command).map(str::to_owned);
        let response = answer(store, graph, state_dir, request, inputs);
        if let Some(session_id) = acting {
            super::seen::record(store, session_id, &response.outcome, now_ms());
        }
        response
    }

    fn answer(
        store: &mut Store,
        graph: Option<&crate::graph::Index>,
        state_dir: &Path,
        request: Request,
        inputs: Inputs,
    ) -> Response {
        let version = request.version;
        let chained = request.chained;
        let request_id = request.request_id;
        let command = request.command;
        if let Err((code, message)) = super::request_validation::validate(version, &request_id) {
            return relayed(request_id, store.state().generation(), code, message);
        }
        if let Inputs::Answer(response) = inputs {
            return *response;
        }
        match command.route() {
            Route::Internal => {
                return Response {
                    version: PROTOCOL_VERSION,
                    request_id,
                    replayed: false,
                    generation: store.state().generation(),
                    lease_valid: None,
                    outcome: Outcome::Version {
                        version: running_version(),
                        pid: std::process::id(),
                    },
                };
            }
            Route::Index => 'index: {
                let answer = match &command {
                    Command::CheckCalls { .. } => {
                        return checked_calls(store, graph, request_id, &command, inputs);
                    }
                    Command::GraphContext { .. } => graph_context(graph, store.state(), &command),
                    Command::GraphReferences { .. } => graph_query(graph, store.state(), &command)
                        .map_err(|message| (ErrorCode::IndexUnavailable, message)),
                    _ => break 'index,
                };
                return match answer {
                    Ok(outcome) => Response {
                        version: PROTOCOL_VERSION,
                        request_id,
                        replayed: false,
                        generation: store.state().generation(),
                        lease_valid: None,
                        outcome,
                    },
                    Err((code, message)) => {
                        error(request_id, store.state().generation(), code, message)
                    }
                };
            }
            Route::Decide | Route::Read | Route::Store => {}
        }
        match store.replay(&request_id, &command, now_ms()) {
            Ok(Some(execution)) => return current_response(store, request_id, execution),
            Ok(None) => {}
            Err(e) => {
                return error(
                    request_id,
                    store.state().generation(),
                    ErrorCode::StorageError,
                    store_failed(state_dir, e),
                );
            }
        }
        let mut repository = None;
        let mut prepared = if let Inputs::Prepared(command) = inputs {
            *command
        } else if let Inputs::Workspace(read) = inputs {
            repository = read.repository;
            match read.prepared {
                Ok(command) => command,
                Err((code, message)) => {
                    return error(request_id, store.state().generation(), code, message);
                }
            }
        } else if let Command::Brief { .. } = &command {
            prepare_brief(state_dir, store.state(), graph, &command)
        } else if matches!(
            &command,
            Command::Remember { .. } | Command::ObserveNoteAnchors { .. }
        ) {
            match super::index_queries::prepare_anchors(store.state(), graph, &command) {
                Ok(command) => command,
                Err((code, message)) => {
                    return error(request_id, store.state().generation(), code, message);
                }
            }
        } else {
            match prepare(store.state(), &command, inputs.standings()) {
                Ok(command) => command,
                Err(e) => {
                    return error(
                        request_id,
                        store.state().generation(),
                        ErrorCode::InvalidPath,
                        e.to_string(),
                    );
                }
            }
        };
        prepare_admit(store.state(), graph, &mut prepared);
        match store.execute(&request_id, &command, &prepared, now_ms()) {
            Ok(mut execution) => {
                if !execution.replayed
                    && matches!(execution.outcome, Outcome::Workspace { .. })
                    && let Some(observation) = repository
                {
                    super::repository::record(store, observation, now_ms());
                }
                if chained {
                    chained_events(store, state_dir, &command, &mut execution.outcome);
                }
                if let Outcome::Workspaces { workspaces, .. } = &mut execution.outcome {
                    for workspace in workspaces {
                        workspace.root_exists = Path::new(&workspace.root).is_dir();
                    }
                }
                current_response(store, request_id, execution)
            }
            Err(e) => error(
                request_id,
                store.state().generation(),
                ErrorCode::StorageError,
                store_failed(state_dir, e),
            ),
        }
    }

    mod owner;

    #[cfg(test)]
    #[path = "../../../tests/properties/core_scan.rs"]
    mod core_properties;
    #[cfg(test)]
    mod doctor_work_tests;
    #[cfg(test)]
    mod frame_tests;
    #[cfg(test)]
    mod hook_work_tests;
    #[cfg(test)]
    mod idle_tests;
    #[cfg(test)]
    mod liveness_tests;
    #[cfg(test)]
    mod look_tests;
    #[cfg(test)]
    mod owner_sim_tests;
    #[cfg(test)]
    mod prune_tests;
    #[cfg(test)]
    mod registration_tests;
    #[cfg(test)]
    mod retire_tests;

    #[cfg(test)]
    #[path = "../../../tests/properties/terminal/state_anchor.rs"]
    mod properties;

    #[cfg(test)]
    mod log_line_tests {
        #[test]
        fn a_stopping_record_reaches_stderr_in_one_write() {
            let mut out = crate::text::log_line::recorder::WriteRecorder::default();
            let detail = "the state owner's store refused a write: disk full; ".repeat(8);
            super::stopping(&mut out, "error", "store_failed", &detail);
            assert_eq!(
                out.single_line(),
                serde_json::json!({"level":"error","event":"daemon_stopping","reason":"store_failed","detail":detail})
            );
        }
    }
}

pub use connection::with_owner_confirmation;
pub use request_id::{coordinator_wire_id, internal_request_id};
pub use unix::run;

#[cfg(test)]
mod config_tests {
    #[test]
    fn settings_of_another_version_are_refused_naming_the_file_and_all_of_them() {
        let state = std::env::temp_dir().join(format!("ls-config-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        crate::fs::local::replace_private(
            &state,
            "config.json",
            br#"{"notify":true,"retention_days":9,"max_clients":4}"#,
        )
        .unwrap();
        let shown = state.join("config.json").display().to_string();
        assert_eq!(
            super::unix::Config::read(&state).unwrap_err().to_string(),
            format!(
                "{shown} has settings this version of LangSpan doesn't know; another version of LangSpan may have written them. Remove them from the file: `notify`, `max_clients`"
            )
        );
        std::fs::remove_dir_all(state).unwrap();
    }
}
