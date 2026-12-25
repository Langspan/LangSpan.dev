use super::owner::{Flow, Owner, Parts};
use super::*;
use crate::git::observer::{FileKind, FileVersion, Files, Snapshot};
use crate::process::ProcessTable;
use crate::time::clock::Clock;
use langspan_core::{LivenessStatus, ProcessIdentity};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

pub(super) struct ManualClock {
    base: Instant,
    base_ms: u64,
    ms: AtomicU64,
}

impl ManualClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            base_ms: now_ms(),
            ms: AtomicU64::new(0),
        }
    }

    pub(super) fn advance(&self, ms: u64) {
        self.ms.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn instant(&self) -> Instant {
        self.base + Duration::from_millis(self.ms.load(Ordering::SeqCst))
    }

    fn now_ms(&self) -> u64 {
        self.base_ms + self.ms.load(Ordering::SeqCst)
    }
}

struct AliveTable;

impl ProcessTable for AliveTable {
    fn probe_all(&self, processes: &[ProcessIdentity]) -> Vec<LivenessStatus> {
        vec![LivenessStatus::Alive; processes.len()]
    }
}

pub(super) struct Harness {
    root: PathBuf,
    graph_path: PathBuf,
    pub(super) clock: ManualClock,
    pub(super) owner: Option<Owner>,
    owner_rx: mpsc::Receiver<Job>,
    pub(super) scan_jobs: mpsc::Receiver<scan_worker::ScanJob>,
    scan_results: mpsc::SyncSender<ScanResult>,
    worker: Option<std::thread::JoinHandle<()>>,
}

fn begins(session_id: &str, workspace_id: &str) -> Command {
    Command::SessionRegister {
        session_id: session_id.into(),
        workspace_id: workspace_id.into(),
        parent: None,
        headless: false,
    }
}

fn asks_about(workspace_id: &str) -> Command {
    Command::GraphReferences {
        workspace_id: workspace_id.into(),
        name: "one_fn".into(),
        limit: 9,
    }
}

impl Harness {
    pub(super) fn new(tag: &str, workspaces: &[(&str, &str)]) -> (Self, BTreeMap<String, PathBuf>) {
        let root = std::env::temp_dir().join(format!("ls-p-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let directory = local::prepare_directory(&root).unwrap();
        let anchor_path = directory.join("anchor");
        local::private_directory(&anchor_path).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite3")).unwrap();
        let mut dirs = BTreeMap::new();
        for (index, (id, body)) in workspaces.iter().enumerate() {
            let ws_dir = directory.join(id);
            fs::create_dir_all(ws_dir.join("src")).unwrap();
            fs::write(ws_dir.join("src/lib.rs"), body).unwrap();
            let named = id.replace('/', "-");
            let register = Command::WorkspaceRegister {
                workspace_id: named.clone(),
                root: ws_dir.display().to_string(),
            };
            let exec = store
                .execute(&format!("ws-{index}"), &register, &register, 1)
                .unwrap();
            assert!(!matches!(exec.outcome, Outcome::Error { .. }), "{id}");
            let begins = begins(&format!("in-{named}"), &named);
            let exec = store.execute(&format!("in-{named}"), &begins, &begins, now_ms());
            assert!(!matches!(exec.unwrap().outcome, Outcome::Error { .. }));
            dirs.insert((*id).to_owned(), ws_dir);
        }
        let generation = store.state().generation();
        let graph_path = directory.join("graph.sqlite3");
        let (index, _ready) = open_index(&graph_path);
        let (owner_tx, owner_rx) = mpsc::channel::<Job>();
        let (scan_sender, scan_jobs) = mpsc::sync_channel(1);
        let (scan_results, scan_results_rx) = mpsc::sync_channel(1);
        let (index_sender, index_rx) = mpsc::sync_channel(1);
        let worker_tx = owner_tx.clone();
        let worker = std::thread::spawn(move || {
            index_worker(index_rx, worker_tx, index, generation);
        });
        let clock = ManualClock::new();
        let parts = Parts {
            liveness_worker: LivenessWorker::start(owner_tx.clone(), Arc::new(AliveTable)).unwrap(),
            workspace_reader: Reader::start(directory.clone(), owner_tx.clone()).unwrap(),
            store,
            database: directory.join("state.sqlite3"),
            graph_path: graph_path.clone(),
            directory,
            scan_sender,
            scan_results: scan_results_rx,
            index_sender,
            asked_to_stop: AskedToStop::default(),
            anchor: StateAnchor::of(&anchor_path).unwrap(),
            idle_limit: None,
            clients: Default::default(),
            activity: Activity::new(),
            is_landing: Arc::default(),
            retention_days: langspan_core::MIN_RETENTION_DAYS,
        };
        let owner = Owner::start(parts, &clock);
        (
            Self {
                root,
                graph_path,
                clock,
                owner: Some(owner),
                owner_rx,
                scan_jobs,
                scan_results,
                worker: Some(worker),
            },
            dirs,
        )
    }

    pub(super) fn step(&mut self, job: Option<Job>) {
        let owner = self.owner.as_mut().unwrap();
        assert_eq!(owner.step(&self.clock, job), Flow::Continue);
    }

    pub(super) fn request(&mut self, id: &str, command: Command) -> Outcome {
        let (reply, mut answer) = oneshot::channel();
        let job = Job::new(Request::new(id, command), reply);
        self.step(Some(job));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match answer.try_recv() {
                Ok(response) => return response.outcome,
                Err(oneshot::error::TryRecvError::Empty) => {
                    if let Ok(job) = self.owner_rx.recv_timeout(Duration::from_millis(50)) {
                        self.step(Some(job));
                    }
                }
                Err(error) => panic!("request {id} dropped: {error}"),
            }
        }
        panic!("timed out waiting for request {id}");
    }

    pub(super) fn deliver_scan(&mut self, of: Registration, snapshot: Snapshot) {
        self.deliver_after(crate::store::Previous::None, of, snapshot);
    }

    pub(super) fn deliver_after(
        &mut self,
        previous: crate::store::Previous,
        of: Registration,
        snapshot: Snapshot,
    ) {
        let scanned =
            scan_worker::Scanned::of(&of.root, previous, Arc::new(snapshot.with(Files::from)));
        self.scan_results
            .send(ScanResult {
                of,
                snapshot: scanned,
                took: Duration::from_millis(20),
            })
            .unwrap();
        self.step(None);
    }

    fn wait_indexed(&mut self, workspace_id: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match self.owner_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(job) => {
                    let is_anchor = matches!(
                        &job.request.command,
                        Command::ObserveNoteAnchors { workspace_id: id } if id == workspace_id
                    );
                    self.step(Some(job));
                    if is_anchor {
                        return;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => self.step(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        panic!("timed out waiting for {workspace_id} to be indexed");
    }

    /// Steps until a failed prune has been answered and its retry is planned.
    fn wait_prune_failed(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.owner.as_ref().unwrap().prune_retry_at.is_none() {
            assert!(Instant::now() < deadline, "no prune failed");
            self.step(None);
            std::thread::yield_now();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.owner.take();
        self.owner_rx = mpsc::channel().1;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub(super) fn snapshot_of(dir: &Path, body: &str) -> Snapshot {
    let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
    let mut files = BTreeMap::new();
    files.insert(
        "src/lib.rs".into(),
        FileVersion {
            digest: Some(digest),
            kind: FileKind::Regular,
            dirty: false,
            conflicted: false,
        },
    );
    Snapshot {
        root: dir.display().to_string(),
        files,
        ..Snapshot::default()
    }
}

fn rows_in(table: &str, graph_path: &Path, workspace_id: &str) -> i64 {
    let conn = rusqlite::Connection::open_with_flags(
        graph_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let query = format!("SELECT COUNT(*) FROM {table} WHERE workspace_id = ?1");
    conn.query_row(&query, [workspace_id], |row| row.get(0))
        .unwrap()
}

fn graph_row_count(graph_path: &Path, workspace_id: &str) -> i64 {
    let tables = [
        "roots",
        "files",
        "unread",
        "scan_summary",
        "inflight_files",
        "inflight",
        "retries",
        "passes",
    ];
    let rows = tables.map(|table| rows_in(table, graph_path, workspace_id));
    rows.iter().sum()
}

fn wait_until(label: &str, timeout: Duration, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if check() {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(check(), "timed out waiting for {label}");
}

#[test]
fn obsolete_scan_for_retired_worktree_does_not_repopulate_stores_after_prune() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let keep_body = "pub fn keep_fn() -> u32 { 1 }\n";
    let gone_body = "pub fn gone_fn() -> u32 { 2 }\n";
    let (mut h, dirs) = Harness::new("s", &[("keep", keep_body), ("ephemeral", gone_body)]);
    let keep_reg = Registration {
        workspace_id: "keep".into(),
        root: dirs["keep"].clone(),
        revision: 0,
    };
    let gone_reg = Registration {
        workspace_id: "ephemeral".into(),
        root: dirs["ephemeral"].clone(),
        revision: 0,
    };
    let keep_snap = snapshot_of(&dirs["keep"], keep_body);
    let gone_snap = snapshot_of(&dirs["ephemeral"], gone_body);

    h.deliver_scan(keep_reg.clone(), keep_snap.clone());
    h.wait_indexed("keep");
    h.deliver_scan(gone_reg.clone(), gone_snap.clone());
    h.wait_indexed("ephemeral");
    assert!(graph_row_count(&h.graph_path, "ephemeral") > 0);

    fs::remove_dir_all(&dirs["ephemeral"]).unwrap();
    h.clock.advance(WATCH_EVERY.as_millis() as u64 + 10);
    h.step(None);
    wait_until("ephemeral pruned", Duration::from_secs(3), || {
        graph_row_count(&h.graph_path, "ephemeral") == 0
    });

    h.deliver_scan(gone_reg.clone(), gone_snap);
    h.deliver_scan(keep_reg.clone(), keep_snap);
    h.wait_indexed("keep");

    assert_eq!(
        graph_row_count(&h.graph_path, "ephemeral"),
        0,
        "obsolete scan repopulated graph.sqlite3 for retired worktree"
    );
    assert!(graph_row_count(&h.graph_path, "keep") > 0);
}

#[test]
fn failed_final_prune_retries_after_sqlite_writer_lock_releases() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let only_body = "pub fn only_fn() -> u32 { 1 }\n";
    let (mut h, dirs) = Harness::new("r", &[("only", only_body)]);
    let only_reg = Registration {
        workspace_id: "only".into(),
        root: dirs["only"].clone(),
        revision: 0,
    };
    let only_snap = snapshot_of(&dirs["only"], only_body);
    h.deliver_scan(only_reg.clone(), only_snap);
    h.wait_indexed("only");
    assert!(graph_row_count(&h.graph_path, "only") > 0);

    let lock = rusqlite::Connection::open(&h.graph_path).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();

    let outcome = h.request(
        "rm-only",
        Command::WorkspaceRemove {
            workspace_id: "only".into(),
            apply: true,
        },
    );
    assert!(
        matches!(outcome, Outcome::WorkspaceRemoval { applied: true, .. }),
        "{outcome:?}"
    );
    h.wait_prune_failed();
    assert!(
        graph_row_count(&h.graph_path, "only") > 0,
        "writer lock should have blocked the first deletion"
    );

    h.step(None);
    lock.execute_batch("ROLLBACK").unwrap();
    drop(lock);

    h.clock.advance(10);
    h.step(None);
    assert!(
        graph_row_count(&h.graph_path, "only") > 0,
        "retry should respect backoff before firing"
    );

    h.clock.advance(1_000);
    h.step(None);
    wait_until(
        "retried final deletion to clear graph.sqlite3",
        Duration::from_secs(2),
        || graph_row_count(&h.graph_path, "only") == 0,
    );
}

#[test]
fn failed_prune_retry_revalidates_reregistered_workspace() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let keep_body = "pub fn revived_fn() -> u32 { 1 }\n";
    let gone_body = "pub fn dropped_fn() -> u32 { 2 }\n";
    let (mut h, dirs) = Harness::new("v", &[("revived", keep_body), ("dropped", gone_body)]);
    let revived_v0 = Registration {
        workspace_id: "revived".into(),
        root: dirs["revived"].clone(),
        revision: 0,
    };
    let dropped_v0 = Registration {
        workspace_id: "dropped".into(),
        root: dirs["dropped"].clone(),
        revision: 0,
    };
    let revived_snap = snapshot_of(&dirs["revived"], keep_body);
    let dropped_snap = snapshot_of(&dirs["dropped"], gone_body);
    h.deliver_scan(revived_v0.clone(), revived_snap.clone());
    h.wait_indexed("revived");
    h.deliver_scan(dropped_v0.clone(), dropped_snap);
    h.wait_indexed("dropped");

    let lock = rusqlite::Connection::open(&h.graph_path).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();

    let rm1 = h.request(
        "rm-1",
        Command::WorkspaceRemove {
            workspace_id: "revived".into(),
            apply: true,
        },
    );
    assert!(
        matches!(rm1, Outcome::WorkspaceRemoval { applied: true, .. }),
        "{rm1:?}"
    );
    h.wait_prune_failed();
    let rm2 = h.request(
        "rm-2",
        Command::WorkspaceRemove {
            workspace_id: "dropped".into(),
            apply: true,
        },
    );
    assert!(
        matches!(rm2, Outcome::WorkspaceRemoval { applied: true, .. }),
        "{rm2:?}"
    );
    h.wait_prune_failed();
    assert!(graph_row_count(&h.graph_path, "revived") > 0);
    assert!(graph_row_count(&h.graph_path, "dropped") > 0);

    let reg_outcome = h.request(
        "rereg-revived",
        Command::WorkspaceRegister {
            workspace_id: "revived".into(),
            root: dirs["revived"].display().to_string(),
        },
    );
    assert!(
        matches!(reg_outcome, Outcome::Workspace { .. }),
        "{reg_outcome:?}"
    );
    lock.execute_batch("ROLLBACK").unwrap();
    drop(lock);

    let revived_v1 = Registration {
        workspace_id: "revived".into(),
        root: dirs["revived"].clone(),
        revision: 1,
    };
    h.deliver_scan(revived_v1.clone(), revived_snap);
    h.wait_indexed("revived");

    h.clock.advance(1_000);
    h.step(None);
    wait_until(
        "retried prune to drop only the still-removed workspace",
        Duration::from_secs(2),
        || graph_row_count(&h.graph_path, "dropped") == 0,
    );
    assert!(graph_row_count(&h.graph_path, "revived") > 0);
}

#[test]
fn every_scan_reaches_the_index_once_a_busy_indexer_is_free_again() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let ids = ["one", "two", "three", "four", "five"];
    let (mut h, dirs) = Harness::new("q", &ids.map(|id| (id, body)));
    let busy = rusqlite::Connection::open(&h.graph_path).unwrap();
    busy.execute_batch("BEGIN IMMEDIATE").unwrap();
    for id in ids {
        let of = Registration {
            workspace_id: id.into(),
            root: dirs[id].clone(),
            revision: 0,
        };
        h.deliver_scan(of, snapshot_of(&dirs[id], body));
    }
    busy.execute_batch("COMMIT").unwrap();
    let graph = h.graph_path.clone();
    let missing = || {
        let empty = |id: &&str| graph_row_count(&graph, id) == 0;
        ids.into_iter().filter(empty).collect::<Vec<_>>()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !missing().is_empty() && Instant::now() < deadline {
        let job = h.owner_rx.recv_timeout(Duration::from_millis(5)).ok();
        h.step(job);
    }
    assert_eq!(missing(), Vec::<&str>::new());
}

#[test]
fn a_first_scan_goes_on_before_its_turn_while_it_gets_further() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let ids = ["large", "two", "three", "four"];
    for (tag, unread) in [("on", [9, 6, 3, 0]), ("stuck", [9, 9, 9, 9])] {
        let (mut h, dirs) = Harness::new(tag, &ids.map(|id| (id, body)));
        let (mut others, mut left) = (0, unread.into_iter());
        while !left.as_slice().is_empty() {
            h.clock.advance(100);
            let asked = h.owner_rx.try_recv().ok();
            h.step(asked);
            let Ok((of, _)) = h.scan_jobs.try_recv() else {
                continue;
            };
            let id = of.workspace_id.clone();
            let mut snapshot = snapshot_of(&dirs[&id], body);
            if id == "large" {
                snapshot.coverage.omitted = left.next().unwrap();
            } else {
                others += 1;
            }
            h.deliver_scan(of, snapshot);
        }
        assert_eq!(others <= 4, tag == "on", "{tag}: {others} scans of others");
    }
}

impl Harness {
    fn next_job(&mut self) -> (u64, Registration) {
        let since = self.clock.ms.load(Ordering::SeqCst);
        for _ in 0..20_000 {
            let asked = self.owner_rx.try_recv().ok();
            self.step(asked);
            if let Ok((of, _)) = self.scan_jobs.try_recv() {
                return (self.clock.ms.load(Ordering::SeqCst) - since, of);
            }
            self.clock.advance(50);
        }
        panic!("no scan in 1000 s");
    }

    fn end(&mut self, of: Registration, took: u64, snapshot: Result<Snapshot, &str>) {
        self.clock.advance(took);
        let snapshot = snapshot.map_err(Into::into);
        let snapshot = snapshot.and_then(|snapshot| {
            scan_worker::Scanned::of(
                &of.root,
                crate::store::Previous::None,
                Arc::new(snapshot.with(Files::from)),
            )
        });
        let took = Duration::from_millis(took);
        let result = ScanResult { of, snapshot, took };
        self.scan_results.send(result).unwrap();
        self.step(None);
    }
}

#[test]
fn first_maps_never_rest_however_long_a_look_takes() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let ids = ["large", "two", "three", "four"];
    let (mut h, dirs) = Harness::new("no-rest", &ids.map(|id| (id, body)));
    for id in ids {
        h.request(&format!("asks-{id}"), asks_about(id));
        if id != "large" {
            let ends = Command::SessionEnd {
                session_id: format!("in-{id}"),
            };
            h.request(&format!("ends-{id}"), ends);
        }
    }
    let (mut mapped, mut rested, mut left) = (BTreeSet::new(), 0, 3);
    while mapped.len() < ids.len() {
        let (rest, of) = h.next_job();
        rested += rest;
        let id = of.workspace_id.clone();
        let mut snapshot = snapshot_of(&dirs[&id], body);
        if id == "large" && left > 0 {
            left -= 1;
            snapshot.coverage.omitted = left;
        }
        if snapshot.coverage.omitted == 0 {
            mapped.insert(id);
        }
        h.end(of, 4_000, Ok(snapshot));
    }
    assert!(rested <= 500, "first maps waited {rested} ms for nothing");
}

#[test]
fn looks_of_many_seconds_leave_time_for_everything_else() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let (mut h, dirs) = Harness::new("long", &[("large", body)]);
    let mut left = 100_000;
    let mut share = |h: &mut Harness, seconds: u64, took: u64, reads_on: bool| {
        let (mut spent, mut passed) = (0, 0);
        while passed < seconds * 1000 {
            let (rested, of) = h.next_job();
            left -= 1;
            let mut snapshot = snapshot_of(&dirs["large"], body);
            snapshot.coverage.omitted = left;
            h.end(of, took, reads_on.then_some(snapshot).ok_or("no answer"));
            (spent, passed) = (spent + took, passed + rested + took);
        }
        spent * 100 / passed
    };
    for took in [6_000, 15_000] {
        let reading = share(&mut h, 600, took, true);
        share(&mut h, 600, 20, false);
        let quiet = share(&mut h, 3_000, took, false);
        assert!(
            reading >= 90 && quiet <= 10,
            "looks of {took} ms took {reading} % while a map is read and {quiet} % in quiet"
        );
    }
}

#[test]
fn a_session_that_asked_for_a_look_gets_it_after_one_that_ran_out_of_time() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let ids = ["asked", "two", "three", "four"];
    for (took, again) in [(8_000, true), (32_000, false), (20, false)] {
        let (mut h, dirs) = Harness::new(&format!("late-{took}"), &ids.map(|id| (id, body)));
        for _ in 0..=ids.len() {
            let (_, of) = h.next_job();
            let snapshot = snapshot_of(&dirs[&of.workspace_id], body);
            h.end(of, 20, Ok(snapshot));
        }
        let register = Command::SessionRegister {
            session_id: "s".into(),
            workspace_id: "asked".into(),
            parent: None,
            headless: false,
        };
        h.request("begins", register);
        let prompt = Command::SessionPrompt {
            session_id: "s".into(),
            summary: "work".into(),
            line_digests: Vec::new(),
        };
        h.request("asks", prompt);
        let mut looks = Vec::new();
        while looks.len() < 4 {
            let (_, of) = h.next_job();
            looks.push(of.workspace_id.clone());
            let first = of.workspace_id == "asked" && !looks[1..].contains(&of.workspace_id);
            let failed = if first { took } else { 1_000 };
            h.end(of, failed, Err("no time"));
        }
        let asked = looks.iter().filter(|id| *id == "asked").count();
        assert_eq!(asked >= 2, again, "after {took} ms: {looks:?}");
    }
}

#[test]
fn turns_come_often_while_something_stirs_and_each_checkout_has_one_in_thirty_seconds_after() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let ids = ["busy", "two", "three", "four"];
    let (mut h, dirs) = Harness::new("stirs", &ids.map(|id| (id, body)));
    let scans = |h: &mut Harness, seconds: u64, edits: bool| {
        let mut turns = 0;
        for step in 0..seconds * 20 {
            h.clock.advance(50);
            let asked = h.owner_rx.try_recv().ok();
            h.step(asked);
            if let Ok((of, (previous, _))) = h.scan_jobs.try_recv() {
                let id = of.workspace_id.clone();
                let edit = format!("edit {step}");
                let text = if edits && id == "busy" { &edit } else { body };
                h.deliver_after(previous.unwrap(), of, snapshot_of(&dirs[&id], text));
                turns += 1;
            }
        }
        turns
    };
    let stirring = scans(&mut h, 20, true);
    scans(&mut h, 130, false);
    let quiet = scans(&mut h, 20, false);
    assert!(
        stirring >= 60,
        "{stirring} turns while one checkout changes"
    );
    assert!((2..=3).contains(&quiet), "{quiet} turns in quiet");
}

#[test]
fn a_quiet_checkout_is_looked_at_every_thirty_seconds_and_at_once_when_asked_about() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let (mut h, _) = Harness::new("quiet", &[("work", body)]);
    let rests = |h: &mut Harness, took: u64, looks: usize| -> Vec<u64> {
        let look = |_| {
            let (rested, of) = h.next_job();
            h.end(of, took, Err("nothing new"));
            rested
        };
        (0..looks).map(look).collect()
    };
    rests(&mut h, 60, 200);
    for took in [60, 170, 4_100] {
        rests(&mut h, took, 1);
        let rested = rests(&mut h, took, 1)[0];
        assert!(
            (25_000..=40_000).contains(&rested),
            "a rest of {rested} ms after a look of {took} ms"
        );
    }
    let asks = [
        Command::SessionStop {
            session_id: "in-work".into(),
            failure: None,
            prompt_id: None,
        },
        asks_about("work"),
    ];
    for (n, ask) in asks.into_iter().enumerate() {
        rests(&mut h, 60, 200);
        h.clock.advance(10_000);
        h.request(&format!("asks-{n}"), ask);
        let waited = rests(&mut h, 60, 1)[0];
        assert!(waited <= 200, "{waited} ms until the look asked for, {n}");
    }
}

fn looks_unasked(h: &mut Harness, seconds: u64) -> usize {
    let mut looks = 0;
    for _ in 0..seconds * 10 {
        h.clock.advance(100);
        h.step(None);
        if let Ok((of, _)) = h.scan_jobs.try_recv() {
            h.end(of, 60, Err("nothing new"));
            looks += 1;
        }
    }
    looks
}

#[test]
fn checkouts_without_a_session_are_not_looked_at_and_say_so_until_they_are_asked_about() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let ids: Vec<String> = (0..20).map(|n| format!("w{n:02}")).collect();
    let registered: Vec<_> = ids.iter().map(|id| (id.as_str(), body)).collect();
    let (mut h, dirs) = Harness::new("nobody", &registered);
    let (_, of) = h.next_job();
    assert_eq!(of.workspace_id, "w00");
    h.end(of, 60, Ok(snapshot_of(&dirs["w00"], body)));
    h.wait_indexed("w00");
    for id in &ids {
        let ends = Command::SessionEnd {
            session_id: format!("in-{id}"),
        };
        h.request(&format!("ends-{id}"), ends);
    }
    assert_eq!(looks_unasked(&mut h, 600), 0, "looks nobody asked for");
    wait_until("the old look given up", Duration::from_secs(30), || {
        rows_in("scan_summary", &h.graph_path, "w00") == 0
    });
    let mut current = Vec::new();
    for round in 0..2 {
        let Outcome::Graph { coverage, .. } =
            h.request(&format!("asks-{round}"), asks_about("w00"))
        else {
            panic!("no answer");
        };
        current.push((coverage.current_files, coverage.scan_running));
        if round == 0 {
            let (waited, of) = h.next_job();
            assert!(waited <= 200 && of.workspace_id == "w00", "{waited} ms");
            h.end(of, 60, Ok(snapshot_of(&dirs["w00"], body)));
            h.wait_indexed("w00");
        }
    }
    assert_eq!(current, [(0, true), (1, false)]);
}

#[test]
fn every_checkout_asked_about_has_its_look_however_many_wait() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let body = "pub fn one_fn() -> u32 { 1 }\n";
    let ids: Vec<String> = (0..70).map(|n| format!("w{n:02}")).collect();
    let registered: Vec<_> = ids.iter().map(|id| (id.as_str(), body)).collect();
    let (mut h, _) = Harness::new("many", &registered);
    for id in &ids {
        let ends = Command::SessionEnd {
            session_id: format!("in-{id}"),
        };
        h.request(&format!("ends-{id}"), ends);
    }
    looks_unasked(&mut h, 600);
    for id in &ids {
        h.request(&format!("asks-{id}"), asks_about(id));
    }
    assert_eq!(looks_unasked(&mut h, 60), ids.len());
}

#[test]
fn what_changed_while_nobody_watched_is_laid_to_no_session() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let (mut h, dirs) = Harness::new("nobody-saw", &[("work", "pub fn one_fn() {}\n")]);
    let look = |h: &mut Harness, body: &str, edits: Option<&str>| {
        fs::write(dirs["work"].join("src/lib.rs"), body).unwrap();
        let (_, of) = h.next_job();
        let previous = h.owner.as_ref().unwrap().parts.store.previous_scan("work");
        let mut snapshot = snapshot_of(&dirs["work"], body);
        snapshot.files.get_mut("src/lib.rs").unwrap().dirty = true;
        h.deliver_after(previous.unwrap(), of, snapshot);
        let store = &mut h.owner.as_mut().unwrap().parts.store;
        let suspects = store.state().uncoordinated().len();
        if let Some(session) = edits {
            let id = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
            let admit = Command::Admit {
                session_id: session.into(),
                paths: vec!["src/lib.rs".into()],
                ttl_ms: 60_000,
            };
            let admitted = store
                .execute(&id, &admit, &admit, h.clock.now_ms())
                .unwrap();
            let admitted = admitted.outcome;
            assert!(!matches!(admitted, Outcome::Error { .. }), "{admitted:?}");
        }
        h.wait_indexed("work");
        let notices = h.owner.as_ref().unwrap().parts.store.state();
        let notices = notices.interface_notices().get("work");
        let last = notices.and_then(|notices| notices.first());
        (suspects, last.map(|notice| notice.by_session.clone()))
    };
    assert_eq!(look(&mut h, "pub fn one_fn() {}\n", None), (0, None));
    let ends = Command::SessionEnd {
        session_id: "in-work".into(),
    };
    h.request("ends", ends);
    looks_unasked(&mut h, 60);
    h.request("begins", begins("codex.new", "work"));
    let by_hand = look(&mut h, "pub fn one_fn(x: u32) {}\n", Some("codex.new"));
    assert_eq!(by_hand, (0, Some(None)));
    let watched = look(&mut h, "pub fn one_fn(x: u64) {}\n", Some("codex.new"));
    assert_eq!(watched, (0, Some(Some("codex.new".into()))));
}

fn in_runtime(test: impl FnOnce()) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    test();
}

#[test]
fn an_agents_own_folder_takes_its_workspace_along_unless_it_runs_or_left_notes() {
    in_runtime(|| {
        let body = "pub fn one() {}\n";
        let ids = ["theirs", "folders/app/a", "folders/app/b", "folders/app/c"];
        let (mut h, dirs) = Harness::new("prune-own", &ids.map(|id| (id, body)));
        let session = |id: &str, workspace: &str| Command::SessionRegister {
            session_id: id.into(),
            workspace_id: workspace.into(),
            parent: None,
            headless: false,
        };
        h.request("agent-b", session("agent-b", "folders-app-b"));
        let note = Command::Remember {
            workspace_id: "folders-app-b".into(),
            author: Some("agent-b".into()),
            text: "the port is 4000".into(),
            paths: Vec::new(),
            symbol: None,
            tags: Vec::new(),
        };
        let noted = h.request("note", note);
        assert!(!matches!(noted, Outcome::Error { .. }), "{noted:?}");
        h.request("agent-c", session("agent-c", "folders-app-c"));
        let alive = Command::ObserveSessionLiveness {
            session_id: "agent-c".into(),
            process: ProcessIdentity {
                pid: 7,
                start_token: "t".into(),
            },
            status: LivenessStatus::Alive,
        };
        let seen = h.request("alive", alive);
        assert!(!matches!(seen, Outcome::Error { .. }), "{seen:?}");
        for dir in dirs.values() {
            fs::remove_dir_all(dir).unwrap();
        }
        fs::remove_dir_all(h.root.join("folders")).unwrap();
        h.clock.advance(WATCH_EVERY.as_millis() as u64 + 10);
        h.step(None);
        let state = h.owner.as_ref().unwrap().parts.store.state();
        let left: Vec<&str> = state.workspaces().keys().map(|id| id.as_str()).collect();
        assert_eq!(left, ["folders-app-b", "folders-app-c", "theirs"]);
    });
}

#[test]
fn folders_that_are_gone_do_not_make_the_others_be_scanned_more() {
    in_runtime(|| {
        let ids = ["here", "g1", "g2", "g3", "g4", "g5"];
        let body = "pub fn one() {}\n";
        let (mut h, dirs) = Harness::new("rest", &ids.map(|id| (id, body)));
        for id in &ids[1..] {
            fs::remove_dir_all(&dirs[*id]).unwrap();
        }
        h.step(None);
        assert_eq!(h.scan_jobs.try_iter().count(), 1);
        let of = Registration {
            workspace_id: "here".into(),
            root: dirs["here"].clone(),
            revision: 0,
        };
        h.deliver_scan(of, snapshot_of(&dirs["here"], body));
        h.clock.advance(500);
        h.step(None);
        assert_eq!(
            h.scan_jobs.try_iter().count(),
            0,
            "20 ms of work, 980 ms of rest"
        );
        h.clock.advance(600);
        h.step(None);
        assert_eq!(h.scan_jobs.try_iter().count(), 1);
    });
}
