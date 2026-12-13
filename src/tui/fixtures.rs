use super::model::{Fixture, Proof, Relation, State, Wait, Worker};
use State::*;

const NAMES: [&str; 12] = [
    "ash", "elm", "fir", "ivy", "oak", "rye", "yew", "bay", "ash-2", "elm-2", "fir-2", "ivy-2",
];

const BRANCHES: [&str; 12] = [
    "fix/1511-text-file-busy",
    "perf/graph-walk",
    "fix/model-roundtrip",
    "ci/windows-retry",
    "fix/train-order",
    "ci/train-releases-soaked-commit",
    "fix/lease-renew",
    "fix/queue-wakeup",
    "feat/check-receipt",
    "fix/session-label",
    "perf/index-scan",
    "fix/brief-order",
];

const FILES: [&str; 12] = [
    "core/clock.rs",
    "cli/status.rs",
    "graph/walk.rs",
    "windows/retry.rs",
    "queue/train.rs",
    "ci/checks.rs",
    "graph/index.rs",
    "models/read.rs",
    "models/write.rs",
    "windows/path.rs",
    "graph/edges.rs",
    "queue/next.rs",
];

const HISTORY_PCT: [u64; 24] = [
    32, 40, 39, 44, 48, 43, 55, 57, 53, 65, 62, 71, 69, 73, 80, 76, 83, 81, 85, 92, 88, 95, 97, 100,
];

pub fn worker(id: usize, stage: usize, state: State, minutes: usize, burn: usize) -> Worker {
    let name = NAMES.get(id).copied().unwrap_or("worker");
    let branch = BRANCHES.get(id).copied().unwrap_or("work/task");
    let file = FILES.get(id).copied().unwrap_or("src/lib.rs");
    Worker {
        name,
        harness: id % 5,
        branch: branch.into(),
        worktree: format!("/private/var/tmp/lsd/{name}-{}", 1505 + id),
        stage,
        state,
        minutes_in_stage: minutes,
        tokens_per_min: burn,
        file,
        symbol: match id {
            0 => Some("UnixMs"),
            9 => Some("Path"),
            _ => None,
        },
        wait: None,
        switching_owner: false,
        door: if state == Hold { "ONE-WAY" } else { "TWO-WAY" },
        blast_radius: if state == Hold {
            "changes how builds ship"
        } else {
            "local crate"
        },
        files_touched: id % 4 + 1,
        proofs: vec![
            Proof {
                command: "cargo fmt --check",
                passed: true,
            },
            Proof {
                command: "cargo test --lib",
                passed: state != Failed,
            },
        ],
        error: match state {
            Hold => Some("approve promotion".into()),
            Stalled => Some("No progress since 14:44Z".into()),
            Failed => Some("Saved model changed when reopened".into()),
            Soaking => Some("0.59.3-next.20261213145851.830a203 until 15:23Z".into()),
            _ => None,
        },
        pr_title: None,
        pr: Some(1505 + id as u32),
    }
}

pub fn fixture(
    name: &'static str,
    cap_percent: u8,
    landed_earlier: usize,
    broken_builds: usize,
    workers: Vec<Worker>,
) -> Fixture {
    let tokens_per_min = workers.iter().map(|w| w.tokens_per_min).sum();
    Fixture {
        name,
        landed_earlier,
        past_collisions: usize::from(name == "steady-swarm") * 3,
        detected: [true; 5],
        history: HISTORY_PCT.map(|p| p * tokens_per_min as u64 / 100),
        broken_builds,
        cap_percent,
        workers,
        tokens_per_min,
    }
}

fn waiting_on(
    mut worker: Worker,
    owner: usize,
    relation: Relation,
    same_file: Option<&'static str>,
) -> Worker {
    if let Some(file) = same_file {
        worker.file = file;
    }
    worker.wait = Some(Wait { owner, relation });
    worker
}

pub fn all() -> Vec<Fixture> {
    let steady = vec![
        worker(0, 0, Moving, 1, 3400),
        worker(1, 1, Moving, 5, 8700),
        worker(2, 2, Moving, 3, 6600),
        worker(3, 3, Moving, 2, 5800),
        worker(4, 4, Moving, 1, 6500),
        worker(5, 4, Soaking, 16, 0),
        worker(6, 4, Settled, 22, 0),
        worker(7, 4, Settled, 41, 0),
        worker(8, 4, Settled, 52, 0),
    ];

    let mut bad_3 = waiting_on(
        worker(3, 1, Waiting, 3, 400),
        9,
        Relation::Uses("Path"),
        None,
    );
    bad_3.switching_owner = true;
    let bad = vec![
        worker(0, 1, Moving, 6, 8000),
        waiting_on(
            worker(1, 0, Waiting, 9, 0),
            0,
            Relation::Uses("UnixMs"),
            None,
        ),
        waiting_on(
            worker(2, 0, Waiting, 8, 0),
            0,
            Relation::SameFile,
            Some("core/clock.rs"),
        ),
        bad_3,
        worker(4, 4, Hold, 7, 0),
        worker(5, 3, Stalled, 18, 14800),
        worker(6, 2, Moving, 3, 3700),
        worker(7, 3, Failed, 4, 100),
        worker(8, 2, Moving, 1, 2200),
        worker(9, 0, Moving, 2, 1500),
        worker(10, 1, Moving, 4, 3700),
        waiting_on(
            worker(11, 4, Waiting, 2, 0),
            4,
            Relation::SameFile,
            Some("queue/train.rs"),
        ),
    ];

    let long_file = "crates/langspan-core/src/admission/dependencies/worker_changes.rs";
    let mut owner_2 = worker(2, 1, Moving, 5, 4100);
    owner_2.file = long_file;
    let mut overflow_workers = vec![
        worker(0, 3, Failed, 11, 9200),
        waiting_on(
            worker(1, 0, Waiting, 8, 0),
            2,
            Relation::SameFile,
            Some(long_file),
        ),
        owner_2,
        worker(3, 2, Stalled, 18, 8700),
        worker(4, 4, Hold, 7, 0),
        worker(5, 1, Moving, 2, 3200),
    ];
    for (i, w) in overflow_workers.iter_mut().enumerate() {
        let issue = 1511 + i;
        w.branch = format!(
            "fix/{issue}-{}",
            "preserve-release-verification-receipt-".repeat(3)
        )
        .chars()
        .take(90)
        .collect();
        w.pr_title = Some(
            format!(
                "Verify {issue} before promoting the signed release candidate and publishing its cross-platform verification receipt"
            )
            .chars()
            .take(90)
            .collect(),
        );
        w.worktree = format!(
            "/private/var/tmp/lsd/release-{}/candidate/integration/signed-artifacts/worktrees/fix-{issue}",
            w.name
        );
        if matches!(w.state, Failed | Stalled | Hold) {
            let reason = w.error.as_deref().unwrap_or("error");
            w.error = Some(format!("{reason} in {}", w.worktree));
        }
    }

    vec![
        fixture("empty", 0, 0, 0, Vec::new()),
        fixture("single", 8, 1, 0, vec![worker(0, 1, Moving, 3, 4100)]),
        fixture("steady-swarm", 42, 11, 0, steady),
        fixture("bad-day", 91, 5, 1, bad),
        fixture("overflow-stress", 57, 2, 1, overflow_workers),
        fixture("first-run", 0, 0, 0, Vec::new()),
    ]
}
