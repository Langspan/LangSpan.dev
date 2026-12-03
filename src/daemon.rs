//! Bounded local transport; one dedicated owner applies and persists all state.

pub use crate::registration::Registration;

mod connection;
mod endpoint;
mod example_lookup;
mod index_queries;
mod index_worker;
mod plan_query;
mod prepare;
mod refusals;
mod remote_worker;
mod report_worker;
mod repository;
mod request_id;
mod subscriptions;
mod symbol_message;
mod typed_mentions;
mod wake_worker;
mod websocket;
pub use websocket::tokens::{issue_token, revoke_token};

/// The state owner and its workers. (Named before the coordinator ran on
/// Windows too, where its endpoint is a named pipe: `endpoint`.)
mod unix {
    use super::Registration;
    use super::connection::{Context, MAX_HELD, accept_socket};
    use super::index_queries::{
        check_write, checked_calls, graph_blind_spots, graph_context, graph_inflight, graph_map,
        graph_path, graph_query, observe_elsewhere, outline_read, prepare_brief,
    };
    use super::index_worker::{
        IndexJob, Transfer, forward_transfer, index_worker, is_transfer, open_index,
    };
    use super::prepare::{prepare, prepare_move};
    use super::remote_worker::{host_worker, remote_worker};
    use super::report_worker::{forward_report, is_report, start_report_reader};
    use super::repository::{first_registration, observe_repository};
    use super::subscriptions::Hub;
    use crate::{
        auto_check, local, notify,
        protocol::{self, PROTOCOL_VERSION, Request, Response, reads_event},
        store::{Execution, Store},
    };
    use langspan_core::{Command, ErrorCode, Outcome, Route, State, validate_request_id};
    use serde::Deserialize;
    use std::{
        fs,
        io::{self, Read},
        path::{Path, PathBuf},
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };
    use tokio::sync::{Semaphore, oneshot};

    #[derive(Debug, Clone, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub(super) struct Config {
        pub(super) io_timeout_ms: u64,
        pub(super) request_timeout_ms: u64,
        max_clients: usize,
        /// How often each publishing workspace is fetched and, if due,
        /// published.
        remote_pass_ms: u64,
        /// How long a workspace's sessions must stop writing before its
        /// automatic check starts, so one burst of batches runs one check.
        auto_check_debounce_ms: u64,
        /// When set, the daemon compacts the event log once a day, keeping
        /// this many days (ADR 0025, J7). Unset: nothing is ever deleted.
        retention_days: Option<u32>,
        /// A failing automatic check that took at most this long is run once
        /// more on the same tree, to learn which tests flip; 0 turns it off.
        flaky_rerun_max_s: u64,
        /// Desktop notices (roadmap H3): off unless switched on.
        notify: bool,
        /// A sound with each notice: off unless switched on.
        notify_sound: bool,
        /// At most one notice of a kind this often.
        notify_kind_interval_ms: u64,
        /// At most this many notices in any hour.
        notify_hourly_limit: u32,
        /// A handoff not taken up this long gets a notice.
        notify_handoff_after_ms: u64,
        /// How often the agent hosts on this machine are checked for a
        /// LangSpan install (roadmap A7). The first check is at start.
        host_check_ms: u64,
        /// How far back a starting session's "recently in this repository"
        /// section looks (roadmap C3), within the current daemon run.
        recent_window_ms: u64,
        /// A whole read is outlined first (roadmap A11) only of a file of at
        /// least this many lines, or of at least `outline_min_bytes`.
        outline_min_lines: u64,
        outline_min_bytes: u64,
        /// Owner-grant commands are carried out only while this is on
        /// (issue #335, ADR 0039). Read again for each one, never at start.
        pub(super) owner_grants: bool,
        /// `langspan dispatch run` starts agents only while this is on
        /// (issue #883, ADR 0059). The dispatcher reads it before each pass.
        pub(super) dispatch: bool,
        /// The opt-in loopback WebSocket (issue #653): off unless set.
        websocket: Option<super::websocket::Settings>,
    }
    impl Default for Config {
        fn default() -> Self {
            Self {
                io_timeout_ms: 2000,
                request_timeout_ms: 5000,
                max_clients: 32,
                remote_pass_ms: 5000,
                auto_check_debounce_ms: 2000,
                retention_days: None,
                flaky_rerun_max_s: 30,
                notify: false,
                notify_sound: false,
                notify_kind_interval_ms: 300_000,
                notify_hourly_limit: 10,
                notify_handoff_after_ms: 600_000,
                host_check_ms: 3_600_000,
                recent_window_ms: langspan_core::RECENT_WINDOW_MS,
                outline_min_lines: OUTLINE_MIN_LINES,
                outline_min_bytes: OUTLINE_MIN_BYTES,
                owner_grants: false,
                dispatch: false,
                websocket: None,
            }
        }
    }
    impl Config {
        pub(super) fn read(directory: &Path) -> Result<Self, crate::Error> {
            let path = directory.join("config.json");
            let result = match local::private_file(&path, false) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    file.take(8193).read_to_end(&mut bytes)?;
                    if bytes.len() > 8192 {
                        return Err("config.json exceeds 8 KiB".into());
                    }
                    serde_json::from_slice(&bytes)?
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
                || !(1..=128).contains(&result.max_clients)
                || !(200..=600_000).contains(&result.remote_pass_ms)
                || !(50..=60_000).contains(&result.auto_check_debounce_ms)
                || result.flaky_rerun_max_s > 3600
                || !(1000..=86_400_000).contains(&result.notify_kind_interval_ms)
                || !(1..=60).contains(&result.notify_hourly_limit)
                || !(1000..=86_400_000).contains(&result.notify_handoff_after_ms)
                || !(100..=86_400_000).contains(&result.host_check_ms)
                || !(langspan_core::MIN_RECENT_WINDOW_MS..=langspan_core::MAX_RECENT_WINDOW_MS)
                    .contains(&result.recent_window_ms)
                || !(1..=1_000_000).contains(&result.outline_min_lines)
                || !(1..=langspan_graph::MAX_SOURCE_BYTES as u64)
                    .contains(&result.outline_min_bytes)
                || result.retention_days.is_some_and(|days| {
                    !(langspan_core::MIN_RETENTION_DAYS..=langspan_core::MAX_RETENTION_DAYS)
                        .contains(&days)
                })
            {
                return Err(
                    "config limits: io_timeout_ms/request_timeout_ms 100..5000, max_clients 1..128, remote_pass_ms 200..600000, auto_check_debounce_ms 50..60000, flaky_rerun_max_s 0..3600, notify_kind_interval_ms 1000..86400000, notify_hourly_limit 1..60, notify_handoff_after_ms 1000..86400000, host_check_ms 100..86400000, recent_window_ms 60000..86400000, outline_min_lines 1..1000000, outline_min_bytes 1..1048576, retention_days 7..3650"
                        .into(),
                );
            }
            // Fail closed: a WebSocket on another address never starts.
            if let Some(websocket) = &result.websocket {
                websocket.check()?;
            }
            Ok(result)
        }
        fn notice_settings(&self) -> notify::Settings {
            notify::Settings {
                on: self.notify,
                sound: self.notify_sound,
                kind_interval: Duration::from_millis(self.notify_kind_interval_ms),
                hourly_limit: self.notify_hourly_limit,
            }
        }
    }
    pub(super) struct Job {
        pub(super) request: Request,
        pub(super) reply: oneshot::Sender<Response>,
        /// A worker's report about one registration of a workspace: refused,
        /// unhandled, once the workspace is no longer in it.
        of: Option<Registration>,
    }
    impl Job {
        /// A client's request, answered on `reply`.
        pub(super) fn new(request: Request, reply: oneshot::Sender<Response>) -> Self {
            let of = None;
            Self { request, reply, of }
        }
    }

    /// How often the daemon compacts when `retention_days` is set.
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
                // Unreadable is not proof that it is gone: the next check
                // looks again.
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

    /// How long a debug-build daemon may go without a client before it
    /// exits, so a coordinator left by a test that was killed ends by itself
    /// (issue #239). Five minutes, or `LANGSPAN_TEST_IDLE_EXIT_MS` (at least
    /// 100 ms; `0` turns it off). Not a setting: a release build has no idle
    /// exit and never reads the variable.
    #[cfg(debug_assertions)]
    fn idle_limit() -> Option<Duration> {
        idle_limit_of(std::env::var("LANGSPAN_TEST_IDLE_EXIT_MS").ok().as_deref())
    }
    #[cfg(not(debug_assertions))]
    fn idle_limit() -> Option<Duration> {
        None
    }
    #[cfg(debug_assertions)]
    const DEBUG_IDLE_LIMIT: Duration = Duration::from_secs(300);
    /// A value that is not a number keeps the default.
    #[cfg(debug_assertions)]
    fn idle_limit_of(value: Option<&str>) -> Option<Duration> {
        match value.and_then(|text| text.trim().parse::<u64>().ok()) {
            None => Some(DEBUG_IDLE_LIMIT),
            Some(0) => None,
            Some(ms) => Some(Duration::from_millis(ms.max(100))),
        }
    }

    /// How often the writer starts a Git scan, and how long after a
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

    /// When a client last connected or finished, for the idle limit.
    #[derive(Clone)]
    pub(super) struct Activity(Arc<std::sync::Mutex<Instant>>);
    impl Activity {
        pub(super) fn new() -> Self {
            Self(Arc::new(std::sync::Mutex::new(Instant::now())))
        }
        pub(super) fn touch(&self) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        }
        fn idle_for(&self) -> Duration {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).elapsed()
        }
    }

    /// How long a stopping daemon waits for its running automatic checks to
    /// stop their commands.
    const CHECKS_STOP_WITHIN: Duration = Duration::from_secs(2);

    /// Logs why the daemon is stopping, stops any automatic check still
    /// running (its command's process group would otherwise outlive the
    /// daemon that enforces its time limit) and ends the process. Called by
    /// the state owner between requests, so no transaction of its own is
    /// open.
    fn stop(checks: &auto_check::Runs, level: &str, reason: &str, detail: &str, code: i32) -> ! {
        eprintln!(
            "{}",
            serde_json::json!({"level":level,"event":"daemon_stopping","reason":reason,"detail":detail})
        );
        end(checks, code)
    }

    /// Stops any automatic check still running, then ends the process.
    fn end(checks: &auto_check::Runs, code: i32) -> ! {
        if !checks.cancel_all(CHECKS_STOP_WITHIN) {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"auto_check_not_stopped","detail":format!("an automatic check was still running {} ms after it was canceled", CHECKS_STOP_WITHIN.as_millis())})
            );
        }
        std::process::exit(code)
    }

    /// The signal that asked the coordinator to stop, once one has.
    type AskedToStop = Arc<std::sync::OnceLock<&'static str>>;

    /// Catches SIGTERM (`uninstall`, a service manager), SIGINT and SIGHUP
    /// (a terminal) so the state owner stops through [`stop`], which ends
    /// any running automatic check: its command runs in its own process
    /// group, so the default action would leave it running (issue #292).
    /// Replaces an inherited ignored disposition too. Called before the
    /// socket exists, so no client learns this process's id while a signal
    /// would still end it at once.
    #[cfg(unix)]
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

    /// On Windows, catches Ctrl+C and Ctrl+Break, and the console closing,
    /// the counterparts of SIGINT and SIGHUP, so the state owner stops
    /// through [`stop`] and ends any running automatic check's job.
    #[cfg(windows)]
    fn stop_on_signal() -> Result<AskedToStop, crate::Error> {
        use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close};
        let listen = |name: &str, e: io::Error| format!("listen for {name} to stop cleanly: {e}");
        let mut c = ctrl_c().map_err(|e| listen("Ctrl+C", e))?;
        let mut stop_break = ctrl_break().map_err(|e| listen("Ctrl+Break", e))?;
        let mut close = ctrl_close().map_err(|e| listen("the console closing", e))?;
        let asked = AskedToStop::default();
        let set = asked.clone();
        tokio::spawn(async move {
            let name = tokio::select! {
                _ = c.recv() => "CTRL_C",
                _ = stop_break.recv() => "CTRL_BREAK",
                _ = close.recv() => "CTRL_CLOSE",
            };
            let _ = set.set(name);
        });
        Ok(asked)
    }

    /// Makes a panic on any of the coordinator's threads end the process
    /// with status 1 (issue #329). Unwinding would end only that thread and
    /// leave the socket accepting requests nobody answers; a failed exit
    /// lets a login service start the coordinator again, and a removed
    /// socket lets a hook start one. Writes one structured line in place of
    /// the default message. Only `langspan daemon` installs it: the hooks
    /// keep their own panic fallback (`main.rs`).
    fn stop_on_panic(directory: PathBuf, checks: auto_check::Runs) {
        std::panic::set_hook(Box::new(move |info| {
            super::endpoint::remove(&directory);
            let thread = std::thread::current();
            let detail = format!(
                "{} at {}",
                info.payload_as_str().unwrap_or("a panic with no message"),
                info.location()
                    .map_or_else(|| "an unknown location".to_owned(), ToString::to_string)
            );
            eprintln!(
                "{}",
                serde_json::json!({"level":"error","event":"daemon_stopping","reason":"panic","thread":thread.name().unwrap_or("unnamed"),"detail":detail})
            );
            end(&checks, 1)
        }));
    }

    /// `LANGSPAN_TEST_COMPACT_PAUSE_MS`, at most 10 s: how long a compaction
    /// holds its transaction open before committing, so that a test can
    /// kill the daemon mid-compaction. Unset in normal use.
    fn compaction_pause() -> Option<Duration> {
        std::env::var("LANGSPAN_TEST_COMPACT_PAUSE_MS")
            .ok()?
            .parse::<u64>()
            .ok()
            .map(|ms| Duration::from_millis(ms.min(10_000)))
    }

    /// For tests only, in a debug build: the state owner panics on the
    /// request whose ID `LANGSPAN_TEST_PANIC_ON_REQUEST` names, so a test can
    /// see what a panic in a coordinator thread does (issue #329). A release
    /// build never reads the variable.
    #[cfg(debug_assertions)]
    #[allow(clippy::panic, reason = "the test-only switch exists to panic")]
    fn panic_for_test(request_id: &str) {
        if std::env::var("LANGSPAN_TEST_PANIC_ON_REQUEST").as_deref() == Ok(request_id) {
            panic!("LANGSPAN_TEST_PANIC_ON_REQUEST named request {request_id}");
        }
    }
    #[cfg(not(debug_assertions))]
    fn panic_for_test(_: &str) {}

    /// The daily compaction. Its outcome is a log line; a failure leaves the
    /// log as it was and is tried again the next day.
    fn compact_daily(store: &mut Store, days: u32) {
        let line = match store.compact(days, true) {
            Ok(Outcome::Compaction { report }) => {
                if report.events == 0 && report.receipts == 0 {
                    return;
                }
                serde_json::json!({"level":"info","event":"compacted","report":report})
            }
            Ok(Outcome::Error { code, message }) => {
                serde_json::json!({"level":"error","event":"compaction_failed","code":code,"detail":message})
            }
            Ok(_) => return,
            Err(error) => {
                serde_json::json!({"level":"error","event":"compaction_failed","detail":error.to_string()})
            }
        };
        eprintln!("{line}");
    }

    /// A scan of the registration the workspace had when it was asked for.
    struct ScanResult {
        of: Registration,
        snapshot: Result<crate::observer::Snapshot, String>,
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
        let _ = STARTED_MS.set(now_ms());
        let directory = local::prepare_directory(&state_dir)
            .map_err(|e| format!("prepare state directory: {e}"))?;
        let anchor =
            StateAnchor::of(&directory).map_err(|e| format!("read the state directory: {e}"))?;
        let idle_limit = idle_limit();
        let activity = Activity::new();
        let lock = open_private(&directory.join("daemon.lock"))?;
        lock.try_lock()
            .map_err(|error| format!("another daemon may own this state directory: {error}"))?;
        let config =
            Config::read(&directory).map_err(|e| format!("read daemon configuration: {e}"))?;
        let _ = RECENT_WINDOW_MS.set(config.recent_window_ms);
        let _ = OUTLINE_MIN.set((config.outline_min_lines, config.outline_min_bytes));
        let asked_to_stop = stop_on_signal()?;
        open_private(&directory.join("state.sqlite3"))?;
        let graph_path = directory.join("graph.sqlite3");
        open_private(&graph_path)?;
        for db in ["state.sqlite3", "graph.sqlite3"] {
            local::check_existing_file(&directory.join(format!("{db}-wal")))?;
            local::check_existing_file(&directory.join(format!("{db}-shm")))?;
        }
        let mut store = Store::open(&directory.join("state.sqlite3"))
            .map_err(|e| format!("open coordination store: {e}"))?;
        store.set_compaction_pause(compaction_pause());
        let retention_days = config.retention_days;
        let generation = store.state().generation();
        let listener = super::endpoint::Listener::bind(&directory)?;
        let check_runs = auto_check::Runs::default();
        stop_on_panic(directory.clone(), check_runs.clone());
        let (sender, receiver) = mpsc::sync_channel::<Job>(config.max_clients);
        let (scan_sender, scan_receiver) = mpsc::sync_channel::<Registration>(1);
        let (scan_result_sender, scan_results) = mpsc::sync_channel::<ScanResult>(1);
        std::thread::Builder::new()
            .name("langspan-git-reader".into())
            .spawn(move || {
                while let Ok(of) = scan_receiver.recv() {
                    // Hook reports keep arriving while this thread reads the
                    // checkout: the core compares them with this time.
                    let from = now_ms();
                    let snapshot =
                        crate::observer::scan(&of.root, Instant::now() + Duration::from_secs(2))
                            .map(|mut snapshot| {
                                snapshot.scanned_from_ms = Some(from);
                                snapshot
                            });
                    if scan_result_sender
                        .send(ScanResult { of, snapshot })
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        // After the owner's store, whose tables they read.
        let report_sender = start_report_reader(&directory)?;
        let hub = Hub::start(&directory)?;
        let (index_sender, index_receiver) = mpsc::sync_channel::<IndexJob>(1);
        let (transfer_sender, transfer_receiver) = mpsc::sync_channel::<Transfer>(1);
        {
            let sender = sender.clone();
            // Opened here, before the owner thread answers anything, so no
            // request's reader finds the file without its tables.
            let index = open_index(&graph_path);
            std::thread::Builder::new()
                .name("langspan-indexer".into())
                .spawn(move || {
                    index_worker(index_receiver, transfer_receiver, sender, index, generation)
                })?;
        }
        let (check_sender, check_receiver) = mpsc::sync_channel::<auto_check::Message>(256);
        let write_counts = auto_check::WriteCounts::default();
        {
            let sender = sender.clone();
            let check_sender = check_sender.clone();
            let write_counts = write_counts.clone();
            let check_runs = check_runs.clone();
            #[cfg(debug_assertions)]
            let fixture_clock = (std::env::var_os("LANGSPAN_TEST_AUTO_CHECK_CLOCK").as_deref()
                == Some(std::ffi::OsStr::new("1")))
            .then(|| state_dir.join("debounce-clock"));
            let timing = auto_check::Timing {
                debounce: Duration::from_millis(config.auto_check_debounce_ms),
                rerun_max: Duration::from_secs(config.flaky_rerun_max_s),
            };
            std::thread::Builder::new()
                .name("langspan-auto-checks".into())
                .spawn(move || {
                    auto_check::worker(
                        check_sender,
                        check_receiver,
                        timing,
                        #[cfg(debug_assertions)]
                        fixture_clock,
                        write_counts,
                        check_runs,
                        |of: Option<&Registration>, id, command| {
                            ask_as(&sender, of.cloned(), id, command)
                        },
                    )
                })?;
        }
        let mut wakes =
            super::wake_worker::start(sender.clone(), directory.clone(), check_runs.clone())?;
        let (notice_sender, notice_receiver) = mpsc::sync_channel::<notify::Notice>(notify::QUEUE);
        {
            // Read again for each notice, so `langspan notify on|off` needs
            // no restart.
            let directory = directory.clone();
            std::thread::Builder::new()
                .name("langspan-notices".into())
                .spawn(move || {
                    notify::worker(notice_receiver, || {
                        Config::read(&directory)
                            .map(|config| config.notice_settings())
                            .map_err(|error| error.to_string())
                    })
                })?;
        }
        let handoff_after = Duration::from_millis(config.notify_handoff_after_ms);
        store.tap(notify::relevant);
        let slots = Arc::new(Semaphore::new(config.max_clients));
        // A write check reads the line journal under the state directory.
        let owner_directory = directory.clone();
        let held = Arc::new(Semaphore::new(MAX_HELD));
        let (owner_slots, owner_held) = (slots.clone(), held.clone());
        let (owner_activity, owner_hub) = (activity.clone(), hub.clone());
        let max_clients = config.max_clients;
        std::thread::Builder::new()
            .name("langspan-owner".into())
            .spawn(move || {
                // Holding the file handle keeps ownership for exactly the writer's lifetime.
                let _lock = lock;
                let mut handoffs = notify::Handoffs::default();
                super::wake_worker::record_interrupted(&mut store);
                // Never waits: a notice that finds the queue full is dropped.
                let raise = |notice: notify::Notice| {
                    let kind = notice.kind.name();
                    if notice_sender.try_send(notice).is_err() {
                        eprintln!("{}", serde_json::json!({"level":"info","event":"notice_dropped","kind":kind,"reason":"queue_full"}));
                    }
                };
                let mut scan_pending = false;
                let mut graph_reader: Option<crate::graph::Index> = None;
                let (scan_every, urgent_after) =
                    scan_timing_of(std::env::var("LANGSPAN_TEST_SCAN_EVERY_MS").ok().as_deref());
                let mut next_scan = Instant::now();
                let mut next_liveness = Instant::now();
                let mut previous_workspace: Option<String> = None;
                let mut previous_session: Option<String> = None;
                let mut scan_errors = std::collections::BTreeMap::<String, String>::new();
                let mut last_maintenance_error: Option<String> = None;
                let mut urgent = std::collections::VecDeque::<String>::new();
                let mut last_scanned = std::collections::HashMap::<String, Instant>::new();
                // The first compaction runs as the writer starts, then one a
                // day.
                let mut next_compaction = Instant::now();
                let mut next_watch = Instant::now() + WATCH_EVERY;
                let mut refusals = langspan_core::Refusals::default();
                loop {
                    match receiver.recv_timeout(store.maintenance_wait(Duration::from_millis(100))) {
                        Ok(job) => {
                            panic_for_test(&job.request.request_id);
                            if graph_reader.is_none() {
                                graph_reader = crate::graph::Index::open_reader(&graph_path).ok();
                            }
                            if let Some(refused) = stale_report(store.state(), &job) {
                                let _ = job.reply.send(refused);
                            } else if is_transfer(&job.request.command) {
                                forward_transfer(store.state(), &transfer_sender, job);
                            } else if is_report(&job.request.command) {
                                forward_report(&store, &report_sender, job);
                            } else {
                            let touched = touched_workspace(store.state(), &job.request.command);
                            let check_before = auto_check_of(store.state(), &job.request.command);
                            let boundary = boundary_session(&job.request.command);
                            let registration = super::refusals::registration(&job.request.command);
                            let mut response = handle(&mut store, graph_reader.as_ref(), &owner_directory, job.request);
                            super::refusals::note(&mut refusals, registration, store.state(), &mut response, now_ms());
                            let messages = [
                                auto_check_message(store.state(), graph_reader.as_ref(), check_before, boundary, &response),
                                interface_message(store.state(), graph_reader.as_ref(), &response),
                            ];
                            for message in messages.into_iter().flatten() {
                                // Never waits: a full queue loses this one
                                // trigger, and the session's next one counts.
                                if let Err(error) = check_sender.try_send(message) {
                                    eprintln!("{}", serde_json::json!({"level":"warn","event":"auto_check_unavailable","detail":error.to_string()}));
                                }
                            }
                            // A workspace where a session just acted is scanned ahead of the rest.
                            if let Some(id) = touched
                                && !urgent.contains(&id)
                                && urgent.len() < 64
                            {
                                urgent.push_back(id);
                            }
                            owner_hub.1.answer(store.state(), response, job.reply); // Retry recovers a committed but dropped reply.
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    let now = now_ms();
                    match store.maintain(now) {
                        Ok(()) => { last_maintenance_error = None; }
                        Err(error) => {
                            let message = error.to_string();
                            if last_maintenance_error.as_ref() != Some(&message) {
                                eprintln!("{}", serde_json::json!({"level":"error","event":"maintenance_failed","detail":message}));
                                last_maintenance_error = Some(message);
                            }
                        }
                    }
                    if let Ok(ScanResult {of, snapshot}) = scan_results.try_recv() {
                        scan_pending = false;
                        let workspace_id = of.workspace_id.clone();
                        // The same registration: a scan of another root, or
                        // of the workspace's earlier lifetime, is not
                        // recorded for this one.
                        let recorded = if of.is_current(store.state()) {
                            snapshot.and_then(|snapshot| {
                                store.record_scan(&workspace_id, &snapshot, now).map_err(|e| e.to_string())?;
                                // Hand the scan to the indexer. If it is busy the
                                // next scan carries the same information.
                                let _ = index_sender.try_send(IndexJob {
                                    of,
                                    scan: crate::graph::ScanView::of(&snapshot),
                                    live: indexed_workspaces(store.state()),
                                });
                                Ok(crate::store::bound_scan_coverage(
                                    &workspace_id,
                                    snapshot.coverage,
                                ))
                            })
                        } else { Err("workspace changed before the observation could be recorded".into()) };
                        // The outcome of every attempt is state, not only a log
                        // line: a failed scan means what LangSpan shows for this
                        // workspace is as of the last one that completed.
                        if store.state().workspaces().contains_key(&workspace_id) {
                            let command = Command::ObserveScan {
                                workspace_id: workspace_id.clone(),
                                failure: recorded.as_ref().err().cloned(),
                                coverage: recorded.as_ref().ok().cloned(),
                            };
                            let id = super::internal_request_id(
                                "scan-outcome",
                                store.state().generation(),
                                now,
                            );
                            let failure = match store.execute(&id, &command, &command, now) {
                                Ok(Execution {
                                    outcome: Outcome::Error { code, message },
                                    ..
                                }) => Some(format!("{code}: {message}")),
                                Ok(_) => None,
                                Err(error) => Some(error.to_string()),
                            };
                            if let Some(detail) = failure {
                                eprintln!("{}", serde_json::json!({"level":"warn","event":"scan_outcome_not_recorded","workspace_id":workspace_id,"detail":detail}));
                            }
                            observe_elsewhere(&mut store, graph_reader.as_ref(), &workspace_id, now);
                        }
                        match recorded {
                            Ok(_) => {
                                if scan_errors.remove(&workspace_id).is_some() {
                                    eprintln!("{}", serde_json::json!({"level":"info","event":"git_observation_recovered","workspace_id":workspace_id}));
                                }
                            }
                            Err(detail) => {
                                if scan_errors.get(&workspace_id) != Some(&detail) {
                                    eprintln!("{}", serde_json::json!({"level":"warn","event":"git_observation_incomplete","workspace_id":workspace_id,"detail":detail}));
                                    scan_errors.insert(workspace_id, detail);
                                }
                            }
                        }
                    }
                    if let Some(days) = retention_days
                        && store.compaction_due(next_compaction)
                    {
                        next_compaction = Instant::now() + COMPACTION_EVERY;
                        compact_daily(&mut store, days);
                    }
                    if Instant::now() >= next_liveness {
                        observe_processes(&mut store, &mut previous_session, now);
                        wakes.tick(store.state());
                        for notice in handoffs.due(store.state(), Instant::now(), handoff_after) {
                            raise(notice);
                        }
                        next_liveness = Instant::now() + Duration::from_secs(1);
                    }
                    // Between requests, so nothing this thread writes is cut
                    // short (issue #239).
                    if let Some(signal) = asked_to_stop.get() {
                        stop(&check_runs, "info", "signal", &format!("received {signal}"), 0);
                    }
                    if Instant::now() >= next_watch {
                        next_watch = Instant::now() + WATCH_EVERY;
                        if let Some((reason, detail)) = anchor.lost() {
                            stop(&check_runs, "warn", reason, &detail, 1);
                        }
                        // A running automatic check is activity too: its
                        // result is still to be recorded. So is a held
                        // connection: its client is still there.
                        if let Some(limit) = idle_limit
                            && owner_slots.available_permits() == max_clients
                            && owner_held.available_permits() == MAX_HELD
                            && !check_runs.any()
                            && owner_activity.idle_for() >= limit
                        {
                            stop(&check_runs, "info", "idle", &format!("no client for {} ms", limit.as_millis()), 0);
                        }
                    }
                    // Facts already committed, whoever asked for them.
                    owner_hub.committed();
                    let tapped = store.take_tapped();
                    for notice in notify::notices_for(store.state(), &tapped) {
                        raise(notice);
                    }
                    let due = |id: &String| last_scanned.get(id).is_none_or(|at| at.elapsed() >= urgent_after);
                    if scan_due(Instant::now(), next_scan, scan_pending, urgent.iter().any(due)) {
                        let workspace = std::iter::from_fn(|| urgent.iter().position(due).and_then(|at| urgent.remove(at)))
                            .find_map(|id| Registration::of(store.state(), &id))
                            .or_else(|| {
                                let next = next_workspace(store.state(), previous_workspace.as_deref())
                                    .and_then(|(id, _)| Registration::of(store.state(), &id));
                                if let Some(of) = &next {
                                    previous_workspace = Some(of.workspace_id.clone());
                                }
                                next
                            });
                        if let Some(of) = workspace {
                            urgent.retain(|id| *id != of.workspace_id);
                            last_scanned.insert(of.workspace_id.clone(), Instant::now());
                            match scan_sender.try_send(of) {
                                Ok(()) => { scan_pending = true; }
                                Err(error) => eprintln!("{}", serde_json::json!({"level":"error","event":"git_worker_unavailable","detail":error.to_string()})),
                            }
                        }
                        next_scan = Instant::now() + scan_every;
                    }
                    // What the automatic-check worker marks a run with. Only
                    // ever behind the state, so a stale mark refuses a
                    // comparison and never allows one.
                    let counts = store.state().writes();
                    let mut published = write_counts.lock().unwrap_or_else(|e| e.into_inner());
                    if *published != *counts {
                        published.clone_from(counts);
                    }
                }
            })?;
        {
            let sender = sender.clone();
            let directory = directory.clone();
            let pass = config.remote_pass_ms;
            std::thread::Builder::new()
                .name("langspan-remote".into())
                .spawn(move || {
                    remote_worker(sender, directory, generation, Duration::from_millis(pass))
                })?;
        }
        {
            let sender = sender.clone();
            let directory = directory.clone();
            let every = Duration::from_millis(config.host_check_ms);
            std::thread::Builder::new()
                .name("langspan-hosts".into())
                .spawn(move || host_worker(sender, directory, generation, every))?;
        }
        let websocket = config.websocket.clone();
        let context = Context::new(sender, config, directory, hub, (slots, held), activity);
        // Bound before `daemon_ready`, so a refused address stops the start.
        super::websocket::start(websocket, &context).await?;
        eprintln!(
            "{}",
            serde_json::json!({"level":"info","event":"daemon_ready","generation":generation})
        );
        accept_socket(listener, context).await
    }

    /// Ask the single state owner, exactly as a socket client would.
    pub(super) fn ask(
        sender: &mpsc::SyncSender<Job>,
        request_id: String,
        command: Command,
    ) -> Option<Outcome> {
        ask_as(sender, None, request_id, command)
    }

    /// Ask the state owner to record what a worker learned during the
    /// registration `of`: refused if the workspace is no longer in it.
    pub(super) fn ask_as(
        sender: &mpsc::SyncSender<Job>,
        of: Option<Registration>,
        request_id: String,
        command: Command,
    ) -> Option<Outcome> {
        let (reply, receive) = oneshot::channel();
        sender
            .try_send(Job {
                request: Request::new(request_id, command),
                reply,
                of,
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
    pub(super) fn unsupported_version() -> String {
        format!(
            "expected protocol version {} to {PROTOCOL_VERSION}; restart the daemon after upgrading LangSpan",
            protocol::OLDEST_PROTOCOL_VERSION
        )
    }

    pub(super) fn error(
        id: String,
        generation: u64,
        // `impl Into<String>` only until the report worker's three string
        // codes take `ErrorCode` too (#367, second slice).
        code: impl Into<String>,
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
    /// The time the core is told: see `crate::clock` for why it counts sleep.
    pub(super) fn now_ms() -> u64 {
        crate::clock::now_ms()
    }
    /// When this daemon started, on the same clock, for the uptime shown.
    static STARTED_MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    /// The configured `recent_window_ms`, set once at start.
    pub(super) static RECENT_WINDOW_MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    /// `outline_min_lines` and `outline_min_bytes`, set once at start.
    pub(super) static OUTLINE_MIN: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    /// The defaults of `outline_min_lines` and `outline_min_bytes`.
    pub(super) const OUTLINE_MIN_LINES: u64 = 1500;
    pub(super) const OUTLINE_MIN_BYTES: u64 = 64 * 1024;

    /// The workspace a request is about, when it is one where a session is
    /// acting: a registration, an edit, a prompt.
    fn touched_workspace(state: &State, command: &Command) -> Option<String> {
        match command {
            Command::WorkspaceRegister { workspace_id, .. }
            | Command::WorkspaceMove { workspace_id, .. } => Some(workspace_id.clone()),
            Command::AdmitTool { session_id, .. }
            | Command::ObserveTool { session_id, .. }
            | Command::SessionPrompt { session_id, .. } => state
                .sessions()
                .get(session_id)
                .map(|session| session.workspace_id.clone()),
            _ => None,
        }
    }

    /// A workspace's automatic check and root before a request that can
    /// change either.
    type CheckBefore = (String, Option<langspan_core::AutoCheck>, Option<String>);

    /// For a request that turns a workspace's automatic check on or off, or
    /// moves, switches or removes the workspace: that workspace with its
    /// check and root before the request.
    fn auto_check_of(state: &State, command: &Command) -> Option<CheckBefore> {
        match command {
            Command::AutoCheckEnable { workspace_id, .. }
            | Command::AutoCheckDisable { workspace_id }
            | Command::WorkspaceMove { workspace_id, .. }
            | Command::WorkspaceRemove { workspace_id, .. } => Some((
                workspace_id.clone(),
                state.auto_checks().get(workspace_id).cloned(),
                state
                    .workspaces()
                    .get(workspace_id)
                    .map(|workspace| workspace.root.clone()),
            )),
            _ => None,
        }
    }

    /// The session of a tool batch or a stop: where a check may start.
    fn boundary_session(command: &Command) -> Option<String> {
        match command {
            Command::ObserveToolBatch { session_id, .. }
            | Command::SessionStop { session_id, .. } => Some(session_id.clone()),
            _ => None,
        }
    }

    /// What the automatic-check worker is told after a request: a session
    /// that wrote reached a batch or stop in a workspace with a check on, or
    /// the owner changed the check or the workspace's root. What waits or
    /// runs for the old check or in the old root is stopped; the setting
    /// itself applies to the next writes. A replayed request tells it
    /// nothing.
    fn auto_check_message(
        state: &State,
        graph: Option<&crate::graph::Index>,
        check_before: Option<CheckBefore>,
        boundary: Option<String>,
        response: &Response,
    ) -> Option<auto_check::Message> {
        if response.replayed {
            return None;
        }
        if let Some((workspace_id, before, root_before)) = check_before {
            let root = state
                .workspaces()
                .get(&workspace_id)
                .map(|workspace| &workspace.root);
            return (state.auto_checks().get(&workspace_id) != before.as_ref()
                || root != root_before.as_ref())
            .then_some(auto_check::Message::Off { workspace_id });
        }
        let session_id = boundary?;
        let wrote = matches!(
            response.outcome,
            Outcome::ToolBatchObserved { wrote: true, .. }
                | Outcome::SessionStopped { wrote: true, .. }
        );
        let workspace_id = &state.sessions().get(&session_id)?.workspace_id;
        let check = state.auto_checks().get(workspace_id).filter(|_| wrote)?;
        let of = Registration::of(state, workspace_id)?;
        // Read only for a check with a wider command: one bounded query of
        // the index's own file.
        let index_scanned = check.on_interface_change.is_some()
            && index_coverage(graph, &of).is_some_and(|coverage| coverage.scanned);
        Some(auto_check::Message::Wrote {
            check: check.clone(),
            of,
            session_id,
            index_scanned,
        })
    }

    fn index_coverage(
        graph: Option<&crate::graph::Index>,
        of: &Registration,
    ) -> Option<langspan_core::GraphCoverage> {
        graph?
            .with_coverage(of, |_| Ok(()))
            .ok()
            .map(|((), coverage)| coverage)
    }

    /// An interface notice the index just reported, for the automatic-check
    /// worker when the workspace's check has a wider command and a session's
    /// writes changed an export that other files mention. A replayed report
    /// tells it nothing.
    fn interface_message(
        state: &State,
        graph: Option<&crate::graph::Index>,
        response: &Response,
    ) -> Option<auto_check::Message> {
        let Outcome::InterfaceObserved { notice } = &response.outcome else {
            return None;
        };
        if response.replayed || notice.dependents.is_empty() {
            return None;
        }
        state
            .auto_checks()
            .get(&notice.workspace_id)?
            .on_interface_change
            .as_ref()?;
        let by_session = notice.by_session.clone()?;
        if state.sessions().get(&by_session)?.workspace_id != notice.workspace_id {
            return None;
        }
        let of = Registration::of(state, &notice.workspace_id)?;
        Some(auto_check::Message::Interface {
            workspace_id: notice.workspace_id.clone(),
            change: auto_check::Pending {
                notice_id: notice.notice_id.clone(),
                path: notice.path.clone(),
                changes: notice.changes.clone(),
                dependents: notice.dependents.clone(),
                by_session,
                blind_files: index_coverage(graph, &of)
                    .map_or(0, |coverage| coverage.blind_in_scope),
            },
        })
    }

    /// The next workspace after `after`, in ID order and wrapping around,
    /// whose root is a directory now. One whose root is missing, such as a
    /// removed worktree or one on an unmounted volume, is not scanned until
    /// it is back.
    pub(super) fn next_workspace(state: &State, after: Option<&str>) -> Option<(String, PathBuf)> {
        use std::ops::Bound::{Excluded, Unbounded};
        let later = after.into_iter().flat_map(|cursor| {
            state
                .workspaces()
                .range::<str, _>((Excluded(cursor), Unbounded))
        });
        later
            .chain(state.workspaces())
            .find(|(_, workspace)| Path::new(&workspace.root).is_dir())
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
    fn observe_processes(store: &mut Store, after: &mut Option<String>, now: u64) {
        use std::ops::Bound::{Excluded, Unbounded};
        let mut observations: Vec<_> = if let Some(cursor) = after.as_ref() {
            store
                .state()
                .session_liveness()
                .range((Excluded(cursor.clone()), Unbounded))
                .take(64)
                .map(|(_, value)| value.clone())
                .collect()
        } else {
            Vec::new()
        };
        if observations.is_empty() {
            observations = store
                .state()
                .session_liveness()
                .values()
                .take(64)
                .cloned()
                .collect();
        }
        // One probe for the whole page: on macOS a single process listing.
        let processes: Vec<_> = observations
            .iter()
            .map(|prior| prior.process.clone())
            .collect();
        let statuses = crate::process::probe_all(&processes);
        for (prior, status) in observations.into_iter().zip(statuses) {
            *after = Some(prior.session_id.clone());
            let same = prior.generation == store.state().generation() && prior.status == status;
            // Dead incarnations remain dead. Other unchanged samples are
            // coalesced, while every transition is recorded at the next poll.
            if same
                && (status == langspan_core::LivenessStatus::Exited
                    || now.saturating_sub(prior.observed_at_ms) < LIVENESS_COALESCE_MS)
            {
                continue;
            }
            let command = Command::ObserveSessionLiveness {
                session_id: prior.session_id,
                process: prior.process,
                status,
            };
            let id = super::internal_request_id("liveness", store.state().generation(), now);
            let failure = match store.execute(&id, &command, &command, now) {
                Ok(Execution {
                    outcome: Outcome::Error { code, message },
                    ..
                }) => Some(format!("{code}: {message}")),
                Ok(_) => None,
                Err(error) => Some(error.to_string()),
            };
            if let Some(detail) = failure {
                eprintln!(
                    "{}",
                    serde_json::json!({"level":"warn","event":"process_observation_failed","detail":detail})
                );
            }
        }
    }
    fn current_response(store: &Store, id: String, mut execution: Execution) -> Response {
        if let Outcome::Admitted { lease } = &execution.outcome {
            let now = now_ms();
            execution.lease_valid = Some(store.state().leases().get(&lease.lease_id).is_some_and(
                |current| {
                    current.status == langspan_core::LeaseStatus::Active
                        && current.generation == store.state().generation()
                        && current.expires_at_ms > now
                },
            ));
        }
        response(id, execution)
    }
    /// An event page read again for its client: the types it cannot read must not fill it
    /// (issue #259), nor the links it is sent with `chained_events` overflow the frame.
    fn events_for_client(
        store: &Store,
        state_dir: &Path,
        granted: protocol::Capabilities,
        command: &Command,
        outcome: &mut Outcome,
    ) {
        if granted == protocol::Capabilities::OWN || !matches!(outcome, Outcome::Events { .. }) {
            return;
        }
        if let Command::Events { after, limit } = command {
            let chained = granted.has("chained_events");
            let page = store.event_page(*after, *limit, |e| reads_event(granted, e), chained);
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
    ) -> Response {
        let reads_blind = reads_blind_in_scope(&request.command);
        let acting = langspan_core::acting_session(&request.command).map(str::to_owned);
        let registered = first_registration(store.state(), &request.command);
        let mut response = answer(store, graph, state_dir, request);
        observe_repository(store, registered, now_ms());
        // Refused or retried, the request still shows the session's hook ran.
        if let Some(session_id) = acting {
            record_seen(store, session_id);
        }
        if !reads_blind {
            for coverage in coverages(&mut response.outcome) {
                coverage.blind_in_scope = 0;
                coverage.scan_running = false;
            }
        }
        response
    }

    /// After a request a session made at work, note that its hook ran: at
    /// most once per `SESSION_SEEN_INTERVAL_MS`, so a burst writes one event.
    /// A failure is logged; the request's own answer stands (roadmap J12).
    fn record_seen(store: &mut Store, session_id: String) {
        let now = now_ms();
        if !langspan_core::session_seen_due(store.state(), &session_id, now) {
            return;
        }
        let id = super::internal_request_id("seen", store.state().generation(), now);
        let command = Command::SessionSeen { session_id };
        let failure = match store.execute(&id, &command, &command, now) {
            Ok(Execution {
                outcome: Outcome::Error { code, message },
                ..
            }) => Some(format!("{code}: {message}")),
            Ok(_) => None,
            Err(error) => Some(error.to_string()),
        };
        if let Some(detail) = failure {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"session_seen_failed","detail":detail})
            );
        }
    }

    /// Whether the client asked for `GraphCoverage::blind_in_scope`. Earlier
    /// builds read coverage with `deny_unknown_fields`; a request that does
    /// not ask is answered in the shape they know, the field absent.
    fn reads_blind_in_scope(command: &Command) -> bool {
        matches!(
            command,
            Command::GraphBlindSpots { .. }
                | Command::GraphPath { .. }
                | Command::GraphMap { .. }
                | Command::PlanWork { .. }
                | Command::GraphSymbol {
                    blind_in_scope: true,
                    ..
                }
                | Command::GraphReferences {
                    blind_in_scope: true,
                    ..
                }
                | Command::GraphImpact {
                    blind_in_scope: true,
                    ..
                }
        )
    }

    /// Every index coverage an outcome carries.
    fn coverages(outcome: &mut Outcome) -> Vec<&mut langspan_core::GraphCoverage> {
        match outcome {
            Outcome::Graph { coverage, .. }
            | Outcome::GraphContext { coverage, .. }
            | Outcome::CallBreaks { coverage, .. }
            | Outcome::GraphPath { coverage, .. }
            | Outcome::GraphMap { coverage, .. }
            | Outcome::PlanWork { coverage, .. }
            | Outcome::GraphBlindSpots { coverage, .. } => vec![coverage],
            Outcome::Dashboard { dashboard } => dashboard
                .workspaces
                .iter_mut()
                .filter_map(|workspace| workspace.coverage.as_mut())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn answer(
        store: &mut Store,
        graph: Option<&crate::graph::Index>,
        state_dir: &Path,
        request: Request,
    ) -> Response {
        let version = request.version;
        let granted = protocol::Capabilities::negotiate(version, request.capabilities.as_deref());
        let request_id = request.request_id;
        let command = request.command;
        if !protocol::answers(version) {
            return error(
                request_id,
                store.state().generation(),
                ErrorCode::UnsupportedVersion,
                unsupported_version(),
            );
        }
        if let Err(e) = validate_request_id(&request_id) {
            return relayed(request_id, store.state().generation(), e.code, e.message);
        }
        // Every client, not only the CLI: the command is stored as it is.
        if let Command::AutoCheckEnable {
            argv,
            on_interface_change,
            ..
        } = &command
            && let Err(message) = auto_check::refuse_secrets(argv).and_then(|()| {
                on_interface_change
                    .as_ref()
                    .map_or(Ok(()), |wider| auto_check::refuse_secrets(&wider.argv))
            })
        {
            return error(
                request_id,
                store.state().generation(),
                ErrorCode::SecretInCommand,
                message,
            );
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
                        version: crate::binary_version::VERSION.into(),
                        pid: std::process::id(),
                    },
                };
            }
            Route::Index => 'index: {
                let answer = match &command {
                    Command::CheckCalls { .. } => {
                        return checked_calls(store, graph, request_id, &command);
                    }
                    Command::CheckWrite {
                        session_id,
                        paths,
                        symbols,
                    } => {
                        return check_write(
                            store,
                            graph,
                            state_dir,
                            request_id,
                            (session_id, paths, symbols),
                        );
                    }
                    Command::GraphPath {
                        workspace_id,
                        from,
                        to,
                        max_hops,
                    } => graph_path(graph, store.state(), (workspace_id, from, to, *max_hops))
                        .map_err(|message| (ErrorCode::IndexUnavailable, message)),
                    Command::GraphMap {
                        workspace_id,
                        depth,
                    } => graph_map(graph, store.state(), workspace_id, *depth)
                        .map_err(|message| (ErrorCode::IndexUnavailable, message)),
                    Command::GraphInflight { workspace_id } => {
                        graph_inflight(graph, store.state(), workspace_id)
                            .map_err(|message| (ErrorCode::IndexUnavailable, message))
                    }
                    Command::GraphBlindSpots {
                        workspace_id,
                        limit,
                    } => graph_blind_spots(graph, store.state(), workspace_id, *limit)
                        .map_err(|message| (ErrorCode::IndexUnavailable, message)),
                    Command::PlanWork { .. } => {
                        super::plan_query::plan_query(graph, store.state(), &command)
                    }
                    Command::GraphContext { .. } => graph_context(graph, store.state(), &command),
                    Command::Examples { .. } => {
                        super::example_lookup::listed(graph, store.state(), &command)
                    }
                    Command::GraphSymbol { .. }
                    | Command::GraphReferences { .. }
                    | Command::GraphImpact { .. } => graph_query(graph, store.state(), &command)
                        .map_err(|message| (ErrorCode::IndexUnavailable, message)),
                    // A transfer goes to the indexer before it gets here; one
                    // that does arrive goes on to the store, which refuses it.
                    // No other command routes here.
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
        if let Command::OutlineRead { .. } = &command {
            return outline_read(store, graph, request_id, command);
        }
        // A user-level hook names a repository by an ID derived from its
        // root. If that root is already registered under another ID (a
        // project install, or a hook from before), answer with the existing
        // workspace so the hook adopts it. Explicit IDs still conflict.
        if let Command::WorkspaceRegister { workspace_id, root } = &command
            && workspace_id.starts_with("lsh1-root-")
            && let Ok(canonical) = fs::canonicalize(root)
            && let Some(existing) = store.state().workspaces().values().find(|existing| {
                existing.workspace_id != *workspace_id
                    && (Path::new(&existing.root) == canonical
                        || crate::observer::same_root(Path::new(&existing.root), &canonical))
            })
        {
            return Response {
                version: PROTOCOL_VERSION,
                request_id,
                replayed: false,
                generation: store.state().generation(),
                lease_valid: None,
                outcome: Outcome::Workspace {
                    workspace: existing.clone(),
                },
            };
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
        let prepared = if let Command::WorkspaceMove {
            workspace_id,
            root,
            switch,
        } = &command
        {
            match prepare_move(store.state(), workspace_id, root, *switch) {
                Ok(command) => command,
                Err((code, message)) => {
                    return error(request_id, store.state().generation(), code, message);
                }
            }
        } else if let Command::Brief { .. } = &command {
            prepare_brief(state_dir, store.state(), graph, &command)
        } else if let Command::RecordCheck { .. } = &command {
            super::example_lookup::prepare_record_check(store.state(), graph, &request_id, &command)
        } else if super::symbol_message::wants_index(&command) {
            match super::symbol_message::prepare(store.state(), graph, &command) {
                Ok(command) => command,
                Err((code, message)) => {
                    return error(request_id, store.state().generation(), code, message);
                }
            }
        } else {
            match prepare(store.state(), &command) {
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
        match store.execute(&request_id, &command, &prepared, now_ms()) {
            Ok(mut execution) => {
                // A record given in parts is cut from its JSON in the
                // client's shape, which the reply's own reshaping cannot
                // reach (review comment 4712860167).
                if !granted.reads_every_field()
                    && let Command::StatusRecords { after, page_bytes } = &command
                    && matches!(execution.outcome, Outcome::StatusRecords { .. })
                {
                    execution.outcome =
                        store.status_page(after.as_deref(), *page_bytes, |record| {
                            protocol::encode_record_with(granted, record)
                                .map_err(|error| error.to_string())
                        });
                }
                events_for_client(store, state_dir, granted, &command, &mut execution.outcome);
                if let Outcome::Dashboard { dashboard } = &mut execution.outcome {
                    complete_dashboard(dashboard, store.state(), graph);
                }
                // Only the daemon looks at the filesystem.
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

    /// What only the daemon knows: how long it has run and how much of each
    /// workspace the source index covers. A workspace whose coverage cannot
    /// be read is left without it, and the page says so.
    fn complete_dashboard(
        dashboard: &mut langspan_core::Dashboard,
        state: &State,
        graph: Option<&crate::graph::Index>,
    ) {
        dashboard.uptime_ms = STARTED_MS
            .get()
            .map(|started| now_ms().saturating_sub(*started));
        if let Some(graph) = graph {
            for workspace in &mut dashboard.workspaces {
                workspace.coverage = Registration::of(state, &workspace.workspace_id)
                    .and_then(|of| graph.with_coverage(&of, |_| Ok(())).ok())
                    .map(|(_, coverage)| coverage);
            }
        }
    }

    #[cfg(test)]
    mod capability_tests;
    #[cfg(test)]
    mod event_paging_tests;
    #[cfg(test)]
    mod frame_tests;
    #[cfg(all(test, target_os = "linux"))]
    mod liveness_tests;
    #[cfg(test)]
    mod registration_tests;
    #[cfg(test)]
    mod retire_tests;
}

pub use request_id::{coordinator_wire_id, internal_request_id, wake_step_request_id};
pub use unix::run;

/// Whether the owner's `config.json` in `state_dir` turns dispatch on
/// (issue #883). A file that cannot be read or breaks a limit is an error.
pub fn dispatch_granted(state_dir: &std::path::Path) -> Result<bool, crate::Error> {
    unix::Config::read(state_dir).map(|config| config.dispatch)
}
