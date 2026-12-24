use super::*;
use langspan_core::MAX_LANDINGS;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

fn direct(w: &World, id: &str, branch: &str, extra: &[&str]) -> Process {
    let args = [
        &["land", "app", branch, "--onto", "trunk", "--name", "unit"][..],
        &["--apply", "--json", "--request-id", id],
        extra,
        &["--check-again", "--", "true"],
    ]
    .concat();
    let mut command = w.command(&args, &[]);
    command.env_remove(TURN_TTL);
    command
}

fn direct_with_short_turn(w: &World, id: &str, branch: &str, extra: &[&str]) -> Process {
    let mut command = direct(w, id, branch, extra);
    command.env(TURN_TTL, TURN_TTL_MS_WITH_RENEWAL_SLACK);
    command
}

#[test]
fn ordinary_direct_landings_drop_an_inherited_push_turn_deadline() {
    let w = World::new();
    let command = direct(&w, "ordinary", "feature", &[]);
    let removed = command
        .get_envs()
        .any(|(key, value)| key == TURN_TTL && value.is_none());
    assert!(
        removed,
        "only crash-recovery fixtures may shorten the turn deadline"
    );
}

fn reply(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}", text(output)))
}

fn branch_off_the_remote(w: &World, name: &str, file: &str) -> String {
    let work = w.work();
    git(&work, &["checkout", "-q", "-b", name, "origin/trunk"]);
    let oid = w.commit("Alice", file, file);
    git(&work, &["checkout", "-q", "trunk"]);
    oid
}

fn landings_newest_first(w: &World) -> Vec<Value> {
    let output = w.command(&["status", "--json"], &[]).output().unwrap();
    let status = reply(&output);
    assert!(status["outcome"]["state"].is_object(), "{status}");
    status["outcome"]["state"]["landings"]["app"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn recorded_landings(w: &World) -> Vec<String> {
    landings_newest_first(w)
        .iter()
        .map(|l| format!("{} {}", l["landing_id"], l["commit_oid"]))
        .collect()
}

/// Records landings of the newest one's commit, without landing anything,
/// until the record holds `total`: a landing costs about a second, and these
/// have no receipt to check.
fn record_landings_up_to(w: &World, total: usize) {
    let recorded = landings_newest_first(w);
    let mut command = recorded[0].clone();
    command.as_object_mut().unwrap().remove("landing_id");
    command["op"] = "record_landing".into();
    for n in recorded.len()..total {
        let request = serde_json::json!({
            "version": langspan_core::PROTOCOL_VERSION,
            "request_id": format!("recorded-{n}"),
            "command": command,
        });
        let mut stream = UnixStream::connect(w.base.join("state/daemon.sock")).unwrap();
        writeln!(stream, "{request}").unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["outcome"]["type"], "landed", "{answer}");
    }
    assert_eq!(landings_newest_first(w).len(), total);
}

fn remote_subjects_newest_first(w: &World) -> String {
    git(&w.hub(), &["log", "--format=%s", "trunk"])
}

fn kill_after_the_ref_update(w: &World, id: &str, branch: &str) -> String {
    let release = w.base.join("release");
    support::write_executable(
        w.hub().join("hooks/post-receive"),
        format!(
            "#!/bin/sh\ntouch pushed\nn=0; while test ! -f '{}' && test $n -lt 600; do sleep 0.05; n=$((n+1)); done\n",
            release.display()
        ),
    );
    let mut landing = Owned::spawn(&mut direct_with_short_turn(w, id, branch, &[]));
    support::wait_until(
        "the remote updated the ref before answering",
        Duration::from_secs(30),
        || w.hub().join("pushed").exists(),
    );
    landing.stop();
    fs::write(&release, "").unwrap();
    w.hub_trunk()
}

fn kill_after_the_receipt_before_the_push(w: &World, id: &str, branch: &str, extra: &[&str]) {
    let (held, refused, release) = (
        w.base.join("held"),
        w.base.join("orphan-push-refused"),
        w.base.join("release-push"),
    );
    support::write_executable(
        w.work().join(".git/hooks/pre-push"),
        format!(
            "#!/bin/sh\nif mkdir '{held}' 2>/dev/null; then\n  n=0; while test ! -f '{release}' && test $n -lt 600; do sleep 0.05; n=$((n+1)); done\n  touch '{refused}'; exit 1\nfi\nexit 0\n",
            held = held.display(),
            release = release.display(),
            refused = refused.display(),
        ),
    );
    let mut landing = Owned::spawn(&mut direct_with_short_turn(w, id, branch, extra));
    support::wait_until(
        "the landing to start its push",
        Duration::from_secs(30),
        || held.exists(),
    );
    landing.stop();
    fs::write(&release, "").unwrap();
    support::wait_until(
        "the orphaned push to be refused",
        Duration::from_secs(30),
        || refused.exists(),
    );
}

fn saved_receipts(w: &World) -> Vec<Value> {
    let Ok(dirs) = fs::read_dir(w.base.join("state/land-direct")) else {
        return Vec::new();
    };
    dirs.map(|dir| {
        let path = dir.unwrap().path().join("receipt.json");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    })
    .collect()
}

fn receipt_dirs(w: &World) -> std::collections::BTreeSet<String> {
    let Ok(dirs) = fs::read_dir(w.base.join("state/land-direct")) else {
        return Default::default();
    };
    dirs.map(|dir| dir.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

fn lands(w: &World, id: &str) {
    branch_off_the_remote(w, id, id);
    let r = reply(&direct(w, id, id, &[]).output().unwrap());
    assert_eq!(r["result"], "landed", "{r}");
}

fn refused_with_other_arguments(w: &World, id: &str) {
    branch_off_the_remote(w, &format!("{id}-other"), &format!("{id}-other"));
    let changed = direct(w, id, &format!("{id}-other"), &[]).output().unwrap();
    assert_ne!(changed.status.code(), Some(0), "{}", text(&changed));
    assert!(text(&changed).contains("request ID"), "{}", text(&changed));
}

#[test]
fn a_direct_landing_receipt_is_removed_once_its_landing_ages_out_of_the_record() {
    let w = World::new();
    lands(&w, "aged-0");
    let aged = receipt_dirs(&w);
    assert_eq!(aged.len(), 1, "{aged:?}");
    lands(&w, "kept-1");
    record_landings_up_to(&w, MAX_LANDINGS);
    lands(&w, "kept-2");
    assert!(
        aged.is_subset(&receipt_dirs(&w)),
        "kept while its landing is the oldest in the record"
    );
    let recorded = recorded_landings(&w);
    assert_eq!(recorded.len(), MAX_LANDINGS);
    assert!(
        recorded.iter().all(|l| !l.starts_with("\"aged-0\"")),
        "the first landing aged out of the record: {recorded:?}"
    );
    lands(&w, "next");
    let left = receipt_dirs(&w);
    assert!(
        aged.is_disjoint(&left),
        "the aged-out landing's receipt is removed: {left:?}"
    );
    assert_eq!(
        left.len(),
        3,
        "every landing still in the record keeps its receipt: {left:?}"
    );
    refused_with_other_arguments(&w, "kept-1");
}

fn rejected_by_the_remote(w: &World, id: &str) -> std::collections::BTreeSet<String> {
    let before = receipt_dirs(w);
    let hook = w.hub().join("hooks/pre-receive");
    support::write_executable(&hook, "#!/bin/sh\nexit 1\n");
    branch_off_the_remote(w, id, id);
    let r = reply(&direct(w, id, id, &[]).output().unwrap());
    assert_eq!(r["result"], "refused", "{r}");
    fs::remove_file(&hook).unwrap();
    let rejected: std::collections::BTreeSet<String> =
        receipt_dirs(w).difference(&before).cloned().collect();
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    assert!(
        saved_receipts(w).iter().all(|r| r["pending"].is_null()),
        "the rejected push is settled"
    );
    rejected
}

#[test]
fn a_rejected_direct_push_keeps_its_receipt_until_the_newest_landing_then_ages_out() {
    let w = World::new();
    lands(&w, "newest");
    let rejected = rejected_by_the_remote(&w, "rejected");
    for later in ["later-1", "later-2"] {
        lands(&w, later);
        assert!(
            rejected.is_subset(&receipt_dirs(&w)),
            "kept while the newest landing at its settling is recorded, at {later}"
        );
        record_landings_up_to(&w, MAX_LANDINGS);
    }
    let recorded = recorded_landings(&w);
    assert!(
        recorded.iter().all(|l| !l.starts_with("\"newest\"")),
        "{recorded:?}"
    );
    lands(&w, "next");
    assert!(
        rejected.is_disjoint(&receipt_dirs(&w)),
        "removed once that landing aged out"
    );
    refused_with_other_arguments(&w, "later-1");
}

#[test]
fn a_rejected_direct_push_with_an_empty_record_keeps_its_receipt_until_the_record_fills() {
    let w = World::new();
    let rejected = rejected_by_the_remote(&w, "rejected");
    assert!(recorded_landings(&w).is_empty());
    for (later, recorded) in [("later-1", MAX_LANDINGS - 1), ("later-2", MAX_LANDINGS)] {
        lands(&w, later);
        assert!(
            rejected.is_subset(&receipt_dirs(&w)),
            "kept until the record fills, at {later}"
        );
        record_landings_up_to(&w, recorded);
    }
    lands(&w, "next");
    assert!(
        rejected.is_disjoint(&receipt_dirs(&w)),
        "removed once the record filled"
    );
}

#[test]
fn a_reused_request_id_with_other_arguments_is_still_refused_after_a_later_landing() {
    let w = World::new();
    lands(&w, "direct-1");
    lands(&w, "direct-2");
    refused_with_other_arguments(&w, "direct-1");
    assert_eq!(recorded_landings(&w).len(), 2);
    let remote = remote_subjects_newest_first(&w);
    assert!(!remote.contains("direct-1-other"), "{remote}");
}

#[test]
fn an_unsettled_direct_landing_receipt_is_never_removed() {
    let w = World::new();
    branch_off_the_remote(&w, "feature", "mine");
    kill_after_the_receipt_before_the_push(&w, "direct-1", "feature", &["--wait-s", "0"]);
    let pending = receipt_dirs(&w);
    assert_eq!(pending.len(), 1, "{pending:?}");
    support::wait_until(
        "the killed landing's turn to expire",
        Duration::from_secs(15),
        || w.queue()["holder"].is_null(),
    );
    lands(&w, "later-1");
    record_landings_up_to(&w, MAX_LANDINGS);
    lands(&w, "later-2");
    assert_eq!(recorded_landings(&w).len(), MAX_LANDINGS);
    let left = receipt_dirs(&w);
    assert!(pending.is_subset(&left), "{left:?}");
    let still = saved_receipts(&w);
    assert_eq!(
        still
            .iter()
            .filter(|receipt| receipt["pending"].is_object())
            .count(),
        1,
        "the unsettled push keeps its receipt: {still:?}"
    );
}

#[test]
fn a_direct_landing_killed_after_the_ref_update_is_recorded_once_after_the_remote_moves() {
    let w = World::new();
    branch_off_the_remote(&w, "feature", "mine");
    let pushed = kill_after_the_ref_update(&w, "direct-1", "feature");
    assert_eq!(remote_subjects_newest_first(&w), "mine\nbase\n");
    let other = w.base.join("other");
    let hub = w.hub();
    git(
        &w.base,
        &["clone", "-q", "-b", "trunk", hub.to_str().unwrap(), "other"],
    );
    fs::write(other.join("outside"), "outside").unwrap();
    git(&other, &["add", "outside"]);
    let bob = ["-c", "user.name=Bob", "-c", "user.email=b@example.invalid"];
    git(&other, &[&bob[..], &["commit", "-qm", "outside"]].concat());
    git(&other, &["push", "-q", "origin", "trunk"]);
    assert_eq!(remote_subjects_newest_first(&w), "outside\nmine\nbase\n");
    let retry = direct(&w, "direct-1", "feature", &[]).output().unwrap();
    let r = reply(&retry);
    assert_eq!(
        (&r["result"], &r["replayed"], &r["landing"]["commit_oid"]),
        (&"landed".into(), &true.into(), &pushed.as_str().into()),
        "{r}"
    );
    assert_eq!(retry.status.code(), Some(0), "{r}");
    assert_eq!(
        remote_subjects_newest_first(&w),
        "outside\nmine\nbase\n",
        "nothing pushed again"
    );
    assert_eq!(
        recorded_landings(&w),
        [format!("\"direct-1\" \"{pushed}\"")]
    );
    let again = reply(&direct(&w, "direct-1", "feature", &[]).output().unwrap());
    assert_eq!(again["landing"], r["landing"], "{again}");
    assert_eq!(recorded_landings(&w).len(), 1);
}

#[test]
fn a_reused_request_id_with_other_arguments_is_refused_and_writes_nothing() {
    let w = World::new();
    branch_off_the_remote(&w, "feature", "mine");
    branch_off_the_remote(&w, "other", "theirs");
    let pushed = kill_after_the_ref_update(&w, "direct-1", "feature");
    let changed = direct(&w, "direct-1", "other", &[]).output().unwrap();
    assert_ne!(changed.status.code(), Some(0), "{}", text(&changed));
    assert!(text(&changed).contains("request ID"), "{}", text(&changed));
    assert_eq!(
        remote_subjects_newest_first(&w),
        "mine\nbase\n",
        "the other branch was not pushed"
    );
    assert!(
        recorded_landings(&w).is_empty(),
        "{:?}",
        recorded_landings(&w)
    );
    let same = reply(&direct(&w, "direct-1", "feature", &[]).output().unwrap());
    assert_eq!(
        (&same["result"], &same["landing"]["commit_oid"]),
        (&"landed".into(), &pushed.as_str().into()),
        "{same}"
    );
    let rebased = direct(&w, "direct-1", "feature", &["--rebase"])
        .output()
        .unwrap();
    assert_ne!(rebased.status.code(), Some(0), "{}", text(&rebased));
    assert_eq!(remote_subjects_newest_first(&w), "mine\nbase\n");
    assert_eq!(recorded_landings(&w).len(), 1);
}

#[test]
fn a_direct_landing_killed_after_saving_its_receipt_lands_once_on_retry() {
    let w = World::new();
    branch_off_the_remote(&w, "feature", "mine");
    kill_after_the_receipt_before_the_push(&w, "direct-1", "feature", &[]);
    assert_eq!(
        remote_subjects_newest_first(&w),
        "base\n",
        "the killed landing pushed nothing"
    );
    let saved = saved_receipts(&w);
    assert_eq!(
        saved.len(),
        1,
        "a receipt is saved before the push: {saved:?}"
    );
    assert!(
        saved[0]["pending"]["push"]["record"]["commit_oid"].is_string(),
        "{saved:?}"
    );
    let retry = direct(&w, "direct-1", "feature", &[]).output().unwrap();
    let r = reply(&retry);
    assert_eq!(
        (&r["result"], &r["replayed"]),
        (&"landed".into(), &false.into()),
        "{r}"
    );
    assert_eq!(remote_subjects_newest_first(&w), "mine\nbase\n");
    assert_eq!(recorded_landings(&w).len(), 1);
    assert!(
        saved_receipts(&w)[0]["pending"].is_null(),
        "{:?}",
        saved_receipts(&w)
    );
}

#[test]
fn a_replayed_expired_turn_admits_no_write_and_the_receipt_waits_for_a_live_turn() {
    let w = World::new();
    branch_off_the_remote(&w, "feature", "mine");
    kill_after_the_receipt_before_the_push(&w, "direct-1", "feature", &["--wait-s", "0"]);
    support::wait_until(
        "the killed landing's turn to expire",
        Duration::from_secs(15),
        || w.queue()["holder"].is_null(),
    );
    let replay = direct_with_short_turn(&w, "direct-1", "feature", &["--wait-s", "0"])
        .output()
        .unwrap();
    assert_ne!(replay.status.code(), Some(0), "{}", text(&replay));
    assert!(text(&replay).contains("turn_lost"), "{}", text(&replay));
    assert_eq!(
        remote_subjects_newest_first(&w),
        "base\n",
        "no write under the expired turn"
    );
    assert!(recorded_landings(&w).is_empty());
    assert!(
        saved_receipts(&w)[0]["pending"].is_object(),
        "the pending push is kept: {:?}",
        saved_receipts(&w)
    );
    let fresh = reply(&direct(&w, "direct-1", "feature", &[]).output().unwrap());
    assert_eq!(fresh["result"], "landed", "{fresh}");
    assert_eq!(remote_subjects_newest_first(&w), "mine\nbase\n");
    assert_eq!(recorded_landings(&w).len(), 1);
}

#[test]
fn an_unrecorded_direct_landing_prints_the_generated_request_id_that_records_it() {
    let mut w = World::new();
    branch_off_the_remote(&w, "feature", "mine");
    let hook = w.work().join(".git/hooks/pre-push");
    support::write_executable(&hook, format!("#!/bin/sh\nkill -9 {}\n", w.daemon.id()));
    let args = [
        "land",
        "app",
        "feature",
        "--onto",
        "trunk",
        "--name",
        "unit",
        "--apply",
        "--check-again",
        "--",
        "true",
    ];
    let output = w.command(&args, &[]).output().unwrap();
    let said = text(&output);
    assert_eq!(output.status.code(), Some(8), "{said}");
    assert_eq!(remote_subjects_newest_first(&w), "mine\nbase\n", "{said}");
    let id = said
        .split("again with --request-id ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("no request ID to reuse: {said}"));
    fs::remove_file(&hook).unwrap();
    w.daemon = support::coordinator(&w.base.join("state"));
    let r = reply(&direct(&w, id, "feature", &[]).output().unwrap());
    assert_eq!(
        (&r["result"], &r["replayed"]),
        (&"landed".into(), &true.into()),
        "{r}"
    );
    assert_eq!(remote_subjects_newest_first(&w), "mine\nbase\n");
    assert_eq!(recorded_landings(&w).len(), 1);
}
