#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const ADVICE: &str = "wait on the condition (tests/support/waits.rs) or shorten the delay it tests, or name it slow_… with a comment saying why";
static SCRATCH: AtomicUsize = AtomicUsize::new(0);

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Dir {
    let dir = std::env::temp_dir().join(format!(
        "gate-checks-slow-{}-{}",
        std::process::id(),
        SCRATCH.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("make the scratch dir");
    Dir(dir)
}

fn junit(dir: &Dir, cases: &str) -> PathBuf {
    let path = dir.0.join("junit.xml");
    std::fs::write(
        &path,
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"ci\">\n  <testsuite name=\"a\">\n{cases}  </testsuite>\n</testsuites>\n"
        ),
    )
    .expect("write the report");
    path
}

fn slow_tests(args: &[&Path]) -> (i32, String, String) {
    let out = Command::new(BINARY)
        .arg("slow-tests")
        .args(args)
        .output()
        .expect("run gate-checks slow-tests");
    (
        out.status.code().expect("an exit code"),
        String::from_utf8(out.stdout).expect("utf-8 stdout"),
        String::from_utf8(out.stderr).expect("utf-8 stderr"),
    )
}

#[test]
fn an_untagged_test_over_ten_seconds_fails_and_one_at_exactly_ten_does_not() {
    let dir = scratch();
    let path = junit(
        &dir,
        concat!(
            "    <testcase name=\"exactly_ten\" classname=\"core\" time=\"10.000\"/>\n",
            "    <testcase name=\"just_over\" classname=\"core\" time=\"10.001\"/>\n",
            "    <testcase name=\"mod::slow_waits_for_real\" classname=\"graph\" time=\"42.5\"/>\n",
            "    <testcase name=\"slow_but_not_last::inner\" classname=\"graph\" time=\"11\"/>\n",
            "    <testcase name=\"no_time\" classname=\"cli\"/>\n",
            "    <testcase name=\"empty_time\" classname=\"cli\" time=\"\"/>\n",
            "    <testcase name=\"quick\" classname=\"cli\" time=\"0.25\"/>\n",
        ),
    );
    let (code, stdout, stderr) = slow_tests(&[&path]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert_eq!(
        stdout,
        concat!(
            "slow-tests: 7 tests, 73.8 s summed; the slowest:\n",
            "    42.5 s  graph mod::slow_waits_for_real\n",
            "    11.0 s  graph slow_but_not_last::inner\n",
            "    10.0 s  core just_over\n",
            "    10.0 s  core exactly_ten\n",
            "     0.2 s  cli quick\n",
            "     0.0 s  cli no_time\n",
            "     0.0 s  cli empty_time\n",
        )
    );
    assert_eq!(
        stderr,
        format!(
            "slow-tests: graph slow_but_not_last::inner took 11.0 s, over 10 s; {ADVICE}\nslow-tests: core just_over took 10.0 s, over 10 s; {ADVICE}\n"
        )
    );
}

#[test]
fn tests_at_or_under_the_limit_or_named_slow_pass_and_only_ten_are_listed() {
    let dir = scratch();
    let mut cases: String = (0..10)
        .map(|i| format!("    <testcase name=\"t{i:02}\" classname=\"b\" time=\"{i}\"/>\n"))
        .collect();
    cases.push_str("    <testcase name=\"slow_tagged\" classname=\"b\" time=\"600\"/>\n");
    cases.push_str("    <testcase name=\"a::b::slow_nested\" classname=\"c\" time=\"30\"/>\n");
    cases.push_str("    <testcase name=\"edge\" classname=\"c\" time=\"10\"/>\n");
    let path = junit(&dir, &cases);
    let (code, stdout, stderr) = slow_tests(&[&path]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert_eq!(stderr, "");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines[0],
        "slow-tests: 13 tests, 685.0 s summed; the slowest:"
    );
    assert_eq!(lines.len(), 11, "{stdout}");
    assert_eq!(lines[1], "   600.0 s  b slow_tagged");
    assert_eq!(lines[2], "    30.0 s  c a::b::slow_nested");
    assert_eq!(lines[3], "    10.0 s  c edge");
    assert_eq!(lines[4], "     9.0 s  b t09");
    assert_eq!(lines[10], "     3.0 s  b t03");
}

#[test]
fn a_report_with_no_tests_passes_and_says_so() {
    let dir = scratch();
    let path = junit(&dir, "");
    assert_eq!(
        slow_tests(&[&path]),
        (
            0,
            "slow-tests: 0 tests, 0.0 s summed; the slowest:\n".to_string(),
            String::new()
        )
    );
}

#[test]
fn a_missing_garbled_or_oversized_report_fails() {
    let dir = scratch();
    let missing = dir.0.join("missing.xml");
    let (code, stdout, stderr) = slow_tests(&[&missing]);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert_eq!(
        stderr,
        format!(
            "[Errno 2] No such file or directory: '{}'\n",
            missing.display()
        )
    );

    let garbled = dir.0.join("garbled.xml");
    std::fs::write(&garbled, "<testsuites><testcase time=\"1\"").unwrap();
    let (code, stdout, stderr) = slow_tests(&[&garbled]);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert!(
        stderr.starts_with(&format!("{}: ", garbled.display())),
        "{stderr}"
    );

    let path = junit(
        &dir,
        "    <testcase name=\"t\" classname=\"b\" time=\"abc\"/>\n",
    );
    assert_eq!(
        slow_tests(&[&path]),
        (
            1,
            String::new(),
            "could not convert string to float: 'abc'\n".to_string()
        )
    );

    let big = dir.0.join("big.xml");
    let file = std::fs::File::create(&big).unwrap();
    file.set_len(64 * 1024 * 1024 + 1).unwrap();
    let (code, stdout, stderr) = slow_tests(&[&big]);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert_eq!(
        stderr,
        format!(
            "{} is 67108865 bytes, over the 67108864-byte bound; check what wrote it\n",
            big.display()
        )
    );
}

#[test]
fn it_takes_exactly_one_report() {
    let dir = scratch();
    let path = junit(&dir, "");
    for args in [vec![], vec![path.as_path(), path.as_path()]] {
        let (code, stdout, stderr) = slow_tests(&args);
        assert_eq!(code, 1);
        assert_eq!(stdout, "");
        assert_eq!(stderr, "usage: gate-checks slow-tests JUNIT\n");
    }
}
