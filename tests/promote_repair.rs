#![cfg(unix)]
//! Promotion failure routing, deduplication, repeat-promotion suppression and
//! focused repair verification (issue #1044).
//!
//! Runs the real `langspan` binary against real Git repositories, a bare
//! remote, a real coordinator daemon and a stand-in `gh` script with zero
//! network calls and zero fixed sleeps.

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

#[path = "promote_repair/hosted.rs"]
mod hosted;
mod support;
use support::{Owned, git};

const HOST_CHECK: &str = if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Linux"
};
const HOST_BUILD: &str = if cfg!(target_os = "macos") {
    "macOS build"
} else {
    "Linux build"
};

const URL: &str = "https://github.com/acme/shop.git";

/// Stand-in `gh` script that records every invocation in `calls/N`, answers
/// `api`, `run view`, `pr list`, `pr create`, `pr close` and `pr merge`
/// deterministically from files in its directory.
const GH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
mkdir -p "$dir/calls"
printf '%s\0' "$@" > "$dir/calls/$(ls "$dir/calls" | wc -l | tr -d ' ')"
if [ "$1" = api ]; then
  case "$2" in
    repos/acme/shop/actions/workflows/check.yml/runs\?*)
      sha=${2#*head_sha=}
      exec cat "$dir/run-${sha%%&*}.json" ;;
    repos/acme/shop/actions/runs/42/attempts/1/jobs\?*)
      exec cat "$dir/jobs.json" ;;
    repos/acme/shop/actions/jobs/2)
      exec cat "$dir/failed-job.json" ;;
  esac
  exec cat "$dir/rules.json"
fi
if [ "$1 $2" = "run view" ]; then
  while [ $# -gt 0 ]; do [ "$1" = --job ] && job=$2; shift; done
  if [ -f "$dir/log-$job.txt" ]; then
    exec cat "$dir/log-$job.txt"
  fi
  exit 1
fi
case "$1 $2" in
  "issue list") cat "$dir/issues.json" 2>/dev/null || echo '[]' ;;
  "pr view") exec cat "$dir/merged-checks.json" ;;
  "repo view") echo '{"mergeCommitAllowed":false,"squashMergeAllowed":true}' ;;
  "pr list")
    while [ $# -gt 0 ]; do [ "$1" = --state ] && state=$2; shift; done
    cat "$dir/$state.json" 2>/dev/null || echo "[]" ;;
  "pr create")
    if [ -f "$dir/new-open.json" ]; then cp "$dir/new-open.json" "$dir/open.json"; fi
    n=$(cat "$dir/next_pr" 2>/dev/null || echo 1039)
    echo $((n + 1)) > "$dir/next_pr"
    echo "https://github.com/acme/shop/pull/$n" ;;
  "pr close")
    echo '[]' > "$dir/open.json" ;;
  "pr merge")
    auto=0
    while [ $# -gt 0 ]; do
      [ "$1" = --match-head-commit ] && head=$2
      [ "$1" = --auto ] && auto=1
      shift
    done
    if [ "$auto" = 0 ]; then
      hub="$dir/../hub.git"
      tree=$(git --git-dir="$hub" rev-parse "$head^{tree}")
      squash=$(git --git-dir="$hub" -c user.name=gh -c user.email=gh@example.invalid \
        commit-tree "$tree" -p refs/heads/main -m "feat: land from trunk")
      git --git-dir="$hub" update-ref refs/heads/main "$squash"
    fi ;;
esac
"#;

/// Compile the fixture as two crates so Rust checks visibility on this host.
const FOCUSED_CHECK: &str = r#"#!/bin/sh
set -eu
cat > repair_state.rs <<'RS'
include!("crates/langspan-core/src/state.rs");
impl State { pub fn workspaces(&self) -> usize { self.workspaces } }
RS
cat > repair_consumer.rs <<'RS'
use api::State;
include!("src/daemon/prepare.rs");
RS
rustc --edition 2024 --crate-name api --crate-type rlib repair_state.rs -o libapi.rlib
rustc --edition 2024 --crate-type lib --extern api=libapi.rlib repair_consumer.rs
"#;

struct World {
    base: PathBuf,
    daemon: Owned,
}

impl Drop for World {
    fn drop(&mut self) {
        self.daemon.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new(with_repair_check: bool) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-promote-repair-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("bin")).unwrap();
        let gh = base.join("bin/gh");
        fs::write(&gh, GH).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            base.join("bin/rules.json"),
            json!([{
                "type": "required_status_checks",
                "parameters": {
                    "required_status_checks": [
                        {"context": HOST_CHECK},
                        {"context": "Content"}
                    ]
                }
            }])
            .to_string(),
        )
        .unwrap();

        let hub = base.join("hub.git");
        let hub_str = hub.to_str().unwrap();
        git(
            &base,
            &["init", "-q", "--bare", "--initial-branch=main", hub_str],
        );
        git(&base, &["init", "-q", "--initial-branch=main", "work"]);
        let work = base.join("work");
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["remote", "add", "origin", URL]);
        git(&work, &["config", &format!("url.{hub_str}.insteadOf"), URL]);

        fs::create_dir_all(work.join(".langspan")).unwrap();
        fs::create_dir_all(work.join("scripts")).unwrap();
        fs::create_dir_all(work.join("src/daemon")).unwrap();
        fs::create_dir_all(work.join("crates/langspan-core/src")).unwrap();

        let check_script = work.join("scripts/focused-compile.sh");
        fs::write(&check_script, FOCUSED_CHECK).unwrap();
        fs::set_permissions(&check_script, fs::Permissions::from_mode(0o755)).unwrap();

        let mut land_cfg = json!({
            "version": 1,
            "onto": "trunk",
            "gate": ["true"],
            "snapshot": true
        });
        if with_repair_check {
            land_cfg["repair_checks"] = json!({
                (HOST_CHECK): ["sh", "scripts/focused-compile.sh"]
            });
        }
        fs::write(work.join(".langspan/land.json"), land_cfg.to_string()).unwrap();
        fs::write(
            work.join("crates/langspan-core/src/state.rs"),
            "pub struct State { pub workspaces: usize }\n",
        )
        .unwrap();
        fs::write(
            work.join("src/daemon/prepare.rs"),
            "fn read(state: &State) {\n    let _ = state.workspaces;\n}\n",
        )
        .unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "chore: initial"]);
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "-b", "trunk"]);
        git(&work, &["push", "-q", "origin", "trunk"]);

        let state = base.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let daemon = support::coordinator(&state);
        let world = Self { base, daemon };

        let added = world.run(&[
            "workspace",
            "add",
            "app",
            work.to_str().unwrap(),
            "--request-id",
            "ws-add",
        ]);
        assert!(added.status.success(), "{added:?}");
        world
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn hub(&self, args: &[&str]) -> String {
        git(&self.base.join("hub.git"), args).trim().to_owned()
    }

    fn register_session(&self, session: &str) {
        let out = self.run(&[
            "session",
            "start",
            session,
            "app",
            "--request-id",
            &format!("reg-{session}"),
        ]);
        assert!(out.status.success(), "{out:?}");
    }

    fn end_session(&self, session: &str) {
        let req = langspan::protocol::Request::new(
            format!("end-{session}"),
            langspan_core::Command::SessionEnd {
                session_id: session.to_owned(),
                trail: None,
            },
        );
        let resp = langspan::ipc::client::call(&self.base.join("state"), &req).unwrap();
        assert!(
            matches!(resp.outcome, langspan_core::Outcome::SessionEnded { .. }),
            "{resp:?}"
        );
    }

    fn write_job_log(&self, job_id: &str, text: &str) {
        fs::write(self.base.join(format!("bin/log-{job_id}.txt")), text).unwrap();
    }

    fn set_open(&self, pulls: Value) {
        fs::write(self.base.join("bin/open.json"), pulls.to_string()).unwrap();
    }

    fn calls(&self) -> Vec<Vec<String>> {
        let dir = self.base.join("bin/calls");
        let mut calls = Vec::new();
        for n in 0.. {
            let Ok(text) = fs::read_to_string(dir.join(n.to_string())) else {
                break;
            };
            calls.push(text.split_terminator('\0').map(str::to_owned).collect());
        }
        let _ = fs::remove_dir_all(&dir);
        calls
    }

    fn command(&self, args: &[&str]) -> Command {
        let path = format!(
            "{}:{}",
            self.base.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .current_dir(self.work())
            .env("PATH", path)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn promote(&self, flags: &[&str]) -> (i32, Value) {
        let output = self.run(&[&["promote", "--json"], flags].concat());
        let value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
            json!({
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr)
            })
        });
        (output.status.code().unwrap(), value)
    }

    fn land_commit(&self, session: &str, file: &str, content: &str, message: &str) -> String {
        let work = self.work();
        let full = work.join(file);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full, content).unwrap();
        git(&work, &["add", file]);
        git(&work, &["commit", "-q", "-m", message]);
        let commit = git(&work, &["rev-parse", "HEAD"]).trim().to_owned();
        let out = self.run(&["land", "--json", "--session", session, &commit]);
        let body: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
            json!({
                "stdout": String::from_utf8_lossy(&out.stdout),
                "stderr": String::from_utf8_lossy(&out.stderr)
            })
        });
        assert_eq!(out.status.code(), Some(0), "land failed: {body}");
        body["landing"]["landing"]["commit_oid"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn messages(&self) -> Vec<Value> {
        let (state, _) =
            langspan::ipc::client::status_from(&self.base.join("state"), &["messages"]).unwrap();
        state
            .messages()
            .get("app")
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|msg| serde_json::to_value(msg).unwrap())
            .collect()
    }
}

/// Deterministic replay of the `#1039 -> #1040 -> #1041` sequence:
/// 1. First required platform failure on `#1039` routes ONE bounded notice (with
///    candidate SHA, job URL, source location and quoted log data) to the
///    responsible landing session and records failure-to-notice timing.
/// 2. Duplicate poll / follower restart sends ZERO additional notices.
/// 3. Unrelated dashboard landing `#1040` does NOT close `#1039`, push a repeat
///    snapshot branch or open a repeat PR, and emits ZERO extra notices.
/// 4. An incomplete fix declaring `Fixes-promotion:` fails the focused native
///    check and still suppresses full promotion.
/// 5. The modeled repair `#1041` passes the focused native check, closes `#1039`,
///    opens full promotion PR `#1041` (carrying `#1040` + `#1041`), receives a simulated green
///    CI result, merges to `main`, merges back and records failure-to-corrected timing.
#[test]
fn replays_1039_1040_1041_routes_once_suppresses_unrelated_verifies_fix_and_merges() {
    let w = World::new(true);
    w.register_session("codex.worker-a");
    w.register_session("codex.worker-b");

    // Step 1: worker-a lands #1039 (makes State.workspaces private; breaks Linux-only prepare.rs).
    let sha_1039 = w.land_commit(
        "codex.worker-a",
        "crates/langspan-core/src/state.rs",
        "pub struct State { pub(crate) workspaces: usize }\n",
        "refactor(core): make State fields pub(crate)",
    );
    w.calls();

    // Open #1039 snapshot PR.
    let (code, opened) = w.promote(&["--merge"]);
    assert_eq!(
        (code, opened["result"].as_str()),
        (0, Some("auto_merge_requested")),
        "{opened}"
    );
    let branch_1039 = format!("promote/{}", &sha_1039[..12]);
    assert!(w.hub(&["rev-parse", &branch_1039]).starts_with(&sha_1039));

    // GitHub reports #1039 required Linux failure (+ earlier Linux build sub-job + non-required CLA failure).
    let job_url = "https://github.com/acme/shop/actions/runs/46880253133/job/143457077299";
    w.write_job_log(
        "143457077299",
        concat!(
            "Linux build\tBuild\t2026-12-02T12:23:13.8605268Z \x1b[1;31merror[E0616]\x1b[0m: field `workspaces` of struct `langspan_core::State` is private\n",
            "Linux build\tBuild\t2026-12-02T12:23:13.8605936Z    --> src/daemon/prepare.rs:2:19\n",
            "Linux build\tBuild\t2026-12-02T12:23:14.0000000Z error: could not compile `langspan`\n",
        ),
    );
    w.set_open(json!([{
        "number": 1039,
        "url": "https://github.com/acme/shop/pull/1039",
        "title": "chore: land 1 change(s) from trunk",
        "body": "body",
        "headRefOid": sha_1039,
        "headRefName": branch_1039,
        "statusCheckRollup": [
            {"name": "CLA signatures", "status": "COMPLETED", "conclusion": "FAILURE",
             "detailsUrl": "https://github.com/acme/shop/actions/runs/999/job/1",
             "completedAt": "2026-12-02T12:21:30Z"},
            {"name": "Content", "status": "COMPLETED", "conclusion": "SUCCESS",
             "completedAt": "2026-12-02T12:21:43Z"},
            {"name": HOST_BUILD, "status": "COMPLETED", "conclusion": "FAILURE",
             "detailsUrl": job_url,
             "completedAt": "2026-12-02T12:23:27Z"},
            {"name": HOST_CHECK, "status": "COMPLETED", "conclusion": "FAILURE",
             "detailsUrl": "https://github.com/acme/shop/actions/runs/46880253133/job/143458433529",
             "completedAt": "2026-12-02T12:23:51Z"}
        ]
    }]));
    w.calls();

    let (code, red) = w.promote(&["--merge"]);
    assert_eq!(
        (
            code,
            red["result"].as_str(),
            red["line"]["verdict"].as_str()
        ),
        (1, Some("checks_failed"), Some("red")),
        "{red}"
    );
    let r = &red["repair"];
    assert_eq!(r["candidate"].as_str(), Some(sha_1039.as_str()), "{r}");
    assert_eq!(r["check"].as_str(), Some(HOST_CHECK), "{r}");
    assert_eq!(r["job"].as_str(), Some(HOST_BUILD), "{r}");
    assert_eq!(r["job_url"].as_str(), Some(job_url), "{r}");
    assert_eq!(r["kind"].as_str(), Some("reproducible"), "{r}");
    assert_eq!(
        r["location"].as_str(),
        Some("src/daemon/prepare.rs:2"),
        "{r}"
    );
    assert_eq!(
        r["routed_to"].as_str(),
        Some("session:codex.worker-a"),
        "{r}"
    );
    assert_eq!(r["notice_sent"].as_bool(), Some(true), "{r}");
    let notified = r["notified_at_ms"].as_u64().unwrap();
    assert_eq!(
        r["failure_to_notice_ms"].as_u64().unwrap(),
        notified.saturating_sub(1_796_214_207_000)
    );

    let msgs = w.messages();
    assert_eq!(msgs.len(), 1, "exactly one notice sent: {msgs:?}");
    assert_eq!(msgs[0]["to"]["kind"], "session");
    assert_eq!(msgs[0]["to"]["session_id"], "codex.worker-a");
    let text = msgs[0]["text"].as_str().unwrap();
    assert!(text.contains(&sha_1039), "{text}");
    assert!(text.contains(job_url), "{text}");
    assert!(text.contains("src/daemon/prepare.rs:2"), "{text}");
    assert!(text.contains("log data: \""), "{text}");

    // Step 2: Duplicate poll / follower restart on #1039 sends NO second notice.
    let (code, dup) = w.promote(&["--merge"]);
    assert_eq!(
        (code, dup["repair"]["notice_sent"].as_bool()),
        (1, Some(false))
    );
    assert_eq!(w.messages().len(), 1, "still only one notice after restart");

    // Step 3: Unrelated #1040 (dashboard change) reaches origin/trunk.
    let work = w.work();
    git(&work, &["fetch", "-q", "origin", "trunk"]);
    git(&work, &["checkout", "-q", "-B", "trunk", "origin/trunk"]);
    fs::write(
        work.join("src/dashboard.rs"),
        "// unrelated dashboard change\n",
    )
    .unwrap();
    git(&work, &["add", "src/dashboard.rs"]);
    git(
        &work,
        &["commit", "-q", "-m", "feat(dashboard): unrelated change"],
    );
    let sha_1040 = git(&work, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&work, &["push", "-q", "origin", "trunk"]);
    w.calls();

    for attempt in 0..2 {
        let (code, held) = w.promote(&["--merge"]);
        assert_eq!(
            (
                code,
                held["result"].as_str(),
                held["repair"]["suppressed"].as_bool()
            ),
            (1, Some("repair_pending"), Some(true)),
            "attempt {attempt}: {held}"
        );
        assert_eq!(held["repair"]["notice_sent"].as_bool(), Some(false));
        let calls = w.calls();
        assert!(
            calls.iter().all(|c| c[1] != "close" && c[1] != "create"),
            "no repeat PR closed or opened for #1040: {calls:?}"
        );
        let branch_1040 = format!("promote/{}", &sha_1040[..12]);
        assert_eq!(
            git(&work, &["ls-remote", "origin", &branch_1040]).trim(),
            "",
            "no snapshot branch pushed for unrelated #1040"
        );
    }
    assert_eq!(
        w.messages().len(),
        1,
        "unchanged failure still has 1 notice"
    );

    // Step 4: An incomplete fix declares Fixes-promotion but still breaks Linux.
    let bad_fix = w.land_commit(
        "codex.worker-a",
        "src/daemon/prepare.rs",
        "fn read(state: &State) {\n    let _ = state.workspaces; // still broken\n}\n",
        &format!(
            "fix(core): incomplete attempt\n\nFixes-promotion: {}",
            &sha_1039[..12]
        ),
    );
    w.calls();
    let (code, bad_res) = w.promote(&["--merge"]);
    assert_eq!(
        (
            code,
            bad_res["result"].as_str(),
            bad_res["repair"]["focused_check"].as_str(),
            bad_res["repair"]["suppressed"].as_bool()
        ),
        (1, Some("repair_pending"), Some("failed"), Some(true)),
        "{bad_res}"
    );
    let calls = w.calls();
    assert!(
        calls.iter().all(|c| c[1] != "close" && c[1] != "create"),
        "failed focused check must not launch full promotion: {calls:?}"
    );
    let branch_bad = format!("promote/{}", &bad_fix[..12]);
    assert_eq!(git(&work, &["ls-remote", "origin", &branch_bad]).trim(), "");

    // Step 5: Real repair #1041 fixes prepare.rs and lands with Fixes-promotion.
    let sha_1041 = w.land_commit(
        "codex.worker-a",
        "src/daemon/prepare.rs",
        "fn read(state: &State) {\n    let _ = state.workspaces();\n}\n",
        &format!("fix(core): read State through its accessors\n\nFixes-promotion: {sha_1039}"),
    );
    w.calls();

    let (code, retried) = w.promote(&["--merge"]);
    assert_eq!(
        (code, retried["result"].as_str()),
        (0, Some("auto_merge_requested")),
        "{retried}"
    );
    assert_eq!(retried["repair"]["focused_check"].as_str(), Some("passed"));
    assert_eq!(
        retried["repair"]["first_corrected_candidate"].as_str(),
        Some(sha_1041.as_str())
    );
    assert!(
        retried["repair"]["failure_to_corrected_ms"]
            .as_u64()
            .is_some()
    );
    let calls = w.calls();
    assert!(
        calls.iter().any(|c| c[1] == "close"),
        "closed failed #1039: {calls:?}"
    );
    let create = calls.iter().find(|c| c[1] == "create").unwrap();
    let branch_1041 = format!("promote/{}", &sha_1041[..12]);
    assert!(create.iter().any(|w| w == &branch_1041), "{create:?}");
    // The new promotion carries both #1040 (unrelated ready work) and #1041 (repair).
    let body_pos = create.iter().position(|w| w == "--body").unwrap();
    let body = &create[body_pos + 1];
    assert!(body.contains("unrelated change"), "{body}");
    assert!(body.contains("read State through its accessors"), "{body}");

    // Step 6: Full promotion CI passes on #1041 -> merges to main and clears red line.
    w.set_open(json!([{
        "number": 1041,
        "url": "https://github.com/acme/shop/pull/1041",
        "title": "feat: land 4 change(s) from trunk",
        "body": body,
        "headRefOid": sha_1041,
        "headRefName": branch_1041,
        "statusCheckRollup": [
            {"name": HOST_CHECK, "status": "COMPLETED", "conclusion": "SUCCESS"},
            {"name": "Content", "status": "COMPLETED", "conclusion": "SUCCESS"}
        ]
    }]));
    let (code, green) = w.promote(&["--merge"]);
    assert_eq!(
        (
            code,
            green["result"].as_str(),
            green["line"]["verdict"].as_str()
        ),
        (0, Some("merge_requested"), Some("green")),
        "{green}"
    );
    assert_eq!(
        green["repair"]["first_corrected_candidate"].as_str(),
        Some(sha_1041.as_str())
    );
    assert!(green["repair"]["failure_to_notice_ms"].as_u64().is_some());
    assert!(
        green["repair"]["failure_to_corrected_ms"]
            .as_u64()
            .is_some()
    );
    assert_eq!(green["merged_back"]["result"].as_str(), Some("merged"));
    // main now contains the repaired code.
    assert!(
        w.hub(&["show", "main:src/daemon/prepare.rs"])
            .contains("state.workspaces()")
    );
}

#[test]
fn falls_back_visibly_to_owner_when_session_ended_or_attribution_is_ambiguous() {
    // Subcase A: responsible landing session has ended.
    let w = World::new(false);
    w.register_session("codex.ended");
    let sha = w.land_commit(
        "codex.ended",
        "crates/langspan-core/src/state.rs",
        "pub struct State { pub(crate) workspaces: usize }\n",
        "refactor(core): private field",
    );
    w.end_session("codex.ended");
    w.write_job_log(
        "555",
        "error[E0616]: field `workspaces` is private\n  --> src/daemon/prepare.rs:2:19\n",
    );
    w.set_open(json!([{
        "number": 10,
        "url": "https://github.com/acme/shop/pull/10",
        "title": "t",
        "body": "b",
        "headRefOid": sha,
        "headRefName": format!("promote/{}", &sha[..12]),
        "statusCheckRollup": [{
            "name": HOST_CHECK, "status": "COMPLETED", "conclusion": "FAILURE",
            "detailsUrl": "https://github.com/acme/shop/actions/runs/50/job/555"
        }]
    }]));
    // Simulate an unavailable owner inbox. Keeping the active failure must not
    // suppress delivery once the destination is writable again.
    let owner_dir = w.base.join("state/promote-repair/owner");
    fs::write(&owner_dir, "unavailable").unwrap();
    let (_, unsent) = w.promote(&["--merge"]);
    assert_eq!(unsent["repair"]["notice_sent"], false);
    assert!(unsent["repair"]["notified_at_ms"].is_null());
    fs::remove_file(&owner_dir).unwrap();
    let (code, res) = w.promote(&["--merge"]);
    assert_eq!(
        (code, res["result"].as_str()),
        (1, Some("checks_failed")),
        "{res}"
    );
    assert_eq!(res["repair"]["routed_to"].as_str(), Some("owner"));
    assert!(
        res["repair"]["fallback_reason"]
            .as_str()
            .unwrap()
            .contains("has ended"),
        "{res}"
    );
    assert!(
        res["repair"]["next_step"]
            .as_str()
            .unwrap()
            .contains("Fixes-promotion:")
    );
    assert_eq!(res["repair"]["notice_sent"].as_bool(), Some(true));
    let msgs = w.messages();
    assert!(msgs.is_empty(), "an owner notice must not be broadcast");

    // A later normal CLI invocation surfaces the retained owner diagnostic.
    let human = w.run(&["promote", "--merge"]);
    let report = String::from_utf8(human.stdout).unwrap();
    for expected in ["Owner fallback:", "Fixes-promotion:", "workspaces", &sha] {
        assert!(report.contains(expected), "{report}");
    }

    // Duplicate poll does not spam owner.
    let (_, dup) = w.promote(&["--merge"]);
    assert_eq!(dup["repair"]["notice_sent"].as_bool(), Some(false));
    assert!(w.messages().is_empty());

    let notice_path = fs::read_dir(&owner_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let notice: Value = serde_json::from_slice(&fs::read(notice_path).unwrap()).unwrap();
    assert!(notice["text"].as_str().unwrap().contains(&sha));

    w.register_session("codex.fix");
    w.land_commit(
        "codex.fix",
        "src/daemon/prepare.rs",
        "// candidate repair",
        &format!("fix: change reported file\n\nFixes-promotion: {sha}"),
    );
    w.calls();
    let (status, hold) = w.promote(&["--merge"]);
    assert_eq!(status, 1, "{hold}");
    assert_eq!(hold["result"], "repair_pending");
    assert_eq!(hold["repair"]["focused_check"], "not_configured");
    assert!(hold["repair"]["first_corrected_candidate"].is_null());
    assert!(
        w.calls()
            .iter()
            .all(|c| !matches!(c[1].as_str(), "create" | "close"))
    );

    // A platform-specific defect cannot be verified by running a command on
    // another OS, even when the local command would succeed.
    let work = w.work();
    let config_path = work.join(".langspan/land.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    config["repair_checks"] = json!({"*": ["true"]});
    fs::write(config_path, config.to_string()).unwrap();
    git(&work, &["add", ".langspan/land.json"]);
    git(
        &work,
        &["commit", "-q", "-m", "configure local focused command"],
    );
    let state_path = fs::read_dir(w.base.join("state/promote-repair"))
        .unwrap()
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().starts_with("repo-"))
        .unwrap()
        .path();
    let mut state: Value = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    state["active"]["platform"] = json!(if cfg!(target_os = "linux") {
        "macos"
    } else {
        "linux"
    });
    fs::write(&state_path, state.to_string()).unwrap();
    let (status, incompatible) = w.promote(&["--merge"]);
    assert_eq!(status, 1, "{incompatible}");
    assert_eq!(
        incompatible["repair"]["focused_check"],
        "platform_unavailable"
    );
    assert!(incompatible["repair"]["first_corrected_candidate"].is_null());

    fs::write(&state_path, b"invalid repair state").unwrap();
    w.calls();
    let (status, corrupt) = w.promote(&["--merge"]);
    assert_ne!(status, 0, "{corrupt}");
    assert!(
        corrupt
            .to_string()
            .contains("invalid promotion repair state"),
        "{corrupt}"
    );
    assert!(
        w.calls()
            .iter()
            .all(|c| !matches!(c[1].as_str(), "create" | "close"))
    );

    // Subcase B: two live sessions landed commits; neither touched blamed prepare.rs -> ambiguous.
    let w2 = World::new(false);
    w2.register_session("codex.one");
    w2.register_session("codex.two");
    let _ = w2.land_commit("codex.one", "a.txt", "a\n", "feat: a");
    let sha2 = w2.land_commit(
        "codex.two",
        "crates/langspan-core/src/state.rs",
        "pub struct State { pub(crate) workspaces: usize }\n",
        "refactor: private",
    );
    w2.write_job_log(
        "777",
        "error[E0616]: field `workspaces` is private\n  --> src/daemon/prepare.rs:2:19\n",
    );
    w2.set_open(json!([{
        "number": 11,
        "url": "https://github.com/acme/shop/pull/11",
        "title": "t",
        "body": "b",
        "headRefOid": sha2,
        "headRefName": format!("promote/{}", &sha2[..12]),
        "statusCheckRollup": [{
            "name": HOST_CHECK, "status": "COMPLETED", "conclusion": "FAILURE",
            "detailsUrl": "https://github.com/acme/shop/actions/runs/70/job/777"
        }]
    }]));
    let (code, res2) = w2.promote(&["--merge"]);
    assert_eq!(code, 1, "{res2}");
    assert_eq!(res2["repair"]["routed_to"].as_str(), Some("owner"));
    assert!(
        res2["repair"]["fallback_reason"]
            .as_str()
            .unwrap()
            .contains("ambiguous"),
        "{res2}"
    );
    assert!(w2.messages().is_empty());

    // Replay with one unknown landing: the remaining attributed commit is
    // unrelated, so it cannot make its session responsible for the batch.
    let directory = w2.base.join("state/promote-repair");
    for entry in fs::read_dir(&directory).unwrap().flatten() {
        if entry.file_name().to_string_lossy().starts_with("repo-") {
            fs::remove_file(entry.path()).unwrap();
        }
    }
    let path = directory.join("landings.json");
    let mut attributions: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    attributions["entries"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["session"] != "codex.two");
    fs::write(path, attributions.to_string()).unwrap();
    let (_, incomplete) = w2.promote(&["--merge"]);
    assert_eq!(incomplete["repair"]["routed_to"], "owner", "{incomplete}");
    assert!(
        incomplete["repair"]["fallback_reason"]
            .as_str()
            .unwrap()
            .contains("no recorded")
    );
    assert!(w2.messages().is_empty());
}

#[test]
fn infrastructure_failures_and_superseded_heads_are_handled_separately() {
    // Subcase A: Infrastructure failure (runner shutdown) does NOT suppress retry on newer head.
    let w = World::new(true);
    w.register_session("codex.worker-a");
    let sha1 = w.land_commit("codex.worker-a", "a.txt", "a\n", "feat: a");
    w.write_job_log(
        "888",
        "##[error]The runner has received a shutdown signal.\n",
    );
    w.set_open(json!([{
        "number": 20,
        "url": "https://github.com/acme/shop/pull/20",
        "title": "t",
        "body": "b",
        "headRefOid": sha1,
        "headRefName": format!("promote/{}", &sha1[..12]),
        "statusCheckRollup": [{
            "name": HOST_CHECK, "status": "COMPLETED", "conclusion": "FAILURE",
            "detailsUrl": "https://github.com/acme/shop/actions/runs/80/job/888"
        }]
    }]));
    let (code, infra) = w.promote(&["--merge"]);
    assert_eq!(code, 1, "{infra}");
    assert_eq!(infra["repair"]["kind"].as_str(), Some("infrastructure"));
    assert_eq!(infra["repair"]["notice_sent"].as_bool(), Some(true));

    // Newer unrelated commit arrives on trunk -> NOT suppressed for an infra failure!
    let work = w.work();
    git(&work, &["fetch", "-q", "origin", "trunk"]);
    git(&work, &["checkout", "-q", "-B", "trunk", "origin/trunk"]);
    fs::write(work.join("other.txt"), "other\n").unwrap();
    git(&work, &["add", "other.txt"]);
    git(&work, &["commit", "-q", "-m", "feat: other"]);
    let sha2 = git(&work, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&work, &["push", "-q", "origin", "trunk"]);
    w.calls();

    let (code, retried) = w.promote(&["--merge"]);
    assert_eq!(
        (code, retried["result"].as_str()),
        (0, Some("auto_merge_requested")),
        "infra failure must not suppress newer candidate: {retried}"
    );
    assert_eq!(retried["head"].as_str(), Some(sha2.as_str()));

    // Subcase B: Superseded head (trunk rewritten without failed commit) is NOT suppressed.
    let w2 = World::new(true);
    w2.register_session("codex.worker-a");
    let base_main = w2.hub(&["rev-parse", "main"]);
    let bad = w2.land_commit(
        "codex.worker-a",
        "crates/langspan-core/src/state.rs",
        "pub struct State { pub(crate) workspaces: usize }\n",
        "refactor: bad",
    );
    w2.write_job_log(
        "999",
        "error[E0616]: field `workspaces` is private\n  --> src/daemon/prepare.rs:2:19\n",
    );
    w2.set_open(json!([{
        "number": 21,
        "url": "https://github.com/acme/shop/pull/21",
        "title": "t",
        "body": "b",
        "headRefOid": bad,
        "headRefName": format!("promote/{}", &bad[..12]),
        "statusCheckRollup": [{
            "name": HOST_CHECK, "status": "COMPLETED", "conclusion": "FAILURE",
            "detailsUrl": "https://github.com/acme/shop/actions/runs/90/job/999"
        }]
    }]));
    let (code, failed) = w2.promote(&["--merge"]);
    assert_eq!(
        (code, failed["repair"]["kind"].as_str()),
        (1, Some("reproducible"))
    );

    // Rewrite trunk from main (dropping `bad` completely -> superseded head).
    let work2 = w2.work();
    git(&work2, &["checkout", "-q", "-B", "trunk", &base_main]);
    fs::write(work2.join("fresh.txt"), "fresh\n").unwrap();
    git(&work2, &["add", "fresh.txt"]);
    git(&work2, &["commit", "-q", "-m", "feat: fresh start"]);
    let fresh = git(&work2, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&work2, &["push", "-q", "--force", "origin", "trunk"]);
    w2.calls();

    let (code, superseded) = w2.promote(&["--merge"]);
    assert_eq!(
        (code, superseded["result"].as_str()),
        (0, Some("auto_merge_requested")),
        "superseded head must not be suppressed: {superseded}"
    );
    assert_eq!(superseded["head"].as_str(), Some(fresh.as_str()));
}
