#![cfg(unix)]

//! The conformance suite (`langspan conformance run`, issue #631) against
//! real adapters: the reference coordinator as a process of its own, a
//! second coordinator written in Python from the specification, and
//! adapters that answer wrongly, end early or never answer. The process
//! boundary is what these verify: the lines on the pipes, the exit codes,
//! the deadline, and that no adapter is left running. What the suite
//! compares in an answer is tested in process, in
//! `src/cli/conformance/tests.rs`.

#[path = "support/parent_death.rs"]
mod parent_death;
mod support;

use langspan::cli::conformance::run;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const LANGSPAN: &str = env!("CARGO_BIN_EXE_langspan");
static NEXT: AtomicU64 = AtomicU64::new(0);

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/protocol/vectors")
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    names
}

/// A folder of copies of the named vectors that the test may change,
/// removed when dropped.
struct Copy(PathBuf);

impl Copy {
    fn of(names: &[&str]) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "langspan-conformance-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        for name in names {
            std::fs::copy(vectors().join(name), dir.join(name)).unwrap();
        }
        Self(dir)
    }

    /// Change the vector `name` in place.
    fn change(&self, name: &str, change: impl FnOnce(&mut Value)) {
        let path = self.0.join(name);
        let mut vector: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        change(&mut vector);
        std::fs::write(path, vector.to_string()).unwrap();
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `langspan conformance run DIR --json -- ADAPTER...`: its exit code and
/// each vector's failure by name.
fn suite(dir: &Path, adapter: &[&str]) -> (i32, Vec<(String, Option<String>)>) {
    let output = Command::new(LANGSPAN)
        .args(["conformance", "run"])
        .arg(dir)
        .args(["--json", "--"])
        .args(adapter)
        .output()
        .unwrap();
    let verdicts: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    let verdicts = verdicts
        .iter()
        .map(|verdict| {
            (
                verdict["name"].as_str().unwrap().to_owned(),
                verdict["failure"].as_str().map(str::to_owned),
            )
        })
        .collect();
    (output.status.code().unwrap(), verdicts)
}

const REFERENCE: &[&str] = &[LANGSPAN, "conformance", "adapter"];

#[test]
fn every_scenario_vector_passes_against_the_reference_coordinator() {
    let (code, verdicts) = suite(&vectors(), REFERENCE);
    let expected: Vec<(String, Option<String>)> = names(&vectors())
        .into_iter()
        .map(|name| (name, None))
        .collect();
    assert!(expected.len() >= 4, "the vectors are missing");
    assert_eq!(verdicts, expected);
    assert_eq!(code, 0);
}

/// The same coordinator held to another answer fails that step and no
/// other vector: a changed outcome, a changed log entry and a changed
/// error code each fail, and an error's reworded message does not.
#[test]
fn an_answer_that_differs_from_the_vector_fails_at_its_step() {
    let copy = Copy::of(&[
        "admission.json",
        "expiry.json",
        "regions.json",
        "sessions.json",
    ]);
    copy.change("admission.json", |vector| {
        let lease = &mut vector["steps"][4]["reply"]["lease"];
        assert_eq!(lease["status"], "active", "step 5 admits a lease");
        lease["expires_at_ms"] = 1.into();
    });
    copy.change("expiry.json", |vector| {
        let step = (vector["steps"].as_array_mut().unwrap().iter_mut())
            .find(|step| step["log"][0]["event"]["type"] == "lease_expired")
            .unwrap();
        step["log"].as_array_mut().unwrap().remove(0);
    });
    copy.change("sessions.json", |vector| {
        let steps = vector["steps"].as_array_mut().unwrap();
        assert_eq!(steps[3]["reply"]["code"], "workspace_not_found");
        steps[3]["reply"]["message"] = "worded another way".into();
        steps[4]["reply"]["code"] = "invalid_request".into();
    });
    let (code, verdicts) = suite(&copy.0, REFERENCE);
    assert_eq!(code, 1);
    for (name, failure) in verdicts {
        let failure = failure.unwrap_or_default();
        let expected = match name.as_str() {
            "admission.json" => "step 5 (r-5): the outcome: expected ",
            "expiry.json" => "the entries appended to the log: expected ",
            "sessions.json" => "step 5 (r 5): the outcome: expected ",
            _ => "",
        };
        assert!(
            failure.contains(expected) && failure.is_empty() == expected.is_empty(),
            "{name}: {failure}"
        );
    }
}

/// A coordinator that shares no code with LangSpan is replayed through the
/// same contract: the Python one passes the vector it implements and fails
/// the others at the first command it lacks.
#[test]
fn a_coordinator_in_another_language_is_held_to_the_same_vectors() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/sessions_coordinator.py");
    let adapter = ["python3", "-I", "-B", fixture.to_str().unwrap()];
    let copy = Copy::of(&["admission.json", "sessions.json"]);
    let (code, verdicts) = suite(&copy.0, &adapter);
    assert_eq!(code, 1);
    let [(_, admission), (_, sessions)] = verdicts.as_slice() else {
        panic!("{verdicts:?}");
    };
    assert_eq!(*sessions, None);
    let admission = admission.as_deref().unwrap();
    assert!(
        admission.starts_with("step 5 (r-5): the outcome: expected {\"type\":\"admitted\""),
        "{admission}"
    );
}

/// An adapter that ends, answers something else, or cannot be started
/// fails each vector with what happened; none is waited for. One that ends
/// at once may be gone before or after the suite writes to it.
#[test]
fn an_adapter_that_ends_early_or_answers_nonsense_fails_each_vector() {
    for (adapter, expected) in [
        (&["true"][..], "the adapter ended before it "),
        (
            &["sh", "-c", "while read line; do echo nonsense; done"][..],
            "the adapter's answer is not",
        ),
        (
            &["/nonexistent/langspan-adapter"][..],
            "could not start the adapter",
        ),
    ] {
        let copy = Copy::of(&["admission.json", "sessions.json"]);
        let (code, verdicts) = suite(&copy.0, adapter);
        assert_eq!(code, 1, "{adapter:?}");
        assert_eq!(verdicts.len(), 2);
        for (name, failure) in verdicts {
            let failure = failure.unwrap_or_default();
            assert!(failure.contains(expected), "{name}: {failure}");
        }
    }
}

/// An adapter that never answers is killed at the deadline. The 300 ms
/// limit is the suite's own wait; the bound on the whole call is far from
/// the 600 s the adapter would otherwise sleep.
#[test]
fn an_adapter_that_never_answers_is_stopped_at_the_deadline() {
    let copy = Copy::of(&["sessions.json"]);
    let started = Instant::now();
    let adapter = ["sleep".to_owned(), "600".to_owned()];
    let verdicts = run(&copy.0, &adapter, Duration::from_millis(300)).unwrap();
    assert!(started.elapsed() < Duration::from_secs(120));
    let failure = verdicts[0].failure.as_deref().unwrap();
    assert_eq!(failure, "the adapter did not answer within 300 ms");
}

#[test]
fn a_vector_can_outlast_the_deadline_for_one_reply() {
    let copy = Copy::of(&["sessions.json"]);
    let adapter = [
        "sh".into(),
        "-c".into(),
        r#"while IFS= read -r line; do sleep 0.3; printf '%s\n' "$line"; done | "$1" conformance adapter"#.into(),
        "adapter".into(),
        LANGSPAN.into(),
    ];
    let timeout = Duration::from_secs(2);
    let started = Instant::now();
    let verdicts = run(&copy.0, &adapter, timeout).unwrap();
    assert_eq!(verdicts[0].failure, None);
    assert!(started.elapsed() > timeout);
}

#[test]
fn a_stalled_reply_reports_its_deadline_and_stops_the_adapter_and_helper() {
    let copy = Copy::of(&["sessions.json"]);
    let pids = copy.0.join("pids");
    let adapter = [
        "sh".into(),
        "-c".into(),
        "read -r log && read -r request || exit 1; sleep 60 & echo \"$$ $!\" > \"$1\"; wait".into(),
        "adapter".into(),
        pids.to_str().unwrap().into(),
    ];
    let verdicts = run(&copy.0, &adapter, Duration::from_secs(1)).unwrap();
    assert_eq!(
        verdicts[0].failure.as_deref(),
        Some("the adapter did not answer within 1000 ms")
    );
    let pids = std::fs::read_to_string(pids).unwrap();
    let (adapter, helper) = pids.trim().split_once(' ').unwrap();
    assert!(
        !support::alive(adapter.parse().unwrap()),
        "{adapter} was not reaped"
    );
    support::process_gone(helper.parse().unwrap());
}

#[test]
fn replay_parent_kill() {
    use rustix::process::Signal;
    for signal in [Signal::KILL, Signal::TERM, Signal::INT] {
        let copy = Copy::of(&["sessions.json"]);
        let pids = copy.0.join("pids");
        parent_death::kill_caller(
            Command::new(LANGSPAN)
                .args(["conformance", "run"])
                .arg(&copy.0)
                .args(["--", "sh", "-c", "trap '' HUP; read -r log && read -r request || exit 1; sleep 30 & echo \"$$ $!\" > \"$1\"; wait", "adapter"])
                .arg(&pids),
            &pids,
            signal,
        );
    }
}

#[test]
fn a_folder_without_vectors_and_a_missing_adapter_are_usage_errors() {
    let empty = Copy::of(&[]);
    let run = |args: &[&str]| {
        let output = Command::new(LANGSPAN).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        String::from_utf8(output.stderr).unwrap()
    };
    let dir = empty.0.to_str().unwrap();
    assert!(run(&["conformance", "run", dir, "--", "true"]).contains("no scenario vector"));
    let vectors = vectors();
    let none = run(&["conformance", "run", vectors.to_str().unwrap()]);
    assert!(none.contains("no adapter was named"), "{none}");
    assert!(run(&["conformance"]).contains("usage: langspan conformance run"));
}
