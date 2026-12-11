#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const TITLE: &str = "### Tests that passed only on retry\n\n";
static SCRATCH: AtomicUsize = AtomicUsize::new(0);

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Dir {
    let dir = std::env::temp_dir().join(format!(
        "gate-checks-flaky-{}-{}",
        std::process::id(),
        SCRATCH.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("make the scratch dir");
    Dir(dir)
}

struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
    summary: String,
    output: String,
}

fn flaky(dir: &Dir, report: &Path, github: bool) -> Ran {
    let summary = dir.0.join("summary.md");
    let output = dir.0.join("output");
    let _ = std::fs::remove_file(&summary);
    let _ = std::fs::remove_file(&output);
    let mut command = Command::new(BINARY);
    command.arg("flaky-tests").arg(report);
    if github {
        command
            .env("GITHUB_STEP_SUMMARY", &summary)
            .env("GITHUB_OUTPUT", &output);
    } else {
        command
            .env_remove("GITHUB_STEP_SUMMARY")
            .env_remove("GITHUB_OUTPUT");
    }
    let out = command.output().expect("run gate-checks flaky-tests");
    Ran {
        code: out.status.code().expect("an exit code"),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
        summary: std::fs::read_to_string(&summary).unwrap_or_default(),
        output: std::fs::read_to_string(&output).unwrap_or_default(),
    }
}

fn delimiter(output: &str) -> &str {
    let first = output.lines().next().expect("an output line");
    let delimiter = first.strip_prefix("flaky<<").expect("a flaky output");
    let token = delimiter
        .strip_prefix("FLAKY_")
        .expect("a FLAKY_ delimiter");
    assert_eq!(token.len(), 32, "{delimiter}");
    assert!(
        token
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "{delimiter}"
    );
    delimiter
}

const REPORT: &str = r#"<testsuites><testsuite name="s">
<testcase name="retried" classname="bin"><flakyFailure/></testcase>
<testcase name="failed_then_failed" classname="bin"><flakyFailure/><failure/></testcase>
<testcase name="plain" classname="bin"/>
<testcase classname="anon"><flakyFailure/></testcase>
</testsuite></testsuites>"#;

#[test]
fn flaky_tests_are_listed_to_stdout_the_summary_and_a_randomly_delimited_output() {
    let dir = scratch();
    let report = dir.0.join("junit.xml");
    std::fs::write(&report, REPORT).unwrap();
    let ran = flaky(&dir, &report, true);
    assert_eq!((ran.code, ran.stderr.as_str()), (0, ""));
    assert_eq!(ran.stdout, "bin retried\nanon None\n");
    assert_eq!(
        ran.summary,
        format!(
            "{TITLE}2 test(s) failed a try and then passed, so the run passed. Each needs a deterministic fix the same day (docs/development-process.md).\n\n- `bin retried`\n- `anon None`\n"
        )
    );
    let first = delimiter(&ran.output).to_string();
    assert_eq!(
        ran.output,
        format!("flaky<<{first}\nbin retried\nanon None\n{first}\n")
    );
    let again = flaky(&dir, &report, true);
    assert_ne!(delimiter(&again.output), first);
}

#[test]
fn no_flaky_test_and_no_report_write_their_own_summaries() {
    let dir = scratch();
    let report = dir.0.join("junit.xml");
    std::fs::write(
        &report,
        "<testsuites><testcase name=\"t\" classname=\"a\"/></testsuites>",
    )
    .unwrap();
    let ran = flaky(&dir, &report, true);
    assert_eq!((ran.code, ran.stdout.as_str()), (0, ""));
    assert_eq!(
        ran.summary,
        format!("{TITLE}No test passed only on retry.\n")
    );
    let d = delimiter(&ran.output).to_string();
    assert_eq!(ran.output, format!("flaky<<{d}\n{d}\n"));

    let missing = dir.0.join("missing.xml");
    let ran = flaky(&dir, &missing, true);
    assert_eq!((ran.code, ran.stdout.as_str()), (0, ""));
    assert_eq!(
        ran.summary,
        format!(
            "{TITLE}No JUnit report at `{}`: the tests did not run, so this run names no flaky test.\n",
            missing.display()
        )
    );
    let d = delimiter(&ran.output).to_string();
    assert_eq!(ran.output, format!("flaky<<{d}\n{d}\n"));
}

#[test]
fn outside_github_actions_it_only_prints_the_names() {
    let dir = scratch();
    let report = dir.0.join("junit.xml");
    std::fs::write(&report, REPORT).unwrap();
    let ran = flaky(&dir, &report, false);
    assert_eq!(ran.code, 0);
    assert_eq!(ran.stdout, "bin retried\nanon None\n");
    assert_eq!((ran.summary.as_str(), ran.output.as_str()), ("", ""));
}

#[test]
fn an_oversized_or_garbled_report_or_a_wrong_argument_count_fails() {
    let dir = scratch();
    let big = dir.0.join("big.xml");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    let ran = flaky(&dir, &big, true);
    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.stderr,
        format!(
            "{} is 67108865 bytes, over the 67108864-byte bound; check what wrote it\n",
            big.display()
        )
    );
    assert_eq!((ran.summary.as_str(), ran.output.as_str()), ("", ""));

    let garbled = dir.0.join("garbled.xml");
    std::fs::write(&garbled, "<testsuites>").unwrap();
    let ran = flaky(&dir, &garbled, true);
    assert_eq!(ran.code, 1);
    assert!(ran.stderr.starts_with(&format!("{}: ", garbled.display())));

    let out = Command::new(BINARY).arg("flaky-tests").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr, b"usage: gate-checks flaky-tests JUNIT\n");
}
