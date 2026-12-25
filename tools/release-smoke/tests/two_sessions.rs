#![cfg(unix)]

use release_smoke::two_sessions::{self, Seen};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const PROGRAM: &str = r##"#!/bin/sh
here=${0%/*}
if [ "$1" = daemon ]; then
  echo '"event":"daemon_ready"' >&2
  DAEMON
fi
n=$(($(cat "$here/calls" 2>/dev/null || echo 0) + 1))
echo $n > "$here/calls"
grep -q '"session_id"' || exit 1
case $n in
1) echo '"coverage":"admitted"' >&2 ;;
2) SECOND ;;
3) ;;
4) AFTERWARDS ;;
esac
"##;
const REFUSED: &str = r#"echo '{"permissionDecision":"deny","permissionDecisionReason":"LangSpan coordination conflict. held by alice"}'"#;
const ADMITTED: &str = r#"echo '"coverage":"admitted"' >&2"#;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn judged(name: &str, daemon: &str, second: &str, afterwards: &str) -> Result<String, String> {
    let dir = Dir(std::env::temp_dir().join(format!("two-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let program = dir.0.join("langspan");
    let text = PROGRAM
        .replace("DAEMON", daemon)
        .replace("SECOND", second)
        .replace("AFTERWARDS", afterwards);
    std::fs::write(&program, text).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let seen: Seen = two_sessions::run(&dir.0.join("two"), |work: &Path| {
        let mut command = Command::new(&program);
        command.current_dir(work);
        command
    })?;
    two_sessions::verdict(&seen)
}

const STAYS: &str = "exec sleep 60";

#[test]
fn a_program_that_refuses_the_second_session_and_then_admits_it_passes() {
    judged("good", STAYS, REFUSED, ADMITTED).unwrap();
}

#[test]
fn a_program_that_admits_the_second_session_while_the_file_is_held_fails() {
    let error = judged("admits", STAYS, ADMITTED, ADMITTED).unwrap_err();
    assert!(error.contains("was not refused"), "{error}");
}

#[test]
fn a_refusal_without_the_conflict_notice_fails() {
    let silent = REFUSED.replace("LangSpan coordination conflict", "");
    let error = judged("silent", STAYS, &silent, ADMITTED).unwrap_err();
    assert!(error.contains("without the conflict notice"), "{error}");
}

#[test]
fn a_hold_that_never_ends_or_a_hook_that_says_nothing_fails() {
    for (name, afterwards) in [("held", REFUSED), ("nothing", ":")] {
        let error = judged(name, STAYS, REFUSED, afterwards).unwrap_err();
        assert!(error.contains("was not admitted once"), "{error}");
    }
}

#[test]
fn a_hook_that_crashes_fails() {
    let error = judged("crashes", STAYS, "kill -SEGV $$", ADMITTED).unwrap_err();
    assert!(error.contains("SIGSEGV"), "{error}");
}

#[test]
fn a_process_left_behind_fails() {
    let leaves = r#"perl -e 'setpgrp(0, 0); $0 = "@ARGV"; sleep 5' "$3" </dev/null >/dev/null 2>&1 &
  exec sleep 60"#;
    let error = judged("left", leaves, REFUSED, ADMITTED).unwrap_err();
    assert!(error.contains("left behind"), "{error}");
}
