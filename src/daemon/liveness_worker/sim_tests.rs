use super::*;
use crate::process::LISTING_TIMEOUT;
use crate::protocol::Request;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

const SEEDS: u64 = 24;
const QUEUE: usize = 16;
const STOP_WAIT: Duration = Duration::from_secs(1);
const HANG_GUARD: Duration = Duration::from_secs(10);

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

struct SimProcessTable {
    rng: Mutex<SplitMix64>,
    unknown_per_mille: u64,
    entered: mpsc::Sender<()>,
    gate: Mutex<mpsc::Receiver<()>>,
    virtual_ms: AtomicU64,
    owner_stall_ms: AtomicU64,
    answers: Mutex<BTreeMap<u32, LivenessStatus>>,
}

fn probe_cost_ms() -> u64 {
    u64::try_from((LISTING_TIMEOUT + STOP_WAIT).as_millis()).unwrap()
}

impl ProcessTable for SimProcessTable {
    fn probe_all(&self, processes: &[ProcessIdentity]) -> Vec<LivenessStatus> {
        self.virtual_ms.fetch_add(probe_cost_ms(), Ordering::SeqCst);
        if std::thread::current().name() == Some("langspan-liveness") {
            let _ = self.entered.send(());
            let _ = self.gate.lock().unwrap().recv();
        } else {
            self.owner_stall_ms
                .fetch_add(probe_cost_ms(), Ordering::SeqCst);
        }
        let mut rng = self.rng.lock().unwrap();
        let mut answers = self.answers.lock().unwrap();
        processes
            .iter()
            .map(|process| {
                let status = if rng.below(1000) < self.unknown_per_mille {
                    LivenessStatus::Unknown
                } else {
                    LivenessStatus::Alive
                };
                answers.insert(process.pid, status);
                status
            })
            .collect()
    }
}

fn observe(session_id: &str, pid: u32, status: LivenessStatus) -> Command {
    Command::ObserveSessionLiveness {
        session_id: session_id.into(),
        process: ProcessIdentity {
            pid,
            start_token: format!("tok-{pid}"),
        },
        status,
    }
}

fn execute(store: &mut Store, id: &str, command: Command, at_ms: u64) {
    let execution = store.execute(id, &command, &command, at_ms).unwrap();
    assert!(!matches!(execution.outcome, Outcome::Error { .. }), "{id}");
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Reach {
    newer: bool,
    refused: bool,
}

fn run_seed(seed: u64) -> Reach {
    let mut rng = SplitMix64(seed);
    let directory = TempDir(std::env::temp_dir().join(format!(
        "langspan-liveness-sim-{seed}-{}",
        std::process::id()
    )));
    let _ = std::fs::remove_dir_all(&directory.0);
    std::fs::create_dir(&directory.0).unwrap();
    let mut store = Store::open(&directory.0.join("store.sqlite")).unwrap();
    let register = Command::WorkspaceRegister {
        workspace_id: "work".into(),
        root: "/work".into(),
    };
    execute(&mut store, "ws", register, 1);
    let sessions = 1 + rng.below(4) as u32;
    for index in 0..sessions {
        let session_id = format!("s{index}");
        let register = Command::SessionRegister {
            session_id: session_id.clone(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        };
        execute(&mut store, &format!("reg-{index}"), register, 1);
        let alive = observe(&session_id, 1000 + index, LivenessStatus::Alive);
        execute(&mut store, &format!("live-{index}"), alive, 1);
    }

    let (entered, entered_rx) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let table = Arc::new(SimProcessTable {
        rng: Mutex::new(SplitMix64(rng.next())),
        unknown_per_mille: rng.below(1000),
        entered,
        gate: Mutex::new(gate),
        virtual_ms: AtomicU64::new(1),
        owner_stall_ms: AtomicU64::new(0),
        answers: Mutex::new(BTreeMap::new()),
    });
    let (owner_tx, owner_rx) = mpsc::sync_channel(64);
    let mut worker = Worker::start(owner_tx, table.clone()).unwrap();

    let mut after = None;
    worker.poll_periodic(store.state(), &mut after);
    assert!(worker.periodic_pending, "seed {seed}: no periodic batch");
    entered_rx
        .recv_timeout(HANG_GUARD)
        .unwrap_or_else(|error| panic!("seed {seed}: periodic probe never started: {error}"));

    let newer_at = table.virtual_ms.load(Ordering::SeqCst);
    let mut newer = BTreeMap::new();
    for index in 0..sessions {
        if rng.below(2) == 0 {
            let session_id = format!("s{index}");
            let exited = observe(&session_id, 1000 + index, LivenessStatus::Exited);
            execute(&mut store, &format!("exit-{index}"), exited, newer_at);
            newer.insert(session_id, newer_at);
        }
    }

    let requests = 1 + rng.below(40) as usize;
    let refusal: String = langspan_core::ErrorCode::CoordinationUnavailable.into();
    let (mut refused, mut answered, mut queued) = (0, 0, Vec::new());
    for index in 0..requests {
        let (reply, mut reply_rx) = oneshot::channel();
        let command = observe(
            &format!("r{index}"),
            2000 + index as u32,
            LivenessStatus::Unknown,
        );
        let job = unix::Job::new(Request::new(format!("req-{index}"), command), reply);
        match worker.dispatch(&mut store, job) {
            Some((_, Some(_))) => answered += 1,
            Some((_, None)) => panic!("seed {seed}: request {index} not prepared"),
            None => match reply_rx.try_recv() {
                Ok(response) => {
                    assert!(
                        matches!(&response.outcome, Outcome::Error { code, .. } if *code == refusal),
                        "seed {seed}: request {index} got {:?}",
                        response.outcome
                    );
                    refused += 1;
                }
                Err(oneshot::error::TryRecvError::Empty) => queued.push(reply_rx),
                Err(error) => panic!("seed {seed}: request {index} dropped: {error}"),
            },
        }
    }
    assert_eq!(
        table.owner_stall_ms.load(Ordering::SeqCst),
        0,
        "seed {seed}: a slow probe ran on the owner thread"
    );
    assert_eq!(refused, requests.saturating_sub(QUEUE), "seed {seed}");

    drop(release);
    for _ in 0..queued.len() {
        let job = owner_rx
            .recv_timeout(HANG_GUARD)
            .unwrap_or_else(|error| panic!("seed {seed}: queued request lost: {error}"));
        match worker.dispatch(&mut store, job) {
            Some((_, Some(_))) => answered += 1,
            _ => panic!("seed {seed}: probed request not answered"),
        }
    }
    assert_eq!(
        answered + refused,
        requests,
        "seed {seed}: a request was neither answered nor refused"
    );

    let deadline = Instant::now() + HANG_GUARD;
    while worker.periodic_pending {
        assert!(
            Instant::now() < deadline,
            "seed {seed}: periodic batch lost"
        );
        worker.drain_periodic(&mut store, table.virtual_ms.load(Ordering::SeqCst));
        std::thread::yield_now();
    }
    let answers = table.answers.lock().unwrap().clone();
    for index in 0..sessions {
        let session_id = format!("s{index}");
        let current = &store.state().session_liveness()[&session_id];
        match newer.get(&session_id) {
            Some(at) => {
                assert_eq!(current.status, LivenessStatus::Exited, "seed {seed}");
                assert_eq!(current.observed_at_ms, *at, "seed {seed}: stale batch won");
            }
            None => assert_eq!(current.status, answers[&(1000 + index)], "seed {seed}"),
        }
    }
    Reach {
        newer: !newer.is_empty(),
        refused: refused > 0,
    }
}

#[test]
fn slow_probe_never_stalls_owner_and_stale_batch_never_wins() {
    let mut reach = Vec::new();
    crate::time::run_dst_seeds(SEEDS, |seed| reach.push(run_seed(seed)));
    assert!(
        reach.iter().any(|seed| seed.newer),
        "no seed raced newer evidence"
    );
    assert!(
        reach.iter().any(|seed| seed.refused),
        "no seed filled the queue"
    );
}
