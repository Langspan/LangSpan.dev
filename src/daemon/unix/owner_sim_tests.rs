use super::owner::{Flow, Owner, Parts};
use super::*;
use crate::process::{LISTING_TIMEOUT, ProcessTable};
use crate::time::clock::Clock;
use langspan_core::{LivenessStatus, ProcessIdentity};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

const SEEDS: u64 = 24;
const QUEUE: usize = 16;
const STEP_BUDGET_MS: u64 = 100;
const STOP_WAIT: Duration = Duration::from_secs(1);
const HANG_GUARD: Duration = Duration::from_secs(10);
const MAX_STEPS: usize = 400;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

struct SimClock {
    base: Instant,
    ms: Arc<AtomicU64>,
}

impl SimClock {
    fn ms(&self) -> u64 {
        self.ms.load(Ordering::SeqCst)
    }

    fn at(&self, ms: u64) -> Instant {
        self.base + Duration::from_millis(ms)
    }
}

impl Clock for SimClock {
    fn instant(&self) -> Instant {
        self.at(self.ms())
    }

    fn now_ms(&self) -> u64 {
        1_000_000 + self.ms()
    }
}

struct SimProcessTable {
    rng: Mutex<SplitMix64>,
    unknown_per_mille: u64,
    entered: mpsc::Sender<()>,
    gate: Mutex<mpsc::Receiver<()>>,
    virtual_ms: Arc<AtomicU64>,
    ended: Arc<AtomicBool>,
}

impl ProcessTable for SimProcessTable {
    fn probe_all(&self, processes: &[ProcessIdentity]) -> Vec<LivenessStatus> {
        if std::thread::current().name() == Some("langspan-liveness") {
            let _ = self.entered.send(());
            let _ = self.gate.lock().unwrap().recv_timeout(HANG_GUARD);
        } else {
            let cost = u64::try_from((LISTING_TIMEOUT + STOP_WAIT).as_millis()).unwrap();
            self.virtual_ms.fetch_add(cost, Ordering::SeqCst);
        }
        let mut rng = self.rng.lock().unwrap();
        processes
            .iter()
            .map(|_| {
                if self.ended.load(Ordering::SeqCst) {
                    LivenessStatus::Exited
                } else if rng.below(1000) < self.unknown_per_mille {
                    LivenessStatus::Unknown
                } else {
                    LivenessStatus::Alive
                }
            })
            .collect()
    }
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Signal,
    Removed,
    Idle,
}

impl Ending {
    fn name(self) -> &'static str {
        match self {
            Ending::Signal => "a signal",
            Ending::Removed => "a removed state directory",
            Ending::Idle => "the idle limit",
        }
    }
}

struct Sim {
    seed: u64,
    rng: SplitMix64,
    clock: SimClock,
    owner: Owner,
    scan_jobs: mpsc::Receiver<scan_worker::ScanJob>,
    scan_results: mpsc::SyncSender<ScanResult>,
    scan_reply_at: Option<(u64, Registration)>,
    next_liveness: u64,
    next_scan: u64,
    next_watch: u64,
    scan_pending: bool,
    scan_began: u64,
    scan_every: u64,
    scans: usize,
}

impl Sim {
    fn step(&mut self, job: Option<Job>) -> Flow {
        let seed = self.seed;
        let delta = self.rng.below(400);
        let now = self.clock.ms.fetch_add(delta, Ordering::SeqCst) + delta;
        if let Some((_, of)) = self.scan_reply_at.take_if(|(at, _)| *at <= now) {
            let failed = Err("sim scan failed".into());
            let took = Duration::from_millis(now - self.scan_began);
            self.scan_results
                .try_send(ScanResult {
                    of,
                    snapshot: failed,
                    took,
                })
                .unwrap();
            self.scan_pending = false;
            let turn = rest_after(took, 49, Duration::from_millis(self.scan_every));
            let rest = turn.max((took * 4).min(Duration::from_secs(30)));
            let quiet = Duration::from_millis(self.scan_began) / 4;
            let rest = rest.max(quiet.min(Duration::from_secs(30).max(took * 9)));
            self.next_scan = now + u64::try_from(rest.as_millis()).unwrap();
        }
        let due = self.owner.next_liveness;
        let flow = self.owner.step(&self.clock, job);
        let spent = self.clock.ms() - now;
        assert!(
            spent <= STEP_BUDGET_MS,
            "seed {seed}: a step at {now} ms took {spent} virtual ms"
        );
        let ticked = self.owner.next_liveness != due;
        assert_eq!(
            ticked,
            now >= self.next_liveness,
            "seed {seed}: periodic tick at {now} ms, scheduled for {} ms",
            self.next_liveness
        );
        if ticked {
            self.next_liveness = now + 1000;
        }
        if now >= self.next_watch {
            self.next_watch = now + WATCH_EVERY.as_millis() as u64;
        }
        if matches!(flow, Flow::Stop { .. }) {
            return flow;
        }
        let scanned = self.scan_jobs.try_recv().ok();
        let due = !self.scan_pending && now >= self.next_scan;
        let live = langspan_core::live_workspaces(self.owner.parts.store.state());
        let expected = due && !live.is_empty();
        assert_eq!(
            scanned.is_some(),
            expected,
            "seed {seed}: scan at {now} ms, scheduled for {} ms",
            self.next_scan
        );
        if due {
            self.scan_began = now;
            self.next_scan = now + self.scan_every;
        }
        if let Some((of, _)) = scanned {
            self.scan_pending = true;
            self.scans += 1;
            self.scan_reply_at = Some((now + self.rng.below(3000), of));
        }
        flow
    }

    fn continues(&mut self, job: Option<Job>) {
        let flow = self.step(job);
        assert_eq!(flow, Flow::Continue, "seed {}: stopped early", self.seed);
    }
}

fn execute(store: &mut Store, id: &str, command: Command) {
    let execution = store.execute(id, &command, &command, 1).unwrap();
    assert!(!matches!(execution.outcome, Outcome::Error { .. }), "{id}");
}

fn request(id: String, command: Command) -> (Job, oneshot::Receiver<Response>) {
    let (reply, answer) = oneshot::channel();
    (Job::new(Request::new(id, command), reply), answer)
}

fn refused(response: &Response) -> bool {
    let unavailable: String = ErrorCode::CoordinationUnavailable.into();
    matches!(&response.outcome, Outcome::Error { code, .. } if *code == unavailable)
}

struct Reach {
    ending: Ending,
    refused: bool,
    probed: bool,
    rescanned: bool,
}

fn run_seed(seed: u64) -> Reach {
    let mut rng = SplitMix64(seed);
    let root = TempDir(
        std::env::temp_dir().join(format!("langspan-owner-sim-{seed}-{}", std::process::id())),
    );
    let _ = std::fs::remove_dir_all(&root.0);
    let directory = local::prepare_directory(&root.0).unwrap();
    let workspace = directory.join("work");
    std::fs::create_dir(&workspace).unwrap();
    let anchor_path = directory.join("anchor");
    local::private_directory(&anchor_path).unwrap();
    let mut store = Store::open(&directory.join("state.sqlite3")).unwrap();
    let register = Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: workspace.display().to_string(),
    };
    execute(&mut store, "ws", register);
    for index in 0..1 + rng.below(4) as u32 {
        let session_id = format!("s{index}");
        let register = Command::SessionRegister {
            session_id: session_id.clone(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        };
        execute(&mut store, &format!("reg-{index}"), register);
        let alive = Command::ObserveSessionLiveness {
            session_id,
            process: ProcessIdentity {
                pid: 1000 + index,
                start_token: format!("tok-{index}"),
            },
            status: LivenessStatus::Alive,
        };
        execute(&mut store, &format!("live-{index}"), alive);
    }

    let ending = [Ending::Signal, Ending::Removed, Ending::Idle][rng.below(3) as usize];
    let idle_limit = Duration::from_millis(2000 + rng.below(4000));
    let virtual_ms = Arc::new(AtomicU64::new(0));
    let clock = SimClock {
        base: Instant::now(),
        ms: virtual_ms.clone(),
    };
    let (entered, entered_rx) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let agents_ended = Arc::new(AtomicBool::new(false));
    let table = Arc::new(SimProcessTable {
        rng: Mutex::new(SplitMix64(rng.next())),
        unknown_per_mille: rng.below(1000),
        entered,
        gate: Mutex::new(gate),
        virtual_ms,
        ended: agents_ended.clone(),
    });
    let (owner_tx, owner_rx) = mpsc::sync_channel::<Job>(64);
    let (scan_sender, scan_jobs) = mpsc::sync_channel(1);
    let (scan_result_tx, scan_results) = mpsc::sync_channel(1);
    let (check_sender, _checks) = mpsc::sync_channel(256);
    let (index_sender, _indexes) = mpsc::sync_channel(1);
    let check_runs = auto_check::Runs::default();
    let asked_to_stop = AskedToStop::default();
    let max_clients = 8;
    let slots = Arc::new(Semaphore::new(max_clients));
    let activity = Activity(Arc::new(std::sync::Mutex::new(clock.at(0))));
    let parts = Parts {
        hub: Hub::start(&directory, &store).unwrap(),
        liveness_worker: LivenessWorker::start(owner_tx.clone(), table).unwrap(),
        workspace_reader: Reader::start(directory.clone(), owner_tx.clone()).unwrap(),
        store,
        database: directory.join("state.sqlite3"),
        graph_path: directory.join("graph.sqlite3"),
        directory: directory.clone(),
        check_sender,
        scan_sender,
        scan_results,
        index_sender,
        asked_to_stop: asked_to_stop.clone(),
        anchor: StateAnchor::of(&anchor_path).unwrap(),
        idle_limit: (ending == Ending::Idle).then_some(idle_limit),
        slots: slots.clone(),
        held: Arc::new(Semaphore::new(MAX_HELD)),
        max_clients,
        activity: activity.clone(),
        check_runs,
        write_counts: auto_check::WriteCounts::default(),
        retention_days: langspan_core::MIN_RETENTION_DAYS,
    };
    let connected = slots.clone().try_acquire_owned().unwrap();
    let mut sim = Sim {
        seed,
        rng,
        owner: Owner::start(parts, &clock),
        clock,
        scan_jobs,
        scan_results: scan_result_tx,
        scan_reply_at: None,
        next_liveness: 0,
        next_scan: 0,
        next_watch: WATCH_EVERY.as_millis() as u64,
        scan_pending: false,
        scan_began: 0,
        scan_every: scan_timing_of(
            crate::text::test_setting::var("LANGSPAN_TEST_SCAN_EVERY_MS")
                .ok()
                .as_deref(),
        )
        .0
        .as_millis() as u64,
        scans: 0,
    };

    sim.continues(None);
    entered_rx
        .recv_timeout(HANG_GUARD)
        .unwrap_or_else(|error| panic!("seed {seed}: periodic probe never started: {error}"));

    let mut pending = Vec::new();
    let (mut statuses, mut probes, mut refusals, mut answers) = (0, 0usize, 0, 0);
    for index in 0..8 + sim.rng.below(48) {
        let pick = sim.rng.below(4);
        let job = if pick == 0 {
            let (job, mut answer) = request(format!("status-{index}"), Command::Status);
            sim.continues(Some(job));
            let response = answer
                .try_recv()
                .unwrap_or_else(|error| panic!("seed {seed}: status {index}: {error}"));
            assert!(!refused(&response), "seed {seed}: status {index} refused");
            statuses += 1;
            answers += 1;
            continue;
        } else if pick < 3 {
            let observe = Command::ObserveSessionLiveness {
                session_id: format!("r{index}"),
                process: ProcessIdentity {
                    pid: 2000 + index as u32,
                    start_token: format!("tok-r{index}"),
                },
                status: LivenessStatus::Unknown,
            };
            let (job, answer) = request(format!("probe-{index}"), observe);
            pending.push(answer);
            probes += 1;
            Some(job)
        } else {
            None
        };
        sim.continues(job);
    }
    let mut queued = Vec::new();
    for mut answer in pending {
        match answer.try_recv() {
            Ok(response) => {
                assert!(
                    refused(&response),
                    "seed {seed}: answered past a held probe"
                );
                refusals += 1;
            }
            Err(oneshot::error::TryRecvError::Empty) => queued.push(answer),
            Err(error) => panic!("seed {seed}: a probe request was dropped: {error}"),
        }
    }
    assert_eq!(refusals, probes.saturating_sub(QUEUE), "seed {seed}");

    drop(release);
    for _ in 0..queued.len() {
        let job = owner_rx
            .recv_timeout(HANG_GUARD)
            .unwrap_or_else(|error| panic!("seed {seed}: a probed request was lost: {error}"));
        sim.continues(Some(job));
    }
    for mut answer in queued {
        let response = answer
            .try_recv()
            .unwrap_or_else(|error| panic!("seed {seed}: a probed request got no answer: {error}"));
        assert!(!refused(&response), "seed {seed}: refused after its probe");
        answers += 1;
    }
    assert_eq!(answers, statuses + probes - refusals, "seed {seed}");

    drop(connected);
    agents_ended.store(true, Ordering::SeqCst);
    let hang = Instant::now() + HANG_GUARD;
    while (sim.owner.parts.store.state().session_liveness().values())
        .any(|agent| agent.status != LivenessStatus::Exited)
    {
        assert!(Instant::now() < hang, "seed {seed}: an agent never ended");
        sim.continues(None);
        crate::process::bounded::wait_for_deadline(Instant::now() + Duration::from_millis(1));
    }
    let quiet_from = sim.clock.ms();
    *activity.0.lock().unwrap() = sim.clock.at(quiet_from);
    let expected = match ending {
        Ending::Signal => {
            let _ = asked_to_stop.set("SIGTERM");
            Flow::Stop {
                level: "info",
                reason: "signal",
                detail: "received SIGTERM".into(),
                code: 0,
            }
        }
        Ending::Removed => {
            std::fs::remove_dir(&anchor_path).unwrap();
            Flow::Stop {
                level: "warn",
                reason: "state_directory_removed",
                detail: format!("{} no longer exists", anchor_path.display()),
                code: 1,
            }
        }
        Ending::Idle => Flow::Stop {
            level: "info",
            reason: "idle",
            detail: format!("no client for {} ms", idle_limit.as_millis()),
            code: 0,
        },
    };
    for _ in 0..MAX_STEPS {
        let watch = sim.next_watch;
        let flow = sim.step(None);
        let now = sim.clock.ms();
        let due = match ending {
            Ending::Signal => true,
            Ending::Removed => now >= watch,
            Ending::Idle => now >= watch && now - quiet_from >= idle_limit.as_millis() as u64,
        };
        if due {
            assert_eq!(flow, expected, "seed {seed}: at {now} ms");
            return Reach {
                ending,
                refused: refusals > 0,
                probed: probes > refusals,
                rescanned: sim.scans > 1,
            };
        }
        assert_eq!(
            flow,
            Flow::Continue,
            "seed {seed}: stopped early at {now} ms"
        );
    }
    panic!("seed {seed}: no stop within {MAX_STEPS} steps");
}

#[test]
fn owner_steps_never_block_on_probes_and_stop_for_the_logged_reason() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let mut reach = Vec::new();
    crate::time::run_dst_seeds(SEEDS, |seed| reach.push(run_seed(seed)));
    for ending in [Ending::Signal, Ending::Removed, Ending::Idle] {
        assert!(
            reach.iter().any(|seed| seed.ending == ending),
            "no seed ended by {}",
            ending.name()
        );
    }
    assert!(
        reach.iter().any(|seed| seed.refused),
        "no seed filled the queue"
    );
    assert!(
        reach.iter().any(|seed| seed.probed),
        "no seed answered after a probe"
    );
    assert!(
        reach.iter().any(|seed| seed.rescanned),
        "no seed scanned twice"
    );
}
