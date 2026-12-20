use super::*;

const STEP_BUDGET_MS: u64 = 5_000;
const PROOF_MS: u64 = STEP_BUDGET_MS + 1_000;

fn slow_proof() -> String {
    format!(
        "sleep {}\ntest -f b.txt && test ! -f broken",
        PROOF_MS / 1_000
    )
}

fn enforced() -> World {
    let (w, _, _) = World::new();
    let work = w.work();
    let policy = json!({
        "workflow":"check.yml","hosted_policy":[".github/workflows/check.yml"],"jobs":["Linux","Linux tests 1"],
        "full":["sh","verify.sh"],"platform":std::env::consts::OS
    });
    fs::write(work.join(".langspan/promotion.json"), policy.to_string()).unwrap();
    fs::create_dir_all(work.join(".github/workflows")).unwrap();
    fs::write(work.join(".github/workflows/check.yml"), "name: Full").unwrap();
    w.commit("verify.sh", "test -f b.txt && test ! -f broken");
    w.commit("change.md", "candidate");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let gh = w.base.join("bin/gh");
    let bin = w.base.join("bin");
    support::write_prewarmed_executable(
        &gh,
        support::stand_in::script("gh", &[(super::gh::DIRECTORY, bin.to_str().unwrap())]),
    );
    for (name, value) in [
        ("issues", json!([])),
        ("open", json!([])),
        ("armed", json!([])),
        ("run", json!({})),
        ("jobs", json!(["Linux", "Linux tests 1"])),
        ("job", json!({})),
    ] {
        w.github(name, value);
    }
    w
}

fn requests(w: &World) -> Vec<Vec<String>> {
    fs::read_to_string(w.base.join("bin/requests"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn armed(w: &World) {
    w.github(
        "armed",
        json!([{"number":7,"headRefName":"promote/0123456789ab",
        "isCrossRepository":false,"autoMergeRequest":{"enabledAt":"yesterday"}}]),
    );
}

#[test]
fn one_shot_promote_reports_unreachable_github_on_the_first_failed_read() {
    use std::{process::Stdio, time::Duration};
    let w = enforced();
    let calls = w.base.join("bin/offline-calls");
    support::write_executable(
        w.base.join("bin/gh"),
        "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/offline-calls\"\nexit 1\n",
    );
    let state = w.base.join("state");
    let mut command = w.command(&["promote", "--state-dir", state.to_str().unwrap()]);
    command.stderr(Stdio::piped());
    let mut child = support::Owned::spawn(&mut command);
    support::wait_until("first GitHub read", Duration::from_secs(30), || {
        calls.exists()
    });
    support::wait_until(
        "one-shot promotion to exit after GitHub fails",
        Duration::from_secs(5),
        || child.child().try_wait().unwrap().is_some(),
    );
    let output = child.wait_with_output();
    assert!(!output.status.success());
    let calls = fs::read_to_string(calls).unwrap();
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert!(calls.contains("autoMergeRequest"), "{calls}");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("could not read or disarm"), "{error}");
}

#[test]
fn follower_stops_outside_a_repository() {
    use std::{process::Stdio, time::Duration};
    let root = support::scratch_dir("ls-follow-out");
    let state = root.join("state");
    let mut command = Command::new(support::langspan_executable());
    command
        .current_dir(&root)
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
        .args(["promote", "--follow", "--state-dir"])
        .arg(&state)
        .stderr(Stdio::piped());
    let child = support::Owned::spawn(&mut command);
    let decision: Value = support::wait_for("follower decision", Duration::from_secs(30), || {
        let dir = fs::read_dir(state.join("promote-follow"))
            .map_err(|e| e.to_string())?
            .flatten()
            .next()
            .ok_or("missing follower")?;
        let bytes = fs::read(dir.path().join("state.json")).map_err(|e| e.to_string())?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    });
    assert_eq!(decision["state"], "failed", "{decision}");
    assert!(decision["next_check_at_ms"].is_null(), "{decision}");
    let output = child.wait_with_output();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains(".langspan/land.json"), "{error}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_failed_postsubmit_disarms_the_snapshot_before_any_promotion_mutation() {
    let w = enforced();
    armed(&w);
    w.github("run", json!({"conclusion":"failure"}));
    let (code, result) = w.promote(&["--merge"]);
    assert_ne!(code, 0, "{result}");
    assert!(result.to_string().contains("failure"), "{result}");
    let calls = requests(&w);
    assert!(
        calls
            .iter()
            .any(|args| args.iter().any(|a| a == "--disable-auto")),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|args| {
        args.iter()
            .any(|a| matches!(a.as_str(), "create" | "edit" | "--match-head-commit"))
    }));
}

#[test]
fn an_open_issue_or_unreadable_state_holds_even_a_green_tip() {
    let w = enforced();
    w.github(
        "issues",
        json!([{"url":"https://github.com/acme/shop/issues/99"}]),
    );
    assert!(w.promote(&[]).1.to_string().contains("/issues/99"));
    fs::remove_file(w.base.join("bin/issues.json")).unwrap();
    assert_ne!(w.promote(&["--merge"]).0, 0);
    assert!(
        !requests(&w)
            .iter()
            .any(|args| args.iter().any(|a| a == "create"))
    );
}

#[test]
fn removing_the_policy_before_main_is_enrolled_keeps_the_repository_held() {
    let w = enforced();
    git(&w.work(), &["rm", ".langspan/promotion.json"]);
    w.commit("delete-policy.md", "remove the policy on trunk");
    w.commit("later.md", "the immediate parent lacks the policy too");
    git(&w.work(), &["push", "-q", "origin", "trunk"]);
    armed(&w);
    let (code, result) = w.promote(&["--merge"]);
    assert_ne!(code, 0, "{result}");
    assert!(result.to_string().contains("promotion held"), "{result}");
    assert!(
        requests(&w)
            .iter()
            .any(|args| args.iter().any(|a| a == "--disable-auto"))
    );
    assert!(
        !requests(&w)
            .iter()
            .any(|args| args.iter().any(|a| a == "--auto" || a == "create"))
    );
}

#[test]
fn an_incomplete_run_or_another_producer_cannot_publish_a_snapshot() {
    let w = enforced();
    for record in [
        json!({"status":"in_progress"}),
        json!({"conclusion":"neutral"}),
        json!({"conclusion":"cancelled"}),
        json!({"path":".github/workflows/tier1.yml"}),
        json!({"head_repository":{"full_name":"other/shop"}}),
        json!({"event":"pull_request"}),
        json!({"head_sha":"0".repeat(40)}),
    ] {
        w.github("run", record);
        assert_ne!(w.promote(&[]).0, 0);
    }
    w.github("run", json!({}));
    w.github("job", json!({"conclusion":"skipped"}));
    assert_ne!(w.promote(&[]).0, 0);
    w.github("jobs", json!(["Linux"]));
    w.github("job", json!({}));
    assert_ne!(w.promote(&[]).0, 0);
    assert!(
        !requests(&w)
            .iter()
            .any(|args| args.iter().any(|a| a == "create"))
    );
}

#[test]
fn a_green_snapshot_stays_disarmed_when_the_server_lacks_a_merge_time_guard() {
    let w = enforced();
    let head = git(&w.work(), &["rev-parse", "HEAD"]);
    w.github(
        "open",
        json!([{"number":7, "url":"https://github.com/acme/shop/pull/7",
        "title":"snapshot", "body":"", "headRefOid":head.trim(), "headRefName":"trunk",
        "isCrossRepository":false, "statusCheckRollup":[
            {"name":"Linux", "status":"COMPLETED", "conclusion":"SUCCESS"}]}]),
    );
    w.github("rules", json!([{"type":"required_status_checks","parameters":{
        "required_status_checks":[{"context":"Linux"}],"strict_required_status_checks_policy":false}}]));
    let (code, result) = w.promote(&["--merge"]);
    assert_ne!(code, 0, "{result}");
    assert!(
        result.to_string().contains("server-side merge condition"),
        "{result}"
    );
    assert!(!requests(&w).iter().any(|args| {
        args.iter()
            .any(|a| a == "--match-head-commit" || a == "--auto")
    }));
}

#[test]
fn cached_full_proof_binds_both_parents_policy_and_tree() {
    let w = enforced();
    assert_eq!(w.promote(&[]).0, 0);
    let proofs = w.base.join("state/promotion-proof");
    let record = || {
        fs::read_dir(&proofs)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_none() && p.file_name().unwrap() != "lock")
            .unwrap()
    };
    let path = record();
    let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let other_tree = git(&w.work(), &["rev-parse", "HEAD^1^{tree}"]);
    assert_ne!(original["tree"], other_tree.trim());
    let mut swapped = original.clone();
    swapped["tree"] = json!(other_tree.trim());
    fs::write(&path, swapped.to_string()).unwrap();
    assert_ne!(
        w.promote(&[]).0,
        0,
        "another real tree with the same test inventory"
    );
    for key in ["head", "base", "policy", "result", "command"] {
        let mut different = original.clone();
        different[key] = json!("mismatched");
        fs::write(&path, different.to_string()).unwrap();
        assert_ne!(w.promote(&[]).0, 0, "{key}");
    }
    fs::write(&path, "{").unwrap();
    assert_ne!(w.promote(&[]).0, 0);
    fs::write(&path, original.to_string()).unwrap();
    let candidate = git(&w.work(), &["rev-parse", "HEAD"]);
    w.commit("broken", "the next tree fails its full check");
    git(&w.work(), &["push", "-q", "origin", "trunk"]);
    assert_ne!(w.promote(&[]).0, 0, "stale head");
    git(
        &w.base.join("hub.git"),
        &["update-ref", "refs/heads/main", candidate.trim()],
    );
    assert_ne!(w.promote(&[]).0, 0, "moved base");
}

#[test]
fn slow_follower_resumes_snapshot_publication_after_the_repaired_tip_passes() {
    use std::time::Duration;
    let w = enforced();
    let work = w.work();
    let config = work.join(".langspan/land.json");
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    snapshot["snapshot"] = json!(true);
    fs::write(config, snapshot.to_string()).unwrap();
    let red = w.commit("red.txt", "red snapshot");
    git(&work, &["push", "-q", "origin", "trunk"]);
    w.github("open",json!([{"number":7,"url":"https://github.com/acme/shop/pull/7","title":"old","body":"",
        "headRefOid":red,"headRefName":format!("promote/{}", &red[..12]),"isCrossRepository":false}]));
    armed(&w);
    w.github(
        "issues",
        json!([{"url":"https://github.com/acme/shop/issues/99"}]),
    );
    let state = w.base.join("state");
    let mut cmd = w.command(&[
        "promote",
        "--state-dir",
        state.to_str().unwrap(),
        "--follow",
    ]);
    let _follower = support::Owned::spawn(&mut cmd);
    support::wait_until(
        "follower recorded the red issue",
        Duration::from_secs(30),
        || {
            fs::read_dir(state.join("promote-follow"))
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .any(|d| {
                    fs::read_to_string(d.path().join("last-hold"))
                        .is_ok_and(|s| s.contains("/issues/99"))
                })
        },
    );
    let repair = w.commit("repair.txt", "fix: repair the reported failure");
    git(&w.work(), &["push", "-q", "origin", "trunk"]);
    w.github("issues", json!([]));
    support::wait_until("repaired snapshot opened", Duration::from_secs(95), || {
        requests(&w)
            .iter()
            .any(|args| args.starts_with(&["pr".into(), "create".into()]))
    });
    assert_eq!(
        git(&w.work(), &["rev-parse", "origin/trunk"]).trim(),
        repair
    );
    let calls = requests(&w);
    assert!(
        calls
            .iter()
            .any(|args| args.starts_with(&["pr".into(), "close".into(), "7".into()]))
    );
    let proofs = fs::read_dir(state.join("promotion-proof")).unwrap();
    assert!(proofs.flatten().any(|p| {
        fs::read(p.path())
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|r| r["head"] == repair && r["result"] == "passed")
    }));
}

#[test]
fn the_shipped_full_verifier_requires_all_six_shard_summaries_in_its_own_target() {
    let w = enforced();
    let work = w.work();
    fs::write(
        work.join("gate-checks.sh"),
        format!("exec '{}' \"$@\"\n", support::gate_checks().display()),
    )
    .unwrap();
    fs::write(
        work.join("verify.sh"),
        include_str!("../../scripts/verify-promotion.sh"),
    )
    .unwrap();
    let land = fs::read_to_string(work.join(".langspan/land.json")).unwrap();
    let mut land: Value = serde_json::from_str(&land).unwrap();
    land["policy"] = json!(["gate-checks.sh", "land-gate.sh"]);
    fs::write(work.join(".langspan/land.json"), land.to_string()).unwrap();
    w.commit("land-gate.sh", r#"set -eu
test "$LANGSPAN_GATE_TARGET_DIR" = "$CARGO_TARGET_DIR"
test "$LANGSPAN_GATE_SHARDS" = 6
test "$LANGSPAN_REQUIRE_TOOLS" = 1
mkdir -p "$CARGO_TARGET_DIR/land-gate-shards"
for n in $(cat shards); do
    echo 'Summary [65s] 2 tests run: 2 passed (1 slow), 0 skipped' > "$CARGO_TARGET_DIR/land-gate-shards/shard-$n.log"
done"#);
    w.commit("shards", "1 2 3 4 5");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let (code, result) = w.promote(&[]);
    assert_ne!(code, 0, "{result}");
    assert!(
        result.to_string().contains("full verification failed"),
        "{result}"
    );
    w.commit("shards", "1 2 3 4 5 6");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let (code, result) = w.promote(&[]);
    assert_eq!(code, 0, "{result}");
    w.commit("shards", "2 3 4 5 6");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let (code, result) = w.promote(&[]);
    assert_ne!(
        code, 0,
        "a previous shard log approved the new tree: {result}"
    );
}

#[test]
fn the_daemon_records_an_expired_hold_after_the_follower_exits() {
    use std::time::Duration;
    let state = support::scratch_dir("ls-orphan");
    let parent = state.join("promote-follow");
    support::private_dir(&parent);
    let checkout = parent.join("checkout");
    support::private_dir(&checkout);
    let prior = json!({"run_id":"1","state":"holding","deadline_ms":1,"hold_attempts":0,
        "terminal":false,"reason":"red issue 7","decisions":[]});
    support::private_dir(&checkout.join("runs"));
    for path in [
        checkout.join("state.json"),
        checkout.join("last-hold"),
        checkout.join("runs/1.json"),
    ] {
        fs::write(&path, prior.to_string()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let daemon = support::coordinator(&state);
    support::wait_until("orphan deadline recorded", Duration::from_secs(8), || {
        let record: Value =
            serde_json::from_slice(&fs::read(checkout.join("state.json")).unwrap()).unwrap();
        record["state"] == "failed"
            && record["deadline_ms"] == 1
            && record["recovery_owner"] == "repository owner"
            && record["reason"].as_str().unwrap().contains("red issue 7")
    });
    drop(daemon);
    fs::remove_dir_all(state).unwrap();
}

#[test]
fn the_candidate_cannot_replace_the_full_verifier_or_its_command() {
    let w = enforced();
    let work = w.work();
    let policy = work.join(".langspan/promotion.json");
    let mut changed: Value = serde_json::from_slice(&fs::read(&policy).unwrap()).unwrap();
    changed["full"] = json!(["true"]);
    fs::write(policy, changed.to_string()).unwrap();
    fs::write(work.join("verify.sh"), "exit 0").unwrap();
    w.commit("broken", "full verification fails on this tree");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let (code, result) = w.promote(&[]);
    assert_ne!(code, 0, "{result}");
    assert!(
        result.to_string().contains("full verification failed"),
        "{result}"
    );
    assert!(
        !requests(&w)
            .iter()
            .any(|args| args.iter().any(|a| a == "create"))
    );
}

#[test]
fn a_main_update_during_full_verification_invalidates_the_snapshot() {
    let w = enforced();
    let work = w.work();
    let hub = w.base.join("hub.git");
    let old = git(&hub, &["rev-parse", "main"]);
    let new = git(&hub, &["rev-parse", "trunk"]);
    let change = format!(
        "git -C '{}' update-ref refs/heads/main {} {}",
        hub.display(),
        new.trim(),
        old.trim()
    );
    w.commit("verify.sh", &change);
    w.commit("ready.txt", "another eligible snapshot");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let (code, result) = w.promote(&["--merge"]);
    assert_ne!(code, 0, "{result}");
    assert!(result.to_string().contains("parents changed"), "{result}");
    assert_eq!(git(&hub, &["rev-parse", "main"]), new);
    assert!(!requests(&w).iter().any(|args| {
        args.iter()
            .any(|a| a == "create" || a == "--match-head-commit")
    }));
}

#[path = "merge_queue.rs"]
mod merge_queue;

#[test]
fn p0_an_open_red_issue_holds_a_synchronised_tip() {
    let w = enforced();
    git(&w.work(), &["push", "-q", "origin", "HEAD:main"]);
    w.github(
        "issues",
        json!([{"url":"https://github.com/acme/shop/issues/99"}]),
    );
    let (code, result) = w.promote(&["--merge"]);
    assert_ne!(code, 0);
    assert_eq!(result["delivery"], "synchronised", "{result}");
    assert!(
        result["admission_hold"]
            .as_str()
            .unwrap()
            .contains("/issues/99")
    );
    assert!(result.to_string().contains("/issues/99"), "{result}");
    assert!(
        !requests(&w)
            .iter()
            .any(|call| call.iter().any(|s| s == "create"))
    );
}

#[test]
fn slow_local_proof_outlasting_budget_still_pushes_and_opens_after_closing_stale_pr() {
    let w = enforced();
    let work = w.work();
    let config = work.join(".langspan/land.json");
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    snapshot["snapshot"] = json!(true);
    fs::write(config, snapshot.to_string()).unwrap();
    let stale = w.commit("stale.txt", "stale snapshot");
    git(&work, &["push", "-q", "origin", "trunk"]);
    w.github(
        "open",
        json!([{
            "number": 7,
            "url": "https://github.com/acme/shop/pull/7",
            "title": "old",
            "body": "",
            "headRefOid": stale,
            "headRefName": format!("promote/{}", &stale[..12]),
            "isCrossRepository": false
        }]),
    );
    w.commit("verify.sh", &slow_proof());
    let head = w.commit("fresh.txt", "candidate after slow local proof");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let state = w.base.join("state");
    let started = std::time::Instant::now();
    let output = w
        .command(&["promote", "--state-dir", state.to_str().unwrap(), "--json"])
        .env(
            "LANGSPAN_TEST_PROMOTE_BUDGET_MS",
            STEP_BUDGET_MS.to_string(),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "exit {:?}\nstdout: {stdout}\nstderr: {stderr}",
        output.status.code()
    );
    assert!(
        started.elapsed() > std::time::Duration::from_millis(STEP_BUDGET_MS),
        "the local proof must outlast one step's budget"
    );
    let result: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(result["result"], "opened", "{result}");
    let branch = format!("promote/{}", &head[..12]);
    assert_eq!(
        git(
            &w.base.join("hub.git"),
            &["rev-parse", &format!("refs/heads/{branch}")]
        )
        .trim(),
        head
    );
    let calls = requests(&w);
    assert!(
        calls
            .iter()
            .any(|args| args.starts_with(&["pr".into(), "close".into(), "7".into()])),
        "{calls:?}"
    );
    assert!(
        calls.iter().any(|args| {
            args.starts_with(&["pr".into(), "create".into()])
                && args
                    .windows(2)
                    .any(|pair| pair == ["--head", branch.as_str()])
        }),
        "{calls:?}"
    );
}

#[test]
fn slow_local_proof_outlasting_budget_without_stale_pr_still_finishes_reconciliation() {
    let w = enforced();
    let work = w.work();
    let config = work.join(".langspan/land.json");
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    snapshot["snapshot"] = json!(true);
    fs::write(config, snapshot.to_string()).unwrap();
    w.commit("verify.sh", &slow_proof());
    let head = w.commit(
        "fresh.txt",
        "candidate after slow local proof without stale pr",
    );
    git(&work, &["push", "-q", "origin", "trunk"]);
    let state = w.base.join("state");
    let started = std::time::Instant::now();
    let output = w
        .command(&["promote", "--state-dir", state.to_str().unwrap(), "--json"])
        .env(
            "LANGSPAN_TEST_PROMOTE_BUDGET_MS",
            STEP_BUDGET_MS.to_string(),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "exit {:?}\nstdout: {stdout}\nstderr: {stderr}",
        output.status.code()
    );
    assert!(
        started.elapsed() > std::time::Duration::from_millis(STEP_BUDGET_MS),
        "the local proof must outlast one step's budget"
    );
    let result: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(result["result"], "opened", "{result}");
    let branch = format!("promote/{}", &head[..12]);
    assert_eq!(
        git(
            &w.base.join("hub.git"),
            &["rev-parse", &format!("refs/heads/{branch}")]
        )
        .trim(),
        head
    );
}

#[test]
fn post_proof_push_timeout_names_the_push_step_and_deadline() {
    let w = enforced();
    let work = w.work();
    let config = work.join(".langspan/land.json");
    let mut snapshot: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    snapshot["snapshot"] = json!(true);
    fs::write(config, snapshot.to_string()).unwrap();
    let head = w.commit("fresh.txt", "candidate with slow snapshot push");
    git(&work, &["push", "-q", "origin", "trunk"]);
    let hook = w.base.join("hub.git/hooks/pre-receive");
    support::write_executable(&hook, "#!/bin/sh\nsleep 2\nexit 0\n");
    let state = w.base.join("state");
    let output = w
        .command(&["promote", "--state-dir", state.to_str().unwrap(), "--json"])
        .env("LANGSPAN_TEST_PROMOTE_CALL_MS", "400")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let branch = format!("promote/{}", &head[..12]);
    assert!(
        stderr.contains(&format!("pushing {branch} ran out of its 400 ms deadline")),
        "{stderr}"
    );
    assert!(
        !stderr.contains("Git operation deadline elapsed"),
        "{stderr}"
    );
}
