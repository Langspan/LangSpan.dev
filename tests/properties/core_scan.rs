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

/// Runs the schedule: each prompt names a workspace and how many steps after
/// the one before it comes. Returns the workspaces scanned, in order.
fn schedule(
    workspaces: usize,
    prompts: Vec<(usize, u64)>,
    scan_ms: u64,
) -> Result<Vec<String>, TestCaseError> {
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
    for index in 0..workspaces {
        let root = scratch.path().join(format!("w{index}"));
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
    let mut scans = Vec::new();

    let mut due: Vec<(u64, usize)> = Vec::new();
    let mut at = 0;
    for (workspace, gap) in prompts {
        at += gap;
        due.push((at * STEP_MS, workspace));
    }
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
            scans.push(of.workspace_id.clone());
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
    Ok(scans)
}

/// One checkout an agent works in all the time must not keep the coordinator
/// from the others, which it learns about in turn.
#[test]
fn a_busy_workspace_leaves_the_others_their_turn() {
    for (scan_ms, steps) in [(10, 10), (50, 30), (100, 20), (300, 4)] {
        let prompts = vec![(0, steps); usize::try_from(60_000 / (steps * STEP_MS)).unwrap()];
        let scans = schedule(8, prompts, scan_ms).unwrap();
        for index in 1..8 {
            let turns = scans
                .iter()
                .filter(|id| **id == format!("w{index}"))
                .count();
            assert!(
                turns >= 3,
                "w{index} had {turns} turns in a minute, scans of {scan_ms} ms"
            );
        }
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
    ) {
        schedule(workspaces, prompts, scan_ms)?;
    }
}
