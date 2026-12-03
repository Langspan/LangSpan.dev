//! This repository's landing gate runs every check CI runs on a pull
//! request (issue #725, ADR 0054). On 28 November 2026 each check CI had
//! and landing lacked let a failure onto the integration branch for hours.
//!
//! The workflows and the gate are read as text, so this needs no build,
//! process or network: every command a pull-request workflow runs that
//! starts like a check must appear in `scripts/land-gate.sh`, or be listed
//! below as covered another way or as no check at all, with the reason.

use std::fs;

/// The starts of a workflow command that runs a check or a build.
const CHECK_STARTS: &[&str] = &[
    "cargo ",
    "sh scripts/",
    "bash scripts/",
    "bash \"$ORACLE_RUNNER\"",
    "python3 -I -B scripts/",
    "node --test",
    "npx ",
    "npm ",
    "pipx run ",
];

/// A pull-request command the gate does not run as written: either the text
/// the gate runs instead, or `None` and why nothing in the gate is needed.
const NOT_AS_WRITTEN: &[(&str, Option<&str>, &str)] = &[
    (
        "python3 -I -B scripts/content-check.py --text-env PR_TITLE --text-env PR_BODY .",
        Some("python3 -I -B scripts/content-check.py ."),
        "a landing has no pull-request title or body; the tree is checked the same",
    ),
    (
        "pipx run --spec zizmor==1.33.1 zizmor --format github .",
        Some("zizmor --offline ."),
        "the online audits need CI's token, which a landing never reads",
    ),
    (
        "cargo nextest run --locked --profile ci --test benchmark_harness",
        None,
        "bench.yml only; the merge queue and the gate skip the dry runs (LANGSPAN_BENCH_DRY_RUNS=skip)",
    ),
    (
        "cargo build --locked --bin langspan",
        Some("LANGSPAN_CHECK_LANE=build"),
        "the build lane links langspan; the TypeScript step reuses that binary",
    ),
    (
        "bash scripts/ci-changes.sh",
        None,
        "picks which CI jobs a change needs; the gate runs all of them",
    ),
    (
        "bash scripts/install-ci-tools.sh",
        None,
        "installs CI's tools",
    ),
    (
        "bash scripts/ci-cache-prune.sh",
        None,
        "trims CI's build cache",
    ),
    (
        "python3 -I -B scripts/flaky-tests.py",
        None,
        "names tests that passed on a retry; the gate never retries",
    ),
    (
        "python3 -I -B scripts/slow-tests.py",
        None,
        "the test shards run off pull requests only",
    ),
    (
        "bash scripts/ci-shard-results.sh",
        None,
        "the test shards run off pull requests only",
    ),
    (
        "python3 -I -B scripts/ci-main-red.py",
        None,
        "reports a red main, on pushes only",
    ),
    (
        "cargo clippy --locked -p langspan-windows",
        None,
        "Windows only (windows.yml): the crate is empty where the gate runs, and the gate's workspace lint covers that",
    ),
    (
        "cargo test --locked --workspace --no-fail-fast",
        None,
        "Windows only (windows.yml): the gate's own test run covers the workspace on its platform",
    ),
    (
        "cargo build --locked --workspace",
        None,
        "Windows only (windows.yml): the gate's test run builds every crate of the workspace on its platform",
    ),
    (
        "cargo test --locked -p langspan-windows -p langspan-core -p langspan-graph",
        None,
        "Windows only (windows.yml): langspan-windows is empty where the gate runs, and the gate's own tests cover the other two",
    ),
    (
        "cargo test --locked -p langspan --test windows_coordinator",
        None,
        "Windows only (windows.yml): the test is #![cfg(windows)], empty where the gate runs",
    ),
    (
        "bash scripts/coverage.sh",
        None,
        "measured every night; a pull request runs it only when the coverage scripts change",
    ),
];

/// Whitespace runs as one space, so line breaks and indentation don't count.
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a workflow's `on:` block names `pull_request`.
fn on_pull_request(workflow: &str) -> bool {
    let mut on = false;
    for line in workflow.lines() {
        if line.starts_with("on:") {
            on = true;
        } else if on && !line.is_empty() && !line.starts_with([' ', '#']) {
            return false;
        } else if on && line.starts_with("  pull_request:") {
            return true;
        }
    }
    false
}

/// Every command a workflow's `run:` keys run, one per line, a block's
/// lines included.
fn commands(workflow: &str) -> Vec<String> {
    let lines: Vec<&str> = workflow.lines().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(line) = lines.get(at) {
        at += 1;
        let body = line.trim_start().trim_start_matches("- ");
        let Some(value) = body.strip_prefix("run:") else {
            continue;
        };
        let value = value.trim();
        if value != "|" && value != ">" {
            out.push(value.to_owned());
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        while let Some(next) = lines.get(at) {
            if !next.trim().is_empty() && next.len() - next.trim_start().len() <= indent {
                break;
            }
            out.push(next.trim().to_owned());
            at += 1;
        }
    }
    out
}

#[test]
fn the_landing_gate_runs_every_check_ci_runs_on_a_pull_request() {
    let config = fs::read_to_string(".langspan/land.json").unwrap();
    assert!(
        squeeze(&config).contains(r#""gate": ["sh", "scripts/land-gate.sh"]"#),
        "this test reads scripts/land-gate.sh as the gate; .langspan/land.json names another: {config}"
    );
    let gate = squeeze(&fs::read_to_string("scripts/land-gate.sh").unwrap());
    let mut seen = 0;
    let mut missing = Vec::new();
    for entry in fs::read_dir(".github/workflows").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "yml") {
            continue;
        }
        let workflow = fs::read_to_string(&path).unwrap();
        if !on_pull_request(&workflow) {
            continue;
        }
        for command in commands(&workflow) {
            let command = squeeze(&command);
            if !CHECK_STARTS.iter().any(|start| command.starts_with(start)) {
                continue;
            }
            seen += 1;
            let covered = match NOT_AS_WRITTEN
                .iter()
                .find(|(start, ..)| command.starts_with(start))
            {
                Some((_, Some(instead), _)) => gate.contains(instead),
                Some((_, None, _)) => true,
                None => gate.contains(&command),
            };
            if !covered {
                missing.push(format!("{}: {command}", path.display()));
            }
        }
    }
    // The workflows were read: check.sh, the TypeScript client, the
    // content check and zizmor, at least.
    assert!(seen >= 10, "only {seen} check commands in the workflows");
    assert!(
        missing.is_empty(),
        "scripts/land-gate.sh lacks what CI runs on a pull request; add it to the gate, or list it in NOT_AS_WRITTEN with the reason:\n{}",
        missing.join("\n")
    );
}

/// CI's full lane as the gate runs it (ADR 0061): build once, skip dry runs,
/// parallel time shards, then leftovers. Each setting is given, so a value
/// the landing inherits cannot narrow the lane.
const BUILD_LANE: &str = "LANGSPAN_CHECK_LANE=build";
const SHARD_LANE: &str = "LANGSPAN_CHECK_LANE=shard";
const SKIP_DRY_RUNS: &str = "LANGSPAN_BENCH_DRY_RUNS=skip";
const TIME_SHARDS: &str = "time:$k/$shards";

#[test]
fn the_landing_gate_runs_ci_s_full_lane_not_only_the_pull_request_lane() {
    // 28 and 29 November 2026: tests only the full lane (the merge queue
    // and main) runs got past a gate that ran the fast lane, and blocked
    // every merge into main until someone fixed them.
    // A line continued with a backslash reads as one line.
    let gate = fs::read_to_string("scripts/land-gate.sh").unwrap();
    let gate = squeeze(&gate.replace("\\\n", " "));
    assert!(
        gate.contains(BUILD_LANE),
        "scripts/land-gate.sh must set `{BUILD_LANE}`"
    );
    assert!(
        gate.contains(SHARD_LANE),
        "scripts/land-gate.sh must set `{SHARD_LANE}`"
    );
    assert!(
        gate.contains(SKIP_DRY_RUNS),
        "scripts/land-gate.sh must set `{SKIP_DRY_RUNS}` as CI's merge queue does"
    );
    assert!(
        gate.contains(TIME_SHARDS),
        "scripts/land-gate.sh must partition tests as `{TIME_SHARDS}`"
    );
    assert!(
        gate.contains("LANGSPAN_CHECK_LANE=leftovers"),
        "scripts/land-gate.sh must sweep leftover processes once after the shards"
    );
    assert!(
        !gate.contains("LANGSPAN_CHECK_LANE=fast"),
        "the gate sets LANGSPAN_CHECK_LANE=fast"
    );
    // The full lane still builds the workspace's lint and archives tests.
    let check = squeeze(&fs::read_to_string("scripts/check.sh").unwrap());
    let suite = squeeze(&fs::read_to_string("scripts/test-foreign-home.sh").unwrap());
    assert!(check.contains("cargo clippy --workspace --all-targets --locked -- -D warnings"));
    assert!(check.contains(
        "LANGSPAN_CHECK_LANE is '$lane'; set it to fast, full, build, shard, lint or leftovers"
    ));
    assert!(suite.contains("cargo nextest run --workspace --locked --no-run"));
    assert!(suite.contains("LANGSPAN_TEST_EXTRACT_TO"));
}

#[test]
fn a_block_and_a_one_line_run_are_both_read() {
    let workflow = "on:\n  pull_request:\njobs:\n  a:\n    steps:\n      - run: cargo fmt\n      - name: b\n        run: |\n          npm ci\n          npx tsc\n      - uses: x\n";
    assert!(on_pull_request(workflow));
    assert_eq!(commands(workflow), ["cargo fmt", "npm ci", "npx tsc"]);
    assert!(!on_pull_request("on:\n  push:\njobs:\n  pull_request:\n"));
}
