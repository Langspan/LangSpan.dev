use super::*;
use serde_json::Value;

mod refused;
mod retry;

pub(super) fn submit(w: &World, oid: &str, env: &[(&str, &Path)]) -> PathBuf {
    let output = w.land_cli(&["land", "--submit", oid, "--json"], env);
    assert!(output.status.success(), "{}", text(&output));
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    PathBuf::from(reply["receipt"].as_str().unwrap())
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

pub(super) fn terminal(path: &Path) -> Value {
    support::wait_until(
        "terminal submission receipt",
        Duration::from_secs(35),
        || read(path)["result"].is_string(),
    );
    read(path)
}

#[test]
fn accepted_submission_outlives_producer_and_records_each_phase() {
    let w = World::new();
    let commit = w.commit("Alice", "accepted", "reviewed\n");
    let receipt = submit(&w, &commit, &[]);
    let r = terminal(&receipt);
    assert_eq!(r["result"], "landed", "{r}");
    assert_eq!(r["commit_oid"], w.hub_trunk());
    let times = [
        "ready_ms",
        "queued_ms",
        "selected_ms",
        "gate_start_ms",
        "gate_end_ms",
        "confirmed_push_ms",
    ]
    .map(|name| r[name].as_u64().unwrap());
    assert!(times.is_sorted(), "{r}");
    println!(
        "ready to confirmed push {} ms, phases {times:?}",
        times[5] - times[0]
    );
    assert_eq!(submit(&w, &commit, &[]), receipt);
    assert_eq!(read(&receipt), r);
}

#[test]
fn killed_gate_owner_recovers_the_accepted_submission_once() {
    let w = World::new();
    let commit = w.commit("Alice", "accepted", "once\n");
    let hold = w.base.join("release");
    let started = w.base.join("started");
    let receipt = submit(
        &w,
        &commit,
        &[
            ("LAND_HOLD", &hold),
            ("LANGSPAN_TEST_GATE_PATH", &started),
            (TURN_TTL, Path::new("600")),
        ],
    );
    support::wait_until("the gate to execute", Duration::from_secs(15), || {
        started.exists()
    });
    let worktrees = git(&w.work(), &["worktree", "list", "--porcelain", "-z"]);
    let pid = read(&receipt)["owner_pid"].as_u64().unwrap().to_string();
    assert!(
        Process::new("kill")
            .args(["-KILL", &pid])
            .status()
            .unwrap()
            .success()
    );
    fs::write(hold, "").unwrap();
    let r = terminal(&receipt);
    assert_eq!(r["result"], "landed", "{r}");
    assert_eq!(w.hub_trunk(), r["commit_oid"].as_str().unwrap());
    assert_eq!(git(&w.hub(), &["rev-list", "--count", "trunk"]).trim(), "2");
    let paths = worktrees
        .split('\0')
        .filter_map(|field| field.strip_prefix("worktree "));
    for path in paths.clone() {
        assert!(Path::new(path).starts_with(&w.base), "{path}");
    }
    support::process_gone(r["owner_pid"].as_u64().unwrap().try_into().unwrap());
    drop(w);
    for path in paths {
        assert!(
            !Path::new(path).try_exists().unwrap(),
            "checkout survived fixture cleanup: {path}"
        );
    }
}

fn interrupt_after_push(w: &World, env: &[(&str, &Path)]) -> (PathBuf, Value) {
    let hook = w.hub().join("hooks/post-receive");
    support::write_executable(
        &hook,
        "#!/bin/sh\ntouch pushed\nn=0; while test ! -f release && test $n -lt 600; do sleep 0.05; n=$((n+1)); done\n",
    );
    let receipt = submit(w, &w.commit("Alice", "accepted", "once"), env);
    support::wait_until(
        "remote ref updated before the push reply",
        Duration::from_secs(15),
        || w.hub().join("pushed").exists(),
    );
    let pending = read(&receipt);
    assert_eq!(pending["commit_oid"], w.hub_trunk());
    assert!(pending["confirmed_push_ms"].is_null());
    let pid = pending["owner_pid"].as_u64().unwrap().to_string();
    assert!(
        Process::new("kill")
            .args(["-KILL", &pid])
            .status()
            .unwrap()
            .success()
    );
    fs::write(w.hub().join("release"), "").unwrap();
    (receipt, pending)
}

#[test]
fn lost_push_reply_recovers_the_record_once_from_the_remote() {
    let w = World::new();
    let (receipt, _) = interrupt_after_push(&w, &[(TURN_TTL, Path::new("600"))]);
    let r = terminal(&receipt);
    assert_eq!(r["result"], "landed", "{r}");
    assert_eq!(r["commit_oid"], w.hub_trunk());
    assert!(r["detail"]["landing"]["landing_id"].is_string(), "{r}");
    assert_eq!(git(&w.hub(), &["rev-list", "--count", "trunk"]).trim(), "2");
}

#[test]
fn an_unknown_push_reconciles_without_a_second_push_when_submitted_again() {
    let w = World::new();
    let (receipt, mut pending) = interrupt_after_push(&w, &[(TURN_TTL, Path::new("600"))]);
    let landed = terminal(&receipt);
    assert_eq!(landed["detail"]["reconciled"], true, "{landed}");
    let tip = w.hub_trunk();
    pending["result"] = "push_unknown".into();
    pending["push"]["promotion"] = serde_json::json!({"key": "from an earlier version",
        "remaining_hosted_runs": 7});
    fs::write(&receipt, serde_json::to_vec(&pending).unwrap()).unwrap();
    assert_eq!(
        submit(&w, pending["commits"][0].as_str().unwrap(), &[]),
        receipt
    );
    support::wait_until(
        "the unknown receipt to reconcile",
        Duration::from_secs(15),
        || read(&receipt)["detail"]["reconciled"] == true,
    );
    assert_eq!(read(&receipt)["result"], "landed");
    assert_eq!(w.hub_trunk(), tip);
}

#[test]
fn submission_lands_only_the_explicitly_accepted_revision() {
    let w = World::new();
    let oid = w.commit("Alice", "reviewed", "accepted");
    let later = w.commit("Bob", "unreviewed", "later");
    let r = terminal(&submit(&w, &oid, &[]));
    assert_eq!(r["commits"], serde_json::json!([oid]));
    assert_eq!(r["result"], "landed");
    assert_eq!(w.hub_file("reviewed").as_deref(), Some("accepted"));
    assert!(w.hub_file("unreviewed").is_none(), "{later}");
}

#[test]
fn submitting_three_commits_lands_them_in_order_with_one_receipt() {
    let w = World::new();
    let commits = ["one", "two", "three"].map(|name| w.commit("Alice", name, name));
    let mut args = vec!["land", "--submit", "--json"];
    args.extend(commits.iter().map(String::as_str));
    let output = w.land_cli(&args, &[]);
    assert!(output.status.success(), "{}", text(&output));
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    let r = terminal(Path::new(reply["receipt"].as_str().unwrap()));
    assert_eq!(r["commits"], serde_json::json!(commits));
    assert_eq!(r["result"], "landed", "{r}");
    let log = git(&w.hub(), &["log", "--reverse", "--format=%s", "trunk"]);
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["base", "one", "two", "three"]
    );
    for name in ["one", "two", "three"] {
        assert_eq!(w.hub_file(name).as_deref(), Some(name));
    }
    assert_eq!(
        fs::read_dir(w.base.join("state/land-submissions/app"))
            .unwrap()
            .count(),
        1
    );
}

/// It used to ask for the turn until its wait of an hour ran out.
#[test]
fn a_waiting_submission_ends_when_the_coordinator_stays_away() {
    let mut w = World::new();
    let (hold, started) = (w.base.join("release"), w.base.join("started"));
    let env = [
        ("LAND_HOLD", hold.as_path()),
        ("LANGSPAN_TEST_GATE_PATH", started.as_path()),
    ];
    let holder = submit(&w, &w.commit("First", "first", "first"), &env);
    support::wait_until("the gate starts", Duration::from_secs(15), || {
        started.exists()
    });
    let waiter = submit(&w, &w.commit("Second", "second", "second"), &[]);
    support::wait_until("the second waits", Duration::from_secs(15), || {
        read(&waiter)["queued_ms"].is_number()
    });
    w.daemon.stop();
    let ended = terminal(&waiter);
    fs::write(hold, "").unwrap();
    assert_eq!(ended["result"], "failed", "{ended}");
    terminal(&holder);
}

#[test]
fn twelve_arrivals_keep_fifo_across_overflow_cancel_conflict_and_bisection() {
    let w = World::new();
    let base = w.hub_trunk();
    let hold = w.base.join("release");
    let started = w.base.join("started");
    let count = w.base.join("runs");
    let gate = GATE.replace("-lt 400", "-lt 3600");
    w.commit("Policy", "gate.sh", &gate);
    git(&w.work(), &["push", "origin", "trunk"]);
    let first = w.commit("First", "first", "first");
    let holder = submit(
        &w,
        &first,
        &[
            ("LAND_HOLD", &hold),
            ("LANGSPAN_TEST_GATE_PATH", &started),
            ("LAND_COUNT", &count),
        ],
    );
    support::wait_until(
        "idle turn starts its lone gate",
        Duration::from_secs(15),
        || started.exists(),
    );
    let mut paths = Vec::new();
    for n in 0..12 {
        let author = format!("Dev{n}");
        let file = match n {
            3 | 6 => "a.txt".to_owned(),
            9 => "fail.txt".to_owned(),
            _ => format!("file-{n}"),
        };
        if n == 6 {
            git(&w.work(), &["checkout", "-qb", "other", &base]);
        }
        let oid = w.commit(&author, &file, &author);
        let path = submit(&w, &oid, &[("LAND_COUNT", &count)]);
        support::wait_until(
            "the accepted commit enters the batch queue",
            Duration::from_secs(15),
            || read(&path)["queued_ms"].is_number(),
        );
        paths.push(path);
    }
    let canceled = &paths[2];
    let ticket = read(canceled)["ticket"].as_str().unwrap().to_owned();
    let cancel = w
        .command(
            &[
                "land-cancel",
                "app",
                "--onto",
                "trunk",
                "--request-id",
                &ticket,
            ],
            &[],
        )
        .output()
        .unwrap();
    assert!(cancel.status.success(), "{}", text(&cancel));
    assert_eq!(terminal(canceled)["result"], "busy");
    support::wait_until(
        "overflow fills the canceled slot",
        Duration::from_secs(10),
        || w.queue()["waiting"].as_array().unwrap().len() == 8,
    );
    fs::write(hold, "").unwrap();
    assert_eq!(terminal(&holder)["result"], "landed");
    let mut good = Vec::new();
    let mut selected = Vec::new();
    for (n, path) in paths.iter().enumerate() {
        let r = terminal(path);
        if n != 2 {
            selected.push(r["selected_ms"].as_u64().unwrap());
        }
        if let Some(expected) = match n {
            2 => Some("busy"),
            6 => Some("not_combinable"),
            9 => Some("check_failed"),
            _ => None,
        } {
            assert_eq!(r["result"], expected, "{r}");
            assert!(r["confirmed_push_ms"].is_null(), "{r}");
            if n == 9 {
                assert!(
                    r["gates"].as_array().unwrap().len() >= 2,
                    "failed combined and individual gates: {r}"
                );
            }
        } else {
            assert_eq!(r["result"], "landed", "{r}");
            good.push(format!("Dev{n}"));
        }
    }
    assert!(selected.is_sorted(), "{selected:?}");
    assert_eq!(
        selected.iter().take_while(|at| **at == selected[0]).count(),
        8,
        "{selected:?}"
    );
    let authors = git(&w.hub(), &["log", "--reverse", "--format=%an", "trunk"]);
    assert_eq!(
        authors
            .lines()
            .filter(|name| name.starts_with("Dev"))
            .collect::<Vec<_>>(),
        good
    );
    let gates = fs::read_to_string(count).unwrap();
    assert!(gates.lines().any(|g| g.contains("fail.txt")), "{gates}");
    assert_eq!(w.hub_file("a.txt").as_deref(), Some("Dev3"));
    assert!(w.hub_file("fail.txt").is_none() && w.hub_file("file-2").is_none());
}
