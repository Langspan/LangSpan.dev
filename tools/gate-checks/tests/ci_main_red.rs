#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/ci_main_red");
const WRAPPER: &str = "#!/usr/bin/env bash\n{ printf gh; for a in \"$@\"; do printf \" [%s]\" \"$a\"; done; printf \"\\n\"; } >>\"$GOLDEN_ARGV\"\nexec \"$GOLDEN_STUB\" \"$@\"\n";
const RED_REPORT: &str = r"(?m)^The (Linux|macOS) checks ended with \w+ on main at \[`[0-9a-f]+`\]\(\S*/commit/([0-9a-f]{40})\)";

static SCRATCH: AtomicUsize = AtomicUsize::new(0);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(from: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for entry in entries {
        let entry = entry.expect("an override entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            std::fs::create_dir_all(&target).expect("make an override dir");
            copy_tree(&entry.path(), &target);
        } else {
            let bytes = std::fs::read(entry.path()).expect("read an override");
            let text = String::from_utf8(bytes).expect("overrides are text");
            std::fs::write(&target, text.replace("^[", "\u{1b}")).expect("write an override");
        }
    }
}

fn section(name: &str, text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        format!("@@@@ {name}\n{text}")
    } else {
        format!("@@@@ {name} (no final newline)\n{text}\n")
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn normalized_argv(text: &str) -> String {
    text.lines()
        .map(|line| match line.find(" [--dir] [") {
            Some(at) => format!("{} [--dir] [DIR]\n", &line[..at]),
            None => format!("{line}\n"),
        })
        .collect()
}

struct Ran {
    report: String,
    argv: String,
    body: String,
}

fn run_case(case: &Path) -> Ran {
    let name = case.file_name().unwrap().to_string_lossy().into_owned();
    let work = Work(std::env::temp_dir().join(format!(
        "gate-checks-main-red-{name}-{}-{}",
        std::process::id(),
        SCRATCH.fetch_add(1, Ordering::Relaxed)
    )));
    let _ = std::fs::remove_dir_all(&work.0);
    for dir in ["bin", "override", "tmp"] {
        std::fs::create_dir_all(work.0.join(dir)).expect("make the work dirs");
    }
    copy_tree(&case.join("override"), &work.0.join("override"));
    let fixtures = root().join("tests/fixtures/ci-main-red");
    std::fs::copy(fixtures.join("gh"), work.0.join("stub")).expect("copy the gh stub");
    std::fs::write(work.0.join("bin/gh"), WRAPPER).expect("write the wrapper");
    for exe in ["stub", "bin/gh"] {
        std::fs::set_permissions(work.0.join(exe), std::fs::Permissions::from_mode(0o755))
            .expect("make it executable");
    }
    let mut command = Command::new(BINARY);
    command
        .arg(if case.starts_with(CASES) {
            "ci-main-red"
        } else {
            "incident-guard"
        })
        .current_dir(root())
        .env_clear()
        .env(
            "PATH",
            format!(
                "{}:/opt/homebrew/bin:/usr/bin:/bin",
                work.0.join("bin").display()
            ),
        )
        .env("TMPDIR", work.0.join("tmp"))
        .env("GH_STUB_FIXTURES", &fixtures)
        .env("GH_STUB_OVERRIDE", work.0.join("override"))
        .env("GH_STUB_LOG", work.0.join("calls"))
        .env("GOLDEN_ARGV", work.0.join("argv"))
        .env("GOLDEN_STUB", work.0.join("stub"))
        .env("GITHUB_STEP_SUMMARY", work.0.join("summary"))
        .env("LANGSPAN_GATE_CHECKS_POLICY", root());
    for line in read(&case.join("env")).lines() {
        let (key, value) = line.split_once('=').expect("KEY=VALUE");
        command.env(key, value);
    }
    let out = command.output().expect("run gate-checks ci-main-red");
    let argv = normalized_argv(&read(&work.0.join("argv")));
    let body = read(&work.0.join("calls.body"));
    let report = [
        format!("exit {}\n", out.status.code().unwrap_or(-1)),
        section("stdout", &String::from_utf8_lossy(&out.stdout)),
        section("stderr", &String::from_utf8_lossy(&out.stderr)),
        section("argv", &argv),
        section("body", &body),
        section("summary", &read(&work.0.join("summary"))),
    ]
    .concat();
    Ran { report, argv, body }
}

fn cases(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read the cases")
        .map(|e| e.expect("a case").path())
        .filter(|p| p.is_dir())
        .collect();
    found.sort();
    found
}

#[test]
fn main_red_issue_transitions() {
    check_cases(Path::new(CASES), 23);
}

#[test]
fn incident_closure_guard() {
    check_cases(&Path::new(CASES).with_file_name("incident_guard"), 7);
}

fn check_cases(dir: &Path, count: usize) {
    let cases = cases(dir);
    assert_eq!(cases.len(), count, "{cases:?}");
    let mut failed = Vec::new();
    for case in &cases {
        let expected = std::fs::read_to_string(case.join("expected")).expect("read expected");
        let ran = run_case(case);
        if ran.report != expected {
            failed.push(format!(
                "{}:\n--- expected\n{expected}\n--- got\n{}",
                case.display(),
                ran.report
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

#[test]
fn every_issue_written_is_one_the_land_gate_reads() {
    let red = regex::Regex::new(RED_REPORT).unwrap();
    let mut writes = 0;
    for case in cases(Path::new(CASES)) {
        let ran = run_case(&case);
        for line in ran.argv.lines() {
            if line.starts_with("gh [issue] [create] ") {
                assert!(
                    line.contains(" [--label] [main-red] "),
                    "{}: {line}",
                    case.display()
                );
                assert!(
                    line.contains(" [--title] [main-red: Linux checks failing on main] ")
                        || line.contains(" [--title] [main-red: macOS checks failing on main] "),
                    "{}: {line}",
                    case.display()
                );
            }
            if line.starts_with("gh [issue] [create] ")
                || (line.starts_with("gh [issue] [comment] ")
                    && line.ends_with(" [--body-file] [-]"))
            {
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
    assert!(writes >= 5, "{writes}");
}
