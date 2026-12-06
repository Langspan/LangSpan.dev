//! The coordination benchmark harness in `benchmarks/coordination/`, run in
//! its dry-run mode through the `langspan` binary this checkout builds: real
//! Git clones and worktrees, real SQLite, a real coordinator on a Unix
//! socket, and real child processes. No model runs; the agent is the
//! harness's stand-in.
//!
//! The harness is Python (standard library only), so these tests need
//! `python3` 3.9 or later on `PATH`. Each Rust test runs one part of the
//! Python suite, so `cargo test` runs the parts in parallel.
//!
//! The dry runs (`dry_run_…`) are the slow part: 92 to 132 s each on macOS
//! (issue #286). check.yml, which the merge queue waits on, always sets
//! `LANGSPAN_BENCH_DRY_RUNS=skip`, so there the other tests here are the
//! harness's smoke test. `.github/workflows/bench.yml` runs the dry runs
//! when a change touches benchmark, briefing, hook or daemon code
//! (`scripts/ci-changes.sh` owns the list of paths) and every night on
//! `main`. Any other value, or none, runs them, so a local check always
//! does.

use std::ffi::OsStr;
use std::io::Write;
use std::process::Command;

const DRY_RUNS: &str = "LANGSPAN_BENCH_DRY_RUNS";

/// Only the exact value `skip` skips, so a misspelt value runs the dry runs.
fn dry_runs_skipped(value: Option<&OsStr>) -> bool {
    value == Some(OsStr::new("skip"))
}

/// One dry-run part of the driver's Python suite, unless CI said to skip it.
fn dry_run(filter: &str) {
    dry_run_suite("test_driver.py", filter);
}

/// One dry-run part of the Python suite PATTERN, unless CI said to skip it.
fn dry_run_suite(pattern: &str, filter: &str) {
    if dry_runs_skipped(std::env::var_os(DRY_RUNS).as_deref()) {
        // Written to stderr directly: the test harness keeps `eprintln!`
        // output of a passing test, and this line has to reach the CI log.
        let _ = writeln!(
            std::io::stderr(),
            "{filter}: skipped: no benchmark or briefing change ({DRY_RUNS}=skip)"
        );
        return;
    }
    python_suite(pattern, Some(filter));
}

fn python_suite(pattern: &str, filter: Option<&str>) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/benchmarks/coordination");
    let mut command = Command::new("python3");
    // -B: write no bytecode beside the harness.
    command.args(["-B", "-m", "unittest", "discover", "-s", dir, "-p", pattern]);
    if let Some(filter) = filter {
        command.args(["-k", filter]);
    }
    command.env("LANGSPAN_BENCH_LANGSPAN", env!("CARGO_BIN_EXE_langspan"));
    let output = command
        .output()
        .expect("the benchmark harness tests need python3 on PATH");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{report}");
    // A filter that matches nothing passes vacuously: insist something ran.
    assert!(!report.contains("Ran 0 tests"), "{report}");
}

#[test]
fn only_the_exact_value_skip_skips_the_dry_runs() {
    assert!(dry_runs_skipped(Some(OsStr::new("skip"))));
    for value in ["", "0", "1", "true", "SKIP", "skip ", "run"] {
        assert!(!dry_runs_skipped(Some(OsStr::new(value))), "{value:?}");
    }
    assert!(!dry_runs_skipped(None));
}

/// Every test in `test_driver.py` is selected by a test in this file, so
/// splitting a class for parallel runs cannot drop a test from the suite.
/// A filter here (`Some("…")` or `dry_run("…")`) selects, as unittest's
/// `-k` does, each `Class.test_name` it is a substring of. Reads the two
/// sources only: no process.
#[test]
fn every_driver_test_is_run_by_a_test_here() {
    let python = include_str!("../benchmarks/coordination/test_driver.py");
    let rust = include_str!("benchmark_harness.rs");
    let filters: Vec<&str> = ["Some(\"", "dry_run(\""]
        .iter()
        .flat_map(|call| rust.split(call).skip(1))
        .filter_map(|rest| rest.split('"').next())
        .filter(|filter| !filter.is_empty())
        .collect();
    let mut class = "";
    let mut unselected = Vec::new();
    for line in python.lines() {
        if let Some(rest) = line.strip_prefix("class ") {
            class = rest.split('(').next().unwrap_or(rest);
        } else if let Some(rest) = line.strip_prefix("    def test_") {
            let test = format!("{class}.test_{}", rest.split('(').next().unwrap_or(rest));
            if !filters.iter().any(|filter| test.contains(filter)) {
                unselected.push(test);
            }
        }
    }
    assert!(
        unselected.is_empty(),
        "no test in tests/benchmark_harness.rs runs: {unselected:?}"
    );
}

#[test]
fn runner_mechanics() {
    python_suite("test_runner.py", Some("RunnerTests"));
}

// The runner's 5 s timeout, beside `runner_mechanics` rather than after it.
#[test]
fn runner_timeout() {
    python_suite("test_runner.py", Some("RunnerTimeout"));
}

#[test]
fn stale_callers() {
    python_suite("test_stale_callers.py", None);
}

#[test]
fn told_first() {
    python_suite("test_told_first.py", None);
}

#[test]
fn driver_planning_oracle_and_refusals() {
    python_suite("test_driver.py", Some("DriverUnitTests"));
}

#[test]
fn the_hook_log_wrapper() {
    python_suite("test_driver.py", Some("HookLogWrapper"));
}

#[test]
fn repair_records_and_summary() {
    python_suite("test_driver.py", Some("RepairAndSummary"));
}

// `RefusalCollection`'s two tests each start a coordinator; separate Rust
// tests let nextest run them side by side.
#[test]
fn a_real_refusal_reaches_the_run_record() {
    python_suite(
        "test_driver.py",
        Some("RefusalCollection.test_a_real_refusal_is_collected"),
    );
}

#[test]
fn a_pre_tool_hook_that_starts_late_refuses_nothing() {
    python_suite(
        "test_driver.py",
        Some("RefusalCollection.test_a_pre_tool_hook_that_starts_late"),
    );
}

#[test]
fn replaying_an_edit_grants_one_lease() {
    python_suite(
        "test_driver.py",
        Some("RefusalCollection.test_same_pre_tool_request"),
    );
}

#[test]
fn standin_hooks() {
    python_suite("test_driver.py", Some("StandinHooks"));
}

// The stand-in's hook bounds and SIGTERM grace, beside `standin_hooks`.
#[test]
fn a_hook_past_the_standin_bound() {
    python_suite("test_driver.py", Some("StandinHookBound"));
}

#[test]
fn dry_run_worktrees_arm() {
    dry_run("dry_run_arm_worktrees");
}

#[test]
fn dry_run_awareness_only_arm() {
    dry_run("dry_run_arm_awareness_only");
}

#[test]
fn dry_run_langspan_arm_ignoring_briefings() {
    dry_run("dry_run_arm_langspan_ignore");
}

#[test]
fn dry_run_rename_caller_first_holds_once() {
    dry_run("dry_run_rename_caller_first_holds_once");
}

#[test]
fn dry_run_langspan_arm_following_briefings() {
    dry_run("dry_run_arm_langspan_follow");
}

#[test]
fn dry_run_hedging_fails_in_every_arm() {
    dry_run("dry_run_hedging_fails_in_every_arm");
}

#[test]
fn dry_run_a_changer_that_works_around_the_change_is_change_not_made() {
    dry_run("dry_run_a_changer_that_works_around_the_change_is_change_not_made_in_every_arm");
}

#[test]
fn dry_run_duplicate_pickup() {
    dry_run("dry_run_duplicate_pickup");
}

#[test]
fn dry_run_private_decision() {
    dry_run("dry_run_private_decision");
}

#[test]
fn dry_run_same_file_edits() {
    dry_run("dry_run_same_file_edits");
}

#[test]
fn dry_run_with_stagger_tells_dependents_before_their_first_write() {
    dry_run("dry_run_with_stagger_tells_every_dependent_before_its_first_write");
}

#[test]
fn dry_run_with_the_watcher_installed_a_session_takes_its_turn() {
    dry_run("WatcherDryRun");
}

#[test]
fn dry_run_records_an_ignored_option() {
    dry_run("a_dry_run_records_an_option_its_arm_ignores");
}

#[test]
fn matrix_plan_report_and_kept_refusals() {
    python_suite("test_matrix.py", Some("MatrixTests"));
}

#[test]
fn matrix_stops_a_trial_and_its_session_groups() {
    python_suite("test_matrix.py", Some("StopTests"));
}

#[test]
fn dry_run_matrix_keeps_every_trial_and_resumes() {
    dry_run_suite("test_matrix.py", "MatrixDryRun");
}

#[test]
fn shared_checkout_pushes_plan_and_report() {
    python_suite("test_shared.py", Some("SharedUnit"));
}

#[test]
fn dry_run_shared_arm() {
    dry_run_suite("test_shared.py", "SharedDryRun");
}

#[test]
fn dry_run_langspan_shared_arm() {
    dry_run_suite("test_shared.py", "LangSpanTrunkDryRun");
}

#[test]
fn two_machines_split_and_exchange() {
    python_suite("test_two_machines.py", Some("TwoMachinesUnit"));
}

#[test]
fn dry_run_cross_machine_arm() {
    dry_run_suite("test_two_machines.py", "TwoMachinesDryRun");
}

// The backlog family's queue, claims and oracle, and its scorer (#879).
#[test]
fn backlog_family() {
    python_suite("test_backlog.py", Some("BacklogFamily"));
}

#[test]
fn backlog_score() {
    python_suite("test_backlog.py", Some("BacklogScore"));
}

// Rework episodes in a recorded Claude Code transcript (#914).
#[test]
fn backlog_rework() {
    python_suite("test_backlog.py", Some("BacklogRework"));
}

#[test]
fn dry_run_backlog() {
    dry_run_suite("test_backlog.py", "BacklogDryRun");
}

#[test]
fn holder_wait_comparison() {
    python_suite("test_holder_wait.py", None);
}

// The rework benchmark file against the retained real Claude Code records
// it was built from (#847).
#[test]
fn rework_file_equals_its_retained_records() {
    python_suite("test_rework.py", None);
}

// The shared-checkout context split and its retained extract (#844).
#[test]
fn context_split_parts_and_retained_extract() {
    python_suite("test_context_split.py", None);
}

// Codex as the agent (#923): its command line, a recorded Codex session
// through the tool guard and the record, and its sandbox under real Codex.
#[test]
fn codex_agent() {
    python_suite("test_codex_agent.py", None);
}

// Interface-change comparison arms (#966, part of #933): broadcast from a
// real diff, sequential handoff, single agent, and per-attempt rows.
#[test]
fn interface_arms_unit_and_parity() {
    python_suite("test_interface_arms.py", Some("BroadcastDiffTests"));
    python_suite("test_interface_arms.py", Some("ArmParityAndPlanTests"));
}

#[test]
fn dry_run_interface_arms() {
    dry_run_suite("test_interface_arms.py", "InterfaceArmsDryRunTests");
}

#[test]
fn django_fixture_prepares_pinned_session_checkouts() {
    python_suite("test_django_fixture.py", None);
}

#[test]
fn dry_run_django_experiment() {
    dry_run_suite("test_django_experiment.py", "test_django_experiment.");
}
