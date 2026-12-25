#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
const RED_REPORT: &str = r"(?m)^The (Linux|macOS) checks ended with \w+ on main at \[`[0-9a-f]+`\]\(\S*/commit/([0-9a-f]{40})\)";

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

struct Ran {
    report: String,
    argv: String,
    body: String,
}

fn run_case(command: &str, case: &Path) -> Ran {
    let name = case.file_name().unwrap().to_string_lossy().into_owned();
    let work = Work(std::env::temp_dir().join(format!(
        "gate-checks-main-red-{command}-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    std::fs::create_dir_all(&work.0).expect("make the work dir");
    let stub = Path::new(GOLDEN).join("main_red_gh");
    let path = std::env::var("PATH").expect("PATH");
    let environment = read(&case.join("env"));
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/main-red.sh"))
        .arg(command)
        .env_clear()
        .env("PATH", format!("{}:{path}", stub.display()))
        .env("GOLDEN_STUB", &stub)
        .env("GOLDEN_CASE", case)
        .env("GOLDEN_ARGV", work.0.join("argv"))
        .env("GOLDEN_BODY", work.0.join("body"))
        .env("GITHUB_STEP_SUMMARY", work.0.join("summary"))
        .envs(
            environment
                .lines()
                .map(|line| line.split_once('=').expect("KEY=VALUE")),
        )
        .output()
        .expect("run scripts/main-red.sh");
    let argv = read(&work.0.join("argv"));
    let body = read(&work.0.join("body"));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let summary = read(&work.0.join("summary"));
    assert!(stdout.ends_with(&summary), "{name}: {stdout}\n{summary}");
    let report = format!(
        "exit {}\n@@@@ stdout\n{stdout}@@@@ argv\n{argv}@@@@ body\n{body}",
        i32::from(!out.status.success())
    );
    Ran { report, argv, body }
}

fn cases(kind: &str, count: usize) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(Path::new(GOLDEN).join(kind))
        .expect("read the cases")
        .map(|entry| entry.expect("a case").path())
        .collect();
    found.sort();
    assert_eq!(found.len(), count, "{found:?}");
    found
}

fn check_cases(command: &str, cases: &[PathBuf]) {
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let expected = read(&case.join("expected"));
            let report = run_case(command, case).report;
            (report != expected).then(|| {
                format!(
                    "{}:\n--- expected\n{expected}\n--- got\n{report}",
                    case.display()
                )
            })
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

#[test]
fn main_red_issue_transitions() {
    check_cases("report", &cases("main_red", 18));
}

#[test]
fn incident_closure_guard() {
    check_cases("guard", &cases("incident_guard", 9));
}

#[test]
fn every_issue_written_is_one_the_land_gate_reads() {
    let red = regex::Regex::new(RED_REPORT).unwrap();
    let mut writes = 0;
    for case in cases("main_red", 18) {
        let ran = run_case("report", &case);
        for line in ran.argv.lines() {
            let opens = line.starts_with("gh [issue] [create] ");
            if opens {
                assert!(line.contains(" [--label] [main-red] "), "{line}");
                assert!(
                    line.contains(" [--title] [main-red: Linux checks failing on main] ")
                        || line.contains(" [--title] [main-red: macOS checks failing on main] "),
                    "{line}"
                );
            }
            if opens || line.ends_with(" [--body-file] [-]") {
                writes += 1;
                assert!(red.is_match(&ran.body), "{}: {}", case.display(), ran.body);
                assert!(
                    ran.body
                        .contains("a `Fixes-main-red: #N` line naming this issue."),
                    "{}",
                    ran.body
                );
            }
        }
    }
    assert!(writes >= 7, "{writes}");
}
