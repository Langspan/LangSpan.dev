use super::*;
use std::os::unix::fs::PermissionsExt;

fn script(path: &Path, contents: &str) {
    fs::write(path, contents).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn simultaneous_submissions_land_without_a_fetch_error() {
    let w = World::new();
    let one = w.commit("Alice", "one", "1");
    let two = w.commit("Bob", "two", "2");
    let hooks = w.work().join(".git/hooks");
    script(
        &hooks.join("reference-transaction"),
        r#"#!/bin/sh
if test "$1" = prepared && grep -q 'refs/langspan/land/' && mkdir .git/first-fetch 2>/dev/null; then
    sleep 1
fi
exit 0
"#,
    );
    let trace = w.base.join("git-trace");
    let launch = |oid| {
        Owned::spawn(&mut w.command(
            &["land", oid, "--submit", "--json", "--session", "s1"],
            &[("GIT_TRACE2_EVENT", &trace)],
        ))
    };
    let children = [launch(&one), launch(&two)];
    let receipts = children.map(|child| {
        let output = child.wait_with_output();
        assert!(output.status.success(), "{}", text(&output));
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        terminal(Path::new(reply["receipt"].as_str().unwrap()))
    });
    assert_eq!(
        receipts.each_ref().map(|r| &r["result"]),
        ["landed", "landed"],
        "{receipts:?}"
    );
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
    assert_eq!(w.hub_file("two").as_deref(), Some("2"));
    let events = fs::read_to_string(trace).unwrap();
    assert!(events.contains("fetch"));
    assert!(
        !events.contains("cannot lock ref") && !events.contains("Unable to create"),
        "{events}"
    );
}

fn fail_fetches(w: &World, limit: usize) {
    script(
        &w.work().join(".git/upload"),
        &format!(
            r#"#!/bin/sh
echo fetch >> .git/fetches
if test "$(wc -l < .git/fetches)" -le {limit}; then exit 1; fi
exec git-upload-pack "$@"
"#
        ),
    );
    git(
        &w.work(),
        &["config", "remote.origin.uploadpack", ".git/upload"],
    );
}

fn owner_log(receipt: &Path) -> String {
    fs::read_to_string(receipt.with_file_name("owner.log")).unwrap()
}

#[test]
fn transient_fetch_lands_and_logs_the_failure() {
    let w = World::new();
    let oid = w.commit("Alice", "one", "1");
    fail_fetches(&w, 1);
    let path = submit(&w, &oid, &[]);
    let r = terminal(&path);
    assert_eq!(r["result"], "landed", "{r}");
    assert!(owner_log(&path).contains("fetch"));
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
}

#[test]
fn exhausted_fetch_names_attempts_and_recovery() {
    let w = World::new();
    let oid = w.commit("Alice", "one", "1");
    fail_fetches(&w, 100);
    let base = w.hub_trunk();
    let path = submit(&w, &oid, &[]);
    let r = terminal(&path);
    let attempts = fs::read_to_string(w.work().join(".git/fetches"))
        .unwrap()
        .lines()
        .count();
    assert_eq!(r["result"], "failed", "{r}");
    assert!((2..=5).contains(&attempts), "{attempts}");
    let detail = r["detail"].to_string().to_lowercase();
    for expected in ["fetch", "submit", &attempts.to_string()] {
        assert!(detail.contains(expected), "{r}");
    }
    assert!(owner_log(&path).matches("fetch").count() >= attempts);
    assert_eq!(w.hub_trunk(), base);
}

#[test]
fn resubmitting_failed_ids_preserves_the_first_receipt() {
    let w = World::new();
    let oid = w.commit("Alice", "one", "1");
    fail_fetches(&w, 100);
    let first = submit(&w, &oid, &[]);
    let failed = terminal(&first);
    assert_eq!(failed["result"], "failed", "{failed}");
    git(
        &w.work(),
        &["config", "--unset", "remote.origin.uploadpack"],
    );
    let next = submit(&w, &oid, &[]);
    assert_ne!(first, next);
    let landed = terminal(&next);
    assert_eq!(landed["result"], "landed", "{landed}");
    assert_eq!(read(&first), failed);
    assert_eq!(submit(&w, &oid, &[]), next);
    assert_eq!(read(&next), landed);
}

#[test]
fn gate_failure_writes_the_cause_to_the_owner_log() {
    let w = World::new();
    let oid = w.commit("Alice", "fail.txt", "broken");
    let path = submit(&w, &oid, &[]);
    let r = terminal(&path);
    assert_eq!(r["result"], "check_failed", "{r}");
    assert!(
        owner_log(&path).contains("fail.txt"),
        "{}",
        owner_log(&path)
    );
}

#[test]
fn interrupted_push_retries_only_after_confirming_the_remote_base() {
    let w = World::new();
    let oid = w.commit("Alice", "one", "1");
    script(
        &w.work().join(".git/receive"),
        r#"#!/bin/sh
if mkdir .git/disconnected 2>/dev/null; then exit 1; fi
exec git-receive-pack "$@"
"#,
    );
    git(
        &w.work(),
        &["config", "remote.origin.receivepack", ".git/receive"],
    );
    let path = submit(&w, &oid, &[]);
    let r = terminal(&path);
    assert_eq!(r["result"], "landed", "{r}");
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
    assert_eq!(git(&w.hub(), &["rev-list", "--count", "trunk"]).trim(), "2");
    assert!(owner_log(&path).contains("push"));
}

#[test]
fn expired_turn_is_reacquired_before_pushing() {
    let w = World::new();
    let oid = w.commit("Alice", "one", "1");
    let hold = w.base.join("release");
    let started = w.base.join("started");
    let path = submit(
        &w,
        &oid,
        &[
            ("LAND_HOLD", &hold),
            ("LANGSPAN_TEST_GATE_PATH", &started),
            (TURN_TTL, Path::new("1000")),
        ],
    );
    support::wait_until("the gate to start", Duration::from_secs(15), || {
        started.exists()
    });
    let owner = read(&path)["owner_pid"].as_u64().unwrap().to_string();
    let signal = |flag: &str| {
        assert!(
            Process::new("kill")
                .args([flag, &owner])
                .status()
                .unwrap()
                .success()
        )
    };
    signal("-STOP");
    let expired = std::panic::catch_unwind(|| {
        support::wait_until("the turn to expire", Duration::from_secs(10), || {
            w.queue()["holder"].is_null()
        })
    });
    signal("-CONT");
    fs::write(hold, "").unwrap();
    expired.unwrap();
    let r = terminal(&path);
    assert_eq!(r["result"], "landed", "{r}");
    assert!(
        owner_log(&path).contains("turn_lost"),
        "{}",
        owner_log(&path)
    );
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
}
