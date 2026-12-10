use super::*;

mod written;

const MOVE_THEN_RECEIVE: &str = r#"#!/bin/sh
echo receive >> .git/receives
if test "$(wc -l < .git/receives)" -eq "$MOVE_ON"; then
    touch .git/pushing
    n=0; while test ! -f .git/release && test $n -lt 600; do sleep 0.05; n=$((n+1)); done
    if git --git-dir="$1" rev-parse -q --verify refs/heads/outside >/dev/null; then
        ahead=refs/heads/outside
    else
        ahead=$(echo outside | GIT_AUTHOR_NAME=Outsider GIT_AUTHOR_EMAIL=o@example.invalid \
            GIT_COMMITTER_NAME=Outsider GIT_COMMITTER_EMAIL=o@example.invalid \
            git --git-dir="$1" commit-tree trunk^{tree} -p trunk)
    fi
    git --git-dir="$1" update-ref refs/heads/trunk "$ahead"
fi
exec git-receive-pack "$@"
"#;

fn owner_log(receipt: &Path) -> String {
    fs::read_to_string(receipt.with_file_name("owner.log")).unwrap_or_default()
}

fn signal(flag: &str, pids: &[String]) {
    let failed: Vec<&String> = pids
        .iter()
        .filter(|pid| {
            !Process::new("kill")
                .args([flag, pid.as_str()])
                .status()
                .is_ok_and(|status| status.success())
        })
        .collect();
    assert!(failed.is_empty(), "kill {flag} failed for {failed:?}");
}

// A landing forces the C locale on its write; these tests also keep every other child in it.
fn submit_in_c(w: &World, oid: &str, env: &[(&str, &Path)]) -> PathBuf {
    let (c, unset) = (Path::new("C"), Path::new(""));
    let mut all = vec![("LC_ALL", c), ("LANG", c), ("LANGUAGE", unset)];
    all.extend_from_slice(env);
    submit(w, oid, &all)
}

fn outside_commit(w: &World) -> String {
    let work = w.work();
    git(&work, &["checkout", "-qb", "outside"]);
    let oid = w.commit("Outsider", "outside.txt", "outside\n");
    git(&work, &["push", "-q", "origin", "outside"]);
    git(&work, &["checkout", "-q", "trunk"]);
    oid
}

fn move_the_remote_on_write(w: &World, write: usize) {
    support::write_executable(
        w.work().join(".git/receive"),
        MOVE_THEN_RECEIVE.replace("$MOVE_ON", &write.to_string()),
    );
    git(
        &w.work(),
        &["config", "remote.origin.receivepack", ".git/receive"],
    );
}

fn lose_the_turn_during_the_write(w: &World, receipts: &[PathBuf]) {
    support::wait_until(
        "the write to reach the remote",
        Duration::from_secs(30),
        || w.work().join(".git/pushing").exists(),
    );
    let holder = w.queue()["holder"]["turn_id"].clone();
    let runner = receipts
        .iter()
        .position(|path| read(path)["ticket"] == holder)
        .expect("a receipt of the batch holds the turn");
    let owners: Vec<String> = receipts.iter().map(|path| owner(path)).collect();
    signal("-STOP", &owners);
    let expired = std::panic::catch_unwind(|| {
        support::wait_until("the turn to expire", Duration::from_secs(10), || {
            w.queue()["holder"].is_null()
        })
    });
    fs::write(w.work().join(".git/release"), "").unwrap();
    signal("-CONT", &owners[runner..=runner]);
    let lost = std::panic::catch_unwind(|| {
        support::wait_until(
            "the writer to lose its turn",
            Duration::from_secs(30),
            || {
                owner_log(&receipts[runner])
                    .lines()
                    .any(|line| line.starts_with("turn_lost"))
            },
        )
    });
    signal(
        "-CONT",
        &[&owners[..runner], &owners[runner + 1..]].concat(),
    );
    expired.unwrap();
    lost.unwrap();
}

fn owner(receipt: &Path) -> String {
    support::wait_until("the owner to start", Duration::from_secs(15), || {
        read(receipt)["owner_pid"].is_u64()
    });
    read(receipt)["owner_pid"].as_u64().unwrap().to_string()
}

#[test]
fn a_write_refused_as_stale_whose_turn_is_then_lost_lands_on_the_next_run_issue_1385() {
    let w = World::new();
    let outside = outside_commit(&w);
    let oid = w.commit("Alice", "one", "1");
    move_the_remote_on_write(&w, 1);
    let path = submit_in_c(&w, &oid, &[(TURN_TTL, Path::new("1000"))]);
    lose_the_turn_during_the_write(&w, std::slice::from_ref(&path));
    let r = terminal(&path);
    let log = owner_log(&path);
    assert_eq!(r["result"], "landed", "{r}\n{log}");
    assert!(
        log.lines().any(|line| line.starts_with("turn_lost")),
        "{log}"
    );
    assert!(log.contains("refused the write as stale"), "{log}");
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
    assert_eq!(w.hub_file("outside.txt").as_deref(), Some("outside\n"));
    let landed = git(&w.hub(), &["rev-list", "--count", "trunk"]);
    assert_eq!(
        landed.trim(),
        "3",
        "the base, the outside commit and one landing"
    );
    assert_eq!(
        git(&w.hub(), &["rev-parse", "trunk~1"]).trim(),
        outside,
        "landed on the moved remote"
    );
}

#[test]
fn a_batch_refused_as_stale_clears_every_receipt_and_each_lands_after_the_turn_is_lost() {
    let w = World::new();
    let hold = w.base.join("release");
    let started = w.base.join("started");
    let first = w.commit("First", "first", "first");
    let holder = submit_in_c(
        &w,
        &first,
        &[("LAND_HOLD", &hold), ("LANGSPAN_TEST_GATE_PATH", &started)],
    );
    support::wait_until("the first gate to start", Duration::from_secs(15), || {
        started.exists()
    });
    let mut batch = Vec::new();
    for (author, file) in [("Bob", "two"), ("Carol", "three")] {
        let oid = w.commit(author, file, file);
        let path = submit_in_c(&w, &oid, &[(TURN_TTL, Path::new("1000"))]);
        support::wait_until("the submission to queue", Duration::from_secs(15), || {
            read(&path)["queued_ms"].is_number()
        });
        batch.push(path);
    }
    move_the_remote_on_write(&w, 2);
    fs::write(hold, "").unwrap();
    assert_eq!(terminal(&holder)["result"], "landed");
    lose_the_turn_during_the_write(&w, &batch);
    for path in &batch {
        let r = terminal(path);
        let log = owner_log(path);
        assert_eq!(r["result"], "landed", "{r}\n{log}");
        assert!(log.contains("refused the write as stale"), "{log}");
    }
    for file in ["first", "two", "three"] {
        assert!(w.hub_file(file).is_some(), "{file} is on the remote");
    }
    let landed = git(&w.hub(), &["rev-list", "--count", "trunk"]);
    assert_eq!(
        landed.trim(),
        "5",
        "the base, the outside commit and each change once"
    );
}

const SEND_AHEAD_THEN_FAIL: &str = r#"#!/bin/sh
read local_ref local_sha remote_ref remote_sha
if mkdir .git/sent-ahead 2>/dev/null; then
    git push --no-verify -q "$2" "$local_sha:refs/heads/trunk"
    exit 1
fi
exit 0
"#;

#[test]
fn a_failed_write_whose_candidate_reached_the_remote_is_recorded_landed_once() {
    let w = World::new();
    let oid = w.commit("Alice", "one", "1");
    support::write_executable(w.work().join(".git/hooks/pre-push"), SEND_AHEAD_THEN_FAIL);
    let path = submit_in_c(&w, &oid, &[]);
    let r = terminal(&path);
    let log = owner_log(&path);
    assert_eq!(r["result"], "landed", "{r}\n{log}");
    assert!(r["detail"]["landing"]["landing_id"].is_string(), "{r}");
    assert!(r["push"].is_object(), "the pending write is kept: {r}");
    assert!(!log.contains("refused the write as stale"), "{log}");
    assert_eq!(r["commit_oid"], w.hub_trunk());
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
    let landed = git(&w.hub(), &["rev-list", "--count", "trunk"]);
    assert_eq!(landed.trim(), "2", "landed once");
}

const ANCESTRY_FAILS_ONCE_AFTER_THE_WRITE: &str = r#"#!/bin/sh
case " $* " in
*" merge-base --is-ancestor "*)
    if test -f "$WORK/.git/receives" && mkdir "$WORK/.git/ancestry-failed" 2>/dev/null; then
        exit 128
    fi
    ;;
esac
exec "$REAL_GIT" "$@"
"#;

#[test]
fn a_stale_refusal_whose_ancestry_check_fails_retries_and_keeps_the_pending_write() {
    let w = World::new();
    let outside = outside_commit(&w);
    let oid = w.commit("Alice", "one", "1");
    move_the_remote_on_write(&w, 1);
    fs::write(w.work().join(".git/release"), "").unwrap();
    let real = Process::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let bin = w.base.join("bin");
    fs::create_dir_all(&bin).unwrap();
    support::write_executable(
        bin.join("git"),
        ANCESTRY_FAILS_ONCE_AFTER_THE_WRITE
            .replace("$WORK", &w.work().display().to_string())
            .replace("$REAL_GIT", String::from_utf8(real.stdout).unwrap().trim()),
    );
    let path = PathBuf::from(format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    ));
    let receipt = submit_in_c(&w, &oid, &[("PATH", &path)]);
    let r = terminal(&receipt);
    let log = owner_log(&receipt);
    assert!(w.work().join(".git/ancestry-failed").is_dir(), "{log}");
    assert_eq!(r["result"], "landed", "{r}\n{log}");
    assert!(!log.contains("refused the write as stale"), "{log}");
    let receives = fs::read_to_string(w.work().join(".git/receives")).unwrap();
    assert_eq!(receives.lines().count(), 2, "one refused write, one retry");
    let landed = git(&w.hub(), &["rev-list", "--count", "trunk"]);
    assert_eq!(
        landed.trim(),
        "3",
        "the base, the outside commit and one landing"
    );
    assert_eq!(git(&w.hub(), &["rev-parse", "trunk~1"]).trim(), outside);
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
}
