//! A busy workspace's scan request is served within a bound, however many
//! workspaces there are (issue #146). Compiled into the library's tests from
//! `src/daemon.rs`, as the coordinator's owner loop is private to it.

use super::owner::{Flow, Owner, Parts};
use super::*;
use crate::fs::core_scratch;
use crate::process::ProcessTable;
use crate::time::clock::Clock;
use langspan_core::{LivenessStatus, ProcessIdentity};
use proptest::prelude::*;
use std::cell::Cell;

/// The owner's step in this schedule, and the longest a scan takes.
const STEP_MS: u64 = 50;
const SCAN_MS: u64 = 300;
/// How long after a workspace's last scan a request for it may wait.
const URGENT_MS: u64 = 5_000;
/// How long workspaces are worked in without a pause, and how: the
/// milliseconds a scan takes, and those between prompts.
const BUSY_FOR_MS: u64 = 60_000;
const BUSY: [(u64, u64); 4] = [(10, 500), (50, 1_500), (100, 1_000), (300, 200)];
/// The most of the time that scans may take while workspaces are busy, in
/// percent: half for the busy ones, and the turns of all the others.
const BUSY_SHARE: u64 = 75;

struct ManualClock {
    base: Instant,
    ms: Cell<u64>,
}

impl Clock for ManualClock {
    fn instant(&self) -> Instant {
        self.base + Duration::from_millis(self.ms.get())
    }

    fn now_ms(&self) -> u64 {
        1_000_000 + self.ms.get()
    }
}

struct NoProcesses;

impl ProcessTable for NoProcesses {
    fn probe_all(&self, processes: &[ProcessIdentity]) -> Vec<LivenessStatus> {
        vec![LivenessStatus::Unknown; processes.len()]
    }
}

proptest! {
    #![proptest_config(core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_scan.txt"
        ),
        12,
    ))]

    #[test]
    fn a_prompted_workspace_is_scanned_within_a_bound_among_many(
        workspaces in 8..24_usize,
        prompts in prop::collection::vec((0..3_usize, 0..120_u64), 1..8),
        scan_ms in 0..=SCAN_MS,
        busy in prop::option::of(prop::sample::select(BUSY.to_vec())),
        busy_workspaces in prop::sample::select(vec![1_usize, 6]),
    ) {
        prompted(workspaces, prompts, scan_ms, busy, busy_workspaces)?;
    }
}

/// The most that scans may take of the time: those of 300 ms in six
/// workspaces prompted without a pause.
#[test]
fn six_workspaces_with_slow_scans_leave_time_for_everything_else() {
    prompted(8, vec![(0, 0)], 0, Some((300, 200)), 6).unwrap();
}

fn register(store: &mut Store, scratch: &std::path::Path, workspaces: usize) {
    for index in 0..workspaces {
        let root = scratch.join(format!("w{index}"));
        std::fs::create_dir(&root).unwrap();
        for (id, command) in [
            (
                format!("w{index}"),
                Command::WorkspaceRegister {
                    workspace_id: format!("w{index}"),
                    root: root.to_str().unwrap().into(),
                },
            ),
            (
                format!("s{index}"),
                Command::SessionRegister {
                    session_id: format!("s{index}"),
                    workspace_id: format!("w{index}"),
                    parent: None,
                    headless: false,
                },
            ),
        ] {
            let done = store.execute(&id, &command, &command, 1).unwrap();
            assert!(!matches!(done.outcome, Outcome::Error { .. }), "{id}");
        }
    }
}

fn prompted(
    workspaces: usize,
    prompts: Vec<(usize, u64)>,
    scan_ms: u64,
    busy: Option<(u64, u64)>,
    busy_workspaces: usize,
) -> Result<(), TestCaseError> {
    let scan_ms = busy.map_or(scan_ms, |(scan_ms, _)| scan_ms);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let scratch = core_scratch::Scratch::new();
    let directory = local::prepare_directory(&scratch.path().join("state")).unwrap();
    let anchor = directory.join("anchor");
    local::private_directory(&anchor).unwrap();
    let mut store = Store::open(&directory.join("state.sqlite3")).unwrap();
    register(&mut store, scratch.path(), workspaces);
    store.tap(notify::relevant);
    let clock = ManualClock {
        base: Instant::now(),
        ms: Cell::new(0),
    };
    let (owner_tx, _owner_rx) = mpsc::sync_channel::<Job>(64);
    let (scan_sender, scan_jobs) = mpsc::sync_channel(1);
    let (scan_result_tx, scan_results) = mpsc::sync_channel(1);
    let (promotion_tick, _promotion) = tokio::sync::watch::channel(());
    let (transfer_sender, _transfers) = mpsc::sync_channel(1);
    let (report_sender, _reports) = mpsc::sync_channel(1);
    let (check_sender, _checks) = mpsc::sync_channel(256);
    let (index_sender, _indexes) = mpsc::sync_channel(1);
    let (notice_sender, _notices) = mpsc::sync_channel(notify::QUEUE);
    let check_runs = auto_check::Runs::default();
    let parts = Parts {
        hub: Hub::start(&directory, &store).unwrap(),
        liveness_worker: LivenessWorker::start(owner_tx.clone(), Arc::new(NoProcesses)).unwrap(),
        workspace_reader: Reader::start(directory.clone(), owner_tx.clone()).unwrap(),
        wakes: crate::daemon::wake_worker::start(
            owner_tx.clone(),
            directory.clone(),
            check_runs.clone(),
        )
        .unwrap(),
        store,
        database: directory.join("state.sqlite3"),
        graph_path: directory.join("graph.sqlite3"),
        directory: directory.clone(),
        transfer_sender,
        report_sender,
        check_sender,
        scan_sender,
        scan_results,
        index_sender,
        promotion_tick,
        notice_sender,
        asked_to_stop: AskedToStop::default(),
        anchor: StateAnchor::of(&anchor).unwrap(),
        idle_limit: None,
        slots: Arc::new(Semaphore::new(8)),
        held: Arc::new(Semaphore::new(MAX_HELD)),
        max_clients: 8,
        activity: Activity::new(),
        check_runs,
        write_counts: auto_check::WriteCounts::default(),
        retention_days: None,
        handoff_after: Duration::from_secs(60),
        link_epochs: Default::default(),
    };
    let mut owner = Owner::start(parts, &clock);

    let mut due: Vec<(u64, usize)> = Vec::new();
    let mut at = 0;
    for (workspace, gap) in prompts {
        at += gap;
        due.push((at * STEP_MS, workspace));
    }
    if let Some((_, every)) = busy {
        let prompts = usize::try_from(BUSY_FOR_MS / every).unwrap();
        due.extend((0..prompts).map(|n| (n as u64 * every, n % busy_workspaces)));
        due.sort_unstable();
    }
    let mut scanned = std::collections::BTreeSet::new();
    let mut scans = 0;
    let wait_since_own_last_scan = URGENT_MS;
    let bound = wait_since_own_last_scan + 4 * (SCAN_MS + 3 * STEP_MS);
    let mut unserved: Vec<(u64, usize)> = Vec::new();
    let mut running: Option<(u64, Registration)> = None;
    let mut asked = due.into_iter().peekable();
    while asked.peek().is_some() || !unserved.is_empty() {
        let now = clock.ms.get();
        if let Some((_, of)) = running.take_if(|(ends, _)| *ends <= now) {
            let snapshot = Err("no snapshot in this schedule".into());
            let took = Duration::from_millis(scan_ms);
            scan_result_tx
                .try_send(ScanResult { of, snapshot, took })
                .unwrap();
        }
        let job = asked.next_if(|(at, _)| *at <= now).map(|(_, workspace)| {
            unserved.push((now, workspace));
            let prompt = Command::SessionPrompt {
                session_id: format!("s{workspace}"),
                summary: "work".into(),
                line_digests: Vec::new(),
            };
            let (reply, _) = oneshot::channel();
            Job::new(Request::new(format!("prompt-{now}"), prompt), reply)
        });
        prop_assert_eq!(owner.step(&clock, job), Flow::Continue);
        if let Ok((of, _)) = scan_jobs.try_recv() {
            unserved.retain(|(_, workspace)| of.workspace_id != format!("w{workspace}"));
            scanned.insert(of.workspace_id.clone());
            scans += 1;
            running = Some((now + scan_ms, of));
        }
        for (since, workspace) in &unserved {
            prop_assert!(
                now - since <= bound,
                "w{} asked for a scan at {} ms and had none by {} ms, among {}",
                workspace,
                since,
                now,
                workspaces
            );
        }
        clock.ms.set(now + STEP_MS);
    }
    prop_assert!(
        busy.is_none() || scanned.len() == workspaces,
        "only {:?} of {} workspaces had a scan while w0 was busy",
        scanned,
        workspaces
    );
    let spent = scans * scan_ms;
    prop_assert!(
        busy.is_none() || spent * 100 <= clock.ms.get() * BUSY_SHARE,
        "scans took {} of {} ms with {} busy workspaces",
        spent,
        clock.ms.get(),
        busy_workspaces
    );
    Ok(())
}
