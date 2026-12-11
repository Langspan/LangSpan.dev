//! Runs the unit tests of `scripts/evidence-report.py`, the person-touches
//! report (#529), on its recorded `gh` output. A child process, since the
//! Python script is what they verify; they make no network call.

use std::process::Command;

#[test]
fn the_evidence_report_passes_its_own_tests() {
    run_report_tests("scripts/evidence-report");
}

#[test]
fn the_delivery_ledger_passes_its_own_tests() {
    run_report_tests("scripts/delivery_report");
}

fn run_report_tests(directory: &str) {
    let output = Command::new("python3")
        .args(["-I", "-B", "-m", "unittest", "discover", "-v"])
        .args(["-s", directory, "-p", "test_*.py"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("report tests need python3 on PATH");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{report}");
    assert!(output.status.success(), "{report}");
    // Python before 3.12 passes a run that found no tests.
    assert!(!report.contains("Ran 0 tests"), "{report}");
}
