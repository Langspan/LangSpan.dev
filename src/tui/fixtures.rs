use langspan_core::StateSummary;

use super::model::{Bucket, Fixture, Proof, Relation, State, Wait, Worker};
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
        session: format!("{name}.{id}"),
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
        retry_after_ms: 1200,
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
        live: Default::default(),
    }
}

pub fn fixture_with_summary(
    name: &'static str,
    summary: StateSummary,
    workers: Vec<Worker>,
) -> Fixture {
    let tokens_per_min = workers.iter().map(|w| w.tokens_per_min).sum();
    let conflicts = workers.iter().filter(|w| w.wait.is_some()).count() as u32;
    Fixture {
        name,
        landed_earlier: summary.shipped_today.saturating_sub(summary.settled) as usize,
        past_collisions: summary.collisions_avoided_today.saturating_sub(conflicts) as usize,
        detected: [true; 4],
        history: HISTORY_PCT.map(|p| p * tokens_per_min as u64 / 100),
        broken_builds: summary.broken_builds_today as usize,
        cap_percent: summary.usage_pct.unwrap_or(0).min(100),
        workers,
        tokens_per_min,
        summary,
        notice: None,
    }
}

pub fn fixture(
    name: &'static str,
    cap_percent: u8,
    shipped_today: usize,
    broken_builds: usize,
    workers: Vec<Worker>,
) -> Fixture {
    let past_collisions = usize::from(name == "steady-swarm") * 3;
    let conflicts = workers.iter().filter(|w| w.wait.is_some()).count();
    let mut summary = StateSummary {
        collisions_avoided_today: (past_collisions + conflicts) as u32,
        shipped_today: shipped_today as u32,
        broken_builds_today: broken_builds as u32,
        usage_pct: Some(cap_percent.min(100)),
        ..StateSummary::default()
    };
    for worker in &workers {
        match worker.state.bucket() {
            Bucket::Active => summary.active += 1,
            Bucket::Waiting => summary.waiting += 1,
            Bucket::NeedsYou => summary.needs_human += 1,
            Bucket::Settled => summary.settled += 1,
            Bucket::Snoozed => summary.snoozed += 1,
        }
    }
    summary.total = summary.active + summary.waiting + summary.needs_human;
    fixture_with_summary(name, summary, workers)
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

fn steady_workers() -> Vec<Worker> {
    vec![
        worker(0, 0, Moving, 1, 3400),
        worker(1, 1, Moving, 5, 8700),
        worker(2, 2, Moving, 3, 6600),
        worker(3, 3, Moving, 2, 5800),
        worker(4, 4, Moving, 1, 6500),
        worker(5, 4, Soaking, 16, 0),
        worker(6, 4, Settled, 22, 0),
        worker(7, 4, Settled, 41, 0),
        worker(8, 4, Settled, 52, 0),
    ]
}

fn bad_day_workers() -> Vec<Worker> {
    let mut bad_3 = waiting_on(
        worker(3, 1, Waiting, 3, 400),
        9,
        Relation::Uses("Path"),
        None,
    );
    bad_3.switching_owner = true;
    vec![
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
    ]
}

fn overflow_workers() -> Vec<Worker> {
    let long_file = "crates/langspan-core/src/admission/dependencies/worker_changes.rs";
    let mut owner_2 = worker(2, 1, Moving, 5, 4100);
    owner_2.file = long_file;
    let mut workers = vec![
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
    for (i, w) in workers.iter_mut().enumerate() {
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
    workers
}

pub fn all() -> Vec<Fixture> {
    vec![
        fixture_with_summary(
            "empty",
            StateSummary {
                usage_pct: Some(0),
                ..StateSummary::default()
            },
            Vec::new(),
        ),
        fixture_with_summary(
            "single",
            StateSummary {
                active: 1,
                total: 1,
                shipped_today: 1,
                usage_pct: Some(8),
                ..StateSummary::default()
            },
            vec![worker(0, 1, Moving, 3, 4100)],
        ),
        fixture_with_summary(
            "steady-swarm",
            StateSummary {
                active: 5,
                total: 5,
                settled: 3,
                snoozed: 1,
                collisions_avoided_today: 3,
                shipped_today: 14,
                usage_pct: Some(42),
                ..StateSummary::default()
            },
            steady_workers(),
        ),
        fixture_with_summary(
            "bad-day",
            StateSummary {
                active: 5,
                waiting: 4,
                needs_human: 3,
                total: 12,
                collisions_avoided_today: 4,
                shipped_today: 5,
                broken_builds_today: 1,
                usage_pct: Some(91),
                ..StateSummary::default()
            },
            bad_day_workers(),
        ),
        fixture_with_summary(
            "overflow-stress",
            StateSummary {
                active: 2,
                waiting: 1,
                needs_human: 3,
                total: 6,
                collisions_avoided_today: 1,
                shipped_today: 2,
                broken_builds_today: 1,
                usage_pct: Some(57),
                ..StateSummary::default()
            },
            overflow_workers(),
        ),
        fixture_with_summary(
            "first-run",
            StateSummary {
                usage_pct: Some(0),
                ..StateSummary::default()
            },
            Vec::new(),
        ),
    ]
}
