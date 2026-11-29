#![cfg(unix)]
//! A session is told when the area of the issue its prompt names is at the
//! work-mix policy's limit (issue #760): through real hook processes, a real
//! coordinator and a real Git repository. A process and a coordinator are
//! what is verified, since the line comes from the peers the coordinator
//! knows, the limit and the areas in the file the dashboard writes into the state
//! directory.

mod support;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
use support::{coordinator, git, hook_call};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
}

impl Fixture {
    /// A repository, and a state directory where the dashboard's file, when
    /// `per_area` is given, holds that limit (`null` for none) and names the
    /// area of issues 11 and 12 (B) and 13 (C).
    fn new(name: &str, per_area: Option<serde_json::Value>) -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-wip-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir(&base).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let work = base.join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("README.md"), "x\n").unwrap();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        let state = base.join("state");
        let daemon = coordinator(&state);
        if let Some(per_area) = per_area {
            let areas = json!({"version": 1, "per_area": per_area,
                "areas": {"11": "area: B", "12": "area: B", "13": "area: C"}});
            let file = state.join("issue-areas.json");
            fs::write(&file, areas.to_string()).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        }
        Self {
            base,
            _daemon: daemon,
        }
    }

    /// The context `session`'s hook added at a prompt of `text`.
    fn prompt(&self, session: &str, text: &str) -> String {
        let work = self.base.join("work");
        let event = json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": work,
            "hook_event_name": "UserPromptSubmit", "prompt": text,
        });
        let output = hook_call(
            &self.base.join("state"),
            "claude-code",
            "work",
            &work,
            &[],
            &event,
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        stdout["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_second_session_in_a_full_area_is_told_and_one_in_another_area_is_not() {
    let fixture = Fixture::new("full", Some(json!(1)));
    let first = fixture.prompt(ALICE, "Resolve issue #11 in o/r");
    assert!(!first.contains("Work in progress"), "{first}");
    let second = fixture.prompt(BOB, "Resolve issue #12 in o/r");
    let line = second
        .lines()
        .find(|line| line.contains("Work in progress"))
        .unwrap_or_else(|| panic!("no line in {second:?}"));
    for part in [
        "area: B",
        "limit of 1",
        ALICE,
        ".langspan/work-mix.json",
        "not a block",
    ] {
        assert!(line.contains(part), "{part} missing from {line}");
    }
    assert!(!line.contains(BOB), "{line}");
    let other = fixture.prompt(CAROL, "Resolve issue #13 in o/r");
    assert!(!other.contains("Work in progress"), "{other}");
}

#[test]
fn without_a_limit_nothing_is_said() {
    for (name, kept) in [("nofile", None), ("nolimit", Some(serde_json::Value::Null))] {
        let fixture = Fixture::new(name, kept);
        fixture.prompt(ALICE, "Resolve issue #11 in o/r");
        let second = fixture.prompt(BOB, "Resolve issue #12 in o/r");
        assert!(!second.contains("Work in progress"), "{name}: {second}");
    }
}
