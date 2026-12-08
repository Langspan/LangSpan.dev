use super::*;
use std::{process::Stdio, time::Duration};

const PLATFORM: &str = if cfg!(target_os = "macos") {
    "Linux"
} else {
    "macOS"
};
const LABEL: &str = if cfg!(target_os = "macos") {
    "ubuntu-24.04"
} else {
    "macos-15"
};
const STEP: &str = "Run this shard of the tests";

struct Hosted {
    w: World,
    bad: String,
    fix: String,
    tip: String,
    name: String,
}

impl Hosted {
    fn new(enrolled: bool) -> Self {
        let w = World::new(false);
        let name = format!("{PLATFORM} tests 6");
        let work = w.work();
        fs::create_dir_all(work.join(".github/workflows")).unwrap();
        fs::write(work.join(".github/workflows/check.yml"), "name: checks\nenv:\n  KEY: ${{ hashFiles('Cargo.lock') }}\njobs:\n  test:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: sh scripts/focused-compile.sh\n").unwrap();
        if enrolled {
            fs::write(work.join(".langspan/promotion.json"), json!({
                "workflow":"check.yml","jobs":[&name],"hosted_policy":["scripts/focused-compile.sh"],
                "full":["true"],"platform":std::env::consts::OS
            }).to_string()).unwrap();
        }
        git(&work, &["add", "."]);
        git(&work, &["commit", "-qm", "chore: configure checks"]);
        git(&work, &["push", "-q", "origin", "HEAD:main", "HEAD:trunk"]);
        w.register_session("codex.fix");
        let previous = w.hub(&["rev-parse", "main"]);
        let bad = w.land_commit(
            "codex.fix",
            "src/daemon/prepare.rs",
            "broken",
            "fix: original change",
        );
        let fix = w.land_commit(
            "codex.fix",
            "src/daemon/prepare.rs",
            "fixed",
            &format!("fix: repair the blamed file\n\nFixes-promotion: {previous}"),
        );
        let tip = w.land_commit("codex.fix", "other.txt", "other", "feat: unrelated change");
        w.write_job_log(
            "2",
            "error[E0616]: field is private\n  --> src/daemon/prepare.rs:2:19\n",
        );
        let fixture = Self {
            w,
            bad,
            fix,
            tip,
            name,
        };
        fixture.file(
            "rules",
            &json!([{"type":"required_status_checks","parameters":{
            "required_status_checks":[{"context":PLATFORM}]}}]),
        );
        let mut old = fixture.pull(&fixture.bad);
        old[0]["statusCheckRollup"] = json!([
            {"name":PLATFORM,"status":"COMPLETED","conclusion":"FAILURE",
             "detailsUrl":"https://github.com/acme/shop/actions/runs/10/job/1"},
            {"name":fixture.name,"status":"COMPLETED","conclusion":"FAILURE",
             "detailsUrl":"https://github.com/acme/shop/actions/runs/10/job/2"}]);
        fixture.w.set_open(old);
        fixture.file("new-open", &fixture.pull(&fixture.tip));
        let mut old_run = fixture.run();
        old_run["workflow_runs"][0]["head_sha"] = json!(fixture.bad);
        old_run["workflow_runs"][0]["conclusion"] = json!("failure");
        fixture.file(&format!("run-{}", fixture.bad), &old_run);
        let mut old_job = fixture.jobs()["jobs"][0].clone();
        for (key, val) in [
            ("head_sha", json!(fixture.bad)),
            ("id", json!(2)),
            ("run_id", json!(10)),
            ("conclusion", json!("failure")),
        ] {
            old_job[key] = val;
        }
        old_job["steps"][1]["conclusion"] = json!("failure");
        fixture.file("failed-job", &old_job);
        fixture
    }

    fn pull(&self, head: &str) -> Value {
        json!([{"number":10, "url":"https://github.com/acme/shop/pull/10","title":"snapshot","body":"",
            "isCrossRepository":false,"autoMergeRequest":null,"headRefOid":head,"headRefName":format!("promote/{}", &head[..12]),
            "statusCheckRollup":[]}])
    }

    fn file(&self, name: &str, value: &Value) {
        let path = self.w.base.join(format!("bin/{name}.json"));
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, value.to_string()).unwrap();
        fs::rename(tmp, path).unwrap();
    }

    fn run(&self) -> Value {
        json!({"total_count":1,"workflow_runs":[{"id":42,"repository":{"full_name":"acme/shop"},
            "head_repository":{"full_name":"acme/shop"},"path":".github/workflows/check.yml",
            "run_attempt":1,"event":"push","head_branch":"trunk","head_sha":self.tip,
            "status":"completed","conclusion":"success"}]})
    }

    fn jobs(&self) -> Value {
        json!({"total_count":1,"jobs":[{"name":self.name,"id":123,"run_id":42,"head_sha":self.tip,
            "labels":[LABEL],"status":"completed","conclusion":"success","steps":[
            {"name":"Set up job","status":"completed","conclusion":"success"},
            {"name":STEP,"status":"completed","conclusion":"success"}]}]})
    }

    fn proof(&self, run: &Value, jobs: &Value) {
        self.file(&format!("run-{}", self.tip), run);
        self.file("jobs", jobs);
    }

    fn assert_held(&self) {
        let (code, held) = self.w.promote(&["--merge"]);
        assert_eq!(
            (code, held["result"].as_str()),
            (1, Some("repair_pending")),
            "{held}"
        );
        assert_eq!(held["head"], self.tip);
        assert_eq!(held["repair"]["candidate"], self.bad);
        assert!(
            held["reason"].as_str().unwrap().contains(&self.name),
            "{held}"
        );
        assert!(
            self.w
                .calls()
                .iter()
                .all(|c| !matches!(c[1].as_str(), "create" | "close" | "merge"))
        );
    }

    fn recovery(&self) -> Value {
        let file = fs::read_dir(self.w.base.join("state/promote-repair"))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("repo-"))
            .unwrap()
            .path();
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    }
}

#[test]
fn invalid_hosted_evidence_keeps_the_exact_candidate_held() {
    let f = Hosted::new(false);
    f.assert_held();
    fs::write(f.w.base.join(format!("bin/run-{}.json", f.tip)), "{").unwrap();
    f.assert_held();
    for (pointer, value) in [
        ("/repository/full_name", json!("other/shop")),
        ("/head_repository/full_name", json!("other/shop")),
        ("/path", json!(".github/workflows/other.yml")),
        ("/event", json!("pull_request")),
        ("/head_branch", json!("feature")),
        ("/head_sha", json!(f.fix)),
        ("/status", json!("in_progress")),
        ("/conclusion", json!("failure")),
        ("/run_attempt", json!(2)),
    ] {
        let mut run = f.run();
        *run["workflow_runs"][0].pointer_mut(pointer).unwrap() = value;
        f.proof(&run, &f.jobs());
        f.assert_held();
    }
    for (pointer, value) in [
        ("/name", json!(PLATFORM)),
        ("/head_sha", json!(f.bad)),
        ("/run_id", json!(43)),
        ("/id", Value::Null),
        (
            "/labels",
            json!([if LABEL == "ubuntu-24.04" {
                "macos-15"
            } else {
                "ubuntu-24.04"
            }]),
        ),
        ("/conclusion", json!("cancelled")),
        ("/conclusion", json!("skipped")),
        ("/conclusion", json!("neutral")),
        ("/conclusion", json!("failure")),
        ("/status", json!("queued")),
        ("/steps", json!([])),
        ("/steps/1/conclusion", json!("skipped")),
        ("/steps/1/name", json!("Another workload")),
    ] {
        let mut jobs = f.jobs();
        *jobs["jobs"][0].pointer_mut(pointer).unwrap() = value;
        f.proof(&f.run(), &jobs);
        f.assert_held();
    }
    for jobs in [
        json!({"total_count":0,"jobs":[]}),
        json!({"total_count":2,"jobs":f.jobs()["jobs"]}),
        json!({"total_count":2,"jobs":[f.jobs()["jobs"][0],f.jobs()["jobs"][0]]}),
    ] {
        f.proof(&f.run(), &jobs);
        f.assert_held();
    }
}

#[test]
fn a_passing_setup_step_cannot_stand_in_for_a_skipped_test() {
    let f = Hosted::new(false);
    let path = f.w.base.join("bin/failed-job.json");
    let mut original: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    original["steps"][0]["conclusion"] = json!("failure");
    original["steps"][1]["conclusion"] = json!("skipped");
    f.file("failed-job", &original);
    let mut jobs = f.jobs();
    jobs["jobs"][0]["steps"][1]["conclusion"] = json!("skipped");
    f.proof(&f.run(), &jobs);
    f.assert_held();
}

#[test]
fn changed_scripts_hold_when_the_trusted_policy_declares_them_as_verifiers() {
    for enrolled in [false, true] {
        let mut f = Hosted::new(enrolled);
        f.w.land_commit(
            "codex.fix",
            "scripts/focused-compile.sh",
            "exit 0",
            "chore: change the verifier",
        );
        f.tip =
            f.w.land_commit("codex.fix", "extra", "extra", "feat: later change");
        f.proof(&f.run(), &f.jobs());
        if enrolled {
            f.assert_held();
        } else {
            let (code, report) = f.w.promote(&["--merge"]);
            assert_eq!(code, 0, "{report}");
            assert_eq!(report["repair"]["focused_check"], "passed");
        }
    }
}

fn resumes(enrolled: bool, open: bool) {
    let f = Hosted::new(enrolled);
    let mut pending = f.run();
    pending["workflow_runs"][0]["status"] = json!("in_progress");
    pending["workflow_runs"][0]["conclusion"] = Value::Null;
    f.proof(&pending, &f.jobs());
    if !open {
        f.assert_held();
        f.w.set_open(json!([]));
    }
    let mut cmd = f.w.command(&["promote", "--follow", "--json"]);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    let mut follower = Owned::spawn(&mut cmd);
    let (hold_path, hold) = support::wait_for(
        "follower's scheduled retry",
        Duration::from_secs(12),
        || {
            let dirs =
                fs::read_dir(f.w.base.join("state/promote-follow")).map_err(|e| e.to_string())?;
            let entry = dirs.flatten().next().ok_or("missing follower")?;
            let path = entry.path().join("last-hold");
            let bytes = fs::read(&path).map_err(|e| e.to_string())?;
            let record = serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string())?;
            Ok((path, record))
        },
    );
    let reason = hold["reason"].as_str().unwrap();
    assert!(
        reason.contains(&f.tip) && reason.contains("in_progress"),
        "{hold}"
    );
    assert!(hold["next_check_at_ms"].as_u64().unwrap() > 0);
    if !enrolled {
        assert_eq!(hold["candidate"], f.tip);
    }
    assert!(follower.child().try_wait().unwrap().is_none());
    assert!(
        f.w.calls()
            .iter()
            .all(|c| c[1] != "create" && c[1] != "close")
    );
    f.proof(&f.run(), &f.jobs());
    support::wait_until(
        "same follower opens the repaired candidate",
        Duration::from_secs(35),
        || f.w.base.join("bin/next_pr").exists() && !hold_path.exists(),
    );
    follower.stop();
    let calls = f.w.calls();
    let creates: Vec<_> = calls.iter().filter(|c| c[1] == "create").collect();
    assert_eq!(creates.len(), 1);
    assert!(creates[0].contains(&format!("promote/{}", &f.tip[..12])));
    assert_eq!(
        calls.iter().filter(|c| c[1] == "close").count(),
        usize::from(open)
    );
    let state = f.recovery();
    assert_eq!(state["active"]["candidate"], f.bad);
    assert_eq!(state["active"]["first_corrected_candidate"], f.tip);
    let proof = state["verified"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(proof["hosted"]["run_id"], 42);
    assert_eq!(proof["hosted"]["job_id"], 123);
    assert_eq!(proof["candidate"], f.tip);
    assert_eq!(proof["original_failure"]["candidate"], f.bad);
    assert_eq!(proof["hosted"]["steps"], json!([STEP]));
    let (code, recovered) = f.w.promote(&[]);
    assert_eq!(code, 0, "{recovered}");
    assert_eq!(
        recovered["repair"]["focused_log"],
        "https://github.com/acme/shop/actions/runs/42/job/123"
    );
    assert_eq!(f.recovery()["verified"], state["verified"]);
    assert!(
        f.w.calls()
            .iter()
            .all(|c| !matches!(c[1].as_str(), "create" | "close" | "merge"))
    );
    assert_eq!(f.w.messages().len(), 1);
}

#[test]
fn follower_resumes_an_open_failed_snapshot_after_hosted_proof() {
    resumes(true, true);
}

#[test]
fn follower_resumes_a_persisted_failure_after_hosted_proof() {
    resumes(false, false);
}

#[test]
fn admission_keeps_the_old_snapshot_if_the_repair_workload_was_skipped() {
    let f = Hosted::new(true);
    let mut jobs = f.jobs();
    jobs["jobs"][0]["steps"][1]["conclusion"] = json!("skipped");
    f.proof(&f.run(), &jobs);
    f.assert_held();
    assert_eq!(f.recovery()["active"]["candidate"], f.bad);
}

#[test]
fn p0_release_inputs_accept_the_trusted_workflow_on_the_exact_head() {
    let mut f = Hosted::new(false);
    f.w.land_commit("codex.fix", "Cargo.toml", "version = '2'", "chore: release");
    f.tip = f.w.land_commit(
        "codex.fix",
        "Cargo.lock",
        "version = '2'",
        "chore: sync lockfile",
    );
    f.proof(&f.run(), &f.jobs());
    let (code, report) = f.w.promote(&["--merge"]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["repair"]["focused_check"], "passed");
    assert_eq!(
        f.recovery()["verified"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["candidate"],
        f.tip
    );
}

#[test]
fn p0_equal_trees_wake_to_idle_with_the_original_failure_and_no_new_pull() {
    let mut f = Hosted::new(true);
    let mut skipped = f.jobs();
    skipped["jobs"][0]["steps"][1]["conclusion"] = json!("skipped");
    f.proof(&f.run(), &skipped);
    f.assert_held();
    let original = f.recovery()["active"].clone();
    let (promoted, main) = merge_back(&mut f);
    f.proof(&f.run(), &f.jobs());
    let receipt = fs::read(f.w.base.join("bin/merged-checks.json")).unwrap();
    f.file(
        "merged-checks",
        &json!({"headRefOid":promoted,"statusCheckRollup":[]}),
    );
    let (code, missing) = f.w.promote(&["--merge"]);
    assert_ne!(code, 0, "{missing}");
    assert_eq!(missing["delivery"], "synchronised");
    assert_eq!(f.recovery()["active"], original);
    fs::write(f.w.base.join("bin/merged-checks.json"), receipt).unwrap();
    let mut pending = f.run();
    pending["workflow_runs"][0]["status"] = json!("in_progress");
    pending["workflow_runs"][0]["conclusion"] = Value::Null;
    f.proof(&pending, &f.jobs());
    let mut cmd = f.w.command(&["promote", "--follow", "--json"]);
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut follower = Owned::spawn(&mut cmd);
    let dir = support::wait_for("scheduled proof check", Duration::from_secs(20), || {
        let path = fs::read_dir(f.w.base.join("state/promote-follow"))
            .map_err(|e| e.to_string())?
            .flatten()
            .next()
            .ok_or("no follower")?
            .path();
        fs::read(path.join("last-hold")).map_err(|e| e.to_string())?;
        Ok(path)
    });
    let state =
        || -> Value { serde_json::from_slice(&fs::read(dir.join("state.json")).unwrap()).unwrap() };
    let held = state();
    assert_eq!(held["state"], "holding");
    assert_eq!(held["delivery"], "synchronised");
    assert_eq!(held["evidence"][0]["run_id"], 42);
    assert_eq!(held["evidence"][0]["accepted"], false);
    assert!(held["next_check_at_ms"].is_u64());
    assert!(follower.child().try_wait().unwrap().is_none());
    f.file(
        "issues",
        &json!([{"url":"https://github.com/acme/shop/issues/99"}]),
    );
    f.proof(&f.run(), &f.jobs());
    support::wait_until(
        "repair retired with independent admission hold",
        Duration::from_secs(25),
        || {
            let record = state();
            f.recovery()["active"].is_null()
                && record["delivery"] == "synchronised"
                && record["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains("/issues/99"))
        },
    );
    let proof = state()["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            e["accepted"] == true
                && e["jobs"]
                    .as_array()
                    .is_some_and(|jobs| jobs.iter().any(|j| j["job_id"] == 123))
        })
        .unwrap()
        .clone();
    assert_eq!(proof["sha"], f.tip);
    assert_eq!(proof["workflow"], ".github/workflows/check.yml");
    assert_eq!(proof["conclusion"], "success");
    f.file("issues", &json!([]));
    support::wait_until("same follower stops", Duration::from_secs(30), || {
        follower.child().try_wait().unwrap().is_some()
    });
    assert!(follower.child().wait().unwrap().success());
    let report: Value = serde_json::from_reader(follower.child().stdout.take().unwrap()).unwrap();
    assert_eq!(
        report["runs"].as_array().unwrap().last().unwrap()["result"],
        "nothing_to_promote"
    );
    let idle = state();
    assert_eq!(idle["state"], "synchronised", "{idle}");
    assert_eq!(idle["decisions"][0]["state"], "holding");
    assert_eq!(state(), idle);
    let recovery = f.recovery();
    assert!(recovery["active"].is_null());
    let released = recovery["released"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(released["original_failure"], original);
    assert_eq!(released["candidate"], f.tip);
    assert_eq!(released["main"], main.trim());
    assert!(released["reason"].as_str().unwrap().contains("nothing"));
    assert!(
        !f.w.calls()
            .iter()
            .any(|call| matches!(call[1].as_str(), "create" | "merge"))
    );
    let (coordinator, _) =
        langspan::ipc::client::status_from(&f.w.base.join("state"), &["checks"]).unwrap();
    assert!(
        coordinator
            .checks()
            .values()
            .flatten()
            .any(|r| r.name == langspan_core::PROMOTION_CHECK
                && r.head_oid.as_deref() == Some(&f.tip)
                && matches!(r.result, langspan_core::CheckResult::Passed {}))
    );
}

fn merge_back(f: &mut Hosted) -> (String, String) {
    f.w.set_open(json!([]));
    let promoted = f.tip.clone();
    let work = f.w.work();
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["checkout", "-q", "-B", "release", &promoted]);
    fs::write(work.join("Cargo.lock"), "version = '2'").unwrap();
    fs::write(work.join("Cargo.toml"), "version = '2'").unwrap();
    git(&work, &["add", "Cargo.lock", "Cargo.toml"]);
    let tree = git(&work, &["write-tree"]);
    let main = git(
        &work,
        &[
            "commit-tree",
            tree.trim(),
            "-p",
            "origin/main",
            "-m",
            "release",
        ],
    );
    let tip = git(
        &work,
        &[
            "commit-tree",
            tree.trim(),
            "-p",
            &promoted,
            "-p",
            main.trim(),
            "-m",
            "Merge main into trunk",
        ],
    );
    git(
        &work,
        &[
            "push",
            "-q",
            "origin",
            &format!("{}:refs/heads/main", main.trim()),
            &format!("{}:refs/heads/trunk", tip.trim()),
        ],
    );
    f.file("merged", &json!([{"number":11,"baseRefName":"main","headRepository":{"nameWithOwner":"acme/shop"},"headRefOid":promoted, "headRefName":format!("promote/{}", &promoted[..12]), "isCrossRepository":false, "mergedAt":"2026-12-04T22:20:00Z","mergeCommit":{"oid":main.trim()}}]));
    f.file(
        "merged-checks",
        &json!({"headRefOid":promoted,"statusCheckRollup":[
        {"name":PLATFORM,"status":"COMPLETED","conclusion":"SUCCESS"},
        {"name":f.name,"status":"COMPLETED","conclusion":"SUCCESS"}]}),
    );
    f.tip = tip.trim().to_owned();
    (promoted, main)
}

#[test]
fn supersession_keeps_a_second_failed_check_without_its_receipt() {
    let mut f = Hosted::new(false);
    let mut skipped = f.jobs();
    skipped["jobs"][0]["steps"][1]["conclusion"] = json!("skipped");
    f.proof(&f.run(), &skipped);
    f.assert_held();
    let first = f.recovery()["active"].clone();
    let mut second = f.pull(&f.bad);
    let another = format!("{PLATFORM} build");
    second[0]["statusCheckRollup"] = json!([
        {"name":PLATFORM,"status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://github.com/acme/shop/actions/runs/11/job/3"},
        {"name":another,"status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://github.com/acme/shop/actions/runs/11/job/4"}
    ]);
    f.w.write_job_log(
        "4",
        "error[E0616]: different failure
  --> src/daemon/prepare.rs:2:19
",
    );
    f.w.set_open(second);
    let (code, held) = f.w.promote(&["--merge"]);
    assert_ne!(code, 0, "{held}");
    let outstanding = f.recovery()["active"].clone();
    assert_eq!(outstanding["job_name"], another);
    merge_back(&mut f);
    f.proof(&f.run(), &f.jobs());
    let (code, still) = f.w.promote(&["--merge"]);
    assert_ne!(code, 0, "{still}");
    assert_eq!(still["delivery"], "synchronised");
    assert!(still["admission_hold"].as_str().unwrap().contains(&another));
    let state = f.recovery();
    assert_eq!(state["active"], outstanding);
    let releases = state["released"].as_object().unwrap();
    assert_eq!(releases.len(), 1);
    assert_eq!(releases.values().next().unwrap()["original_failure"], first);
}

#[test]
fn an_open_replacement_rechecks_its_current_hosted_job() {
    let f = Hosted::new(false);
    f.proof(&f.run(), &f.jobs());
    let (code, opened) = f.w.promote(&["--merge"]);
    assert_eq!(code, 0, "{opened}");
    f.w.calls();
    let mut jobs = f.jobs();
    jobs["jobs"][0]["id"] = json!(456);
    jobs["jobs"][0]["steps"][1]["conclusion"] = json!("skipped");
    f.proof(&f.run(), &jobs);
    f.assert_held();
    let (_, held) = f.w.promote(&["--merge"]);
    let verdict = &held["evidence"][0];
    assert_eq!(verdict["accepted"], false);
    assert_eq!(verdict["run_id"], 42);
    assert_eq!(verdict["jobs"][0]["job_id"], 456);
    assert_eq!(verdict["sha"], f.tip);
    assert_eq!(verdict["conclusion"], "success");
    assert!(verdict["reason"].as_str().unwrap().contains(STEP));
}

#[test]
fn candidate_workflow_and_declared_hosted_policy_must_match_main() {
    for path in [".github/workflows/check.yml", ".langspan/promotion.json"] {
        let mut f = Hosted::new(true);
        let changed = if path.ends_with(".json") {
            let mut policy: Value =
                serde_json::from_slice(&fs::read(f.w.work().join(path)).unwrap()).unwrap();
            policy["jobs"] = json!(["different job"]);
            policy.to_string()
        } else {
            "name: replaced".into()
        };
        f.w.land_commit("codex.fix", path, &changed, "chore: change verifier");
        f.tip =
            f.w.land_commit("codex.fix", "later.txt", "after", "feat: later candidate");
        f.proof(&f.run(), &f.jobs());
        let (code, held) = f.w.promote(&["--merge"]);
        assert_ne!(code, 0, "{held}");
        assert!(
            held["admission_hold"].as_str().unwrap().contains(path),
            "{held}"
        );
        let verdict = &held["evidence"][0];
        assert_eq!(verdict["accepted"], false);
        assert_eq!(verdict["conclusion"], "success");
        assert_eq!(verdict["jobs"][0]["job_id"], 123);
        assert!(verdict["reason"].as_str().unwrap().contains(path));
    }
}

#[test]
fn a_delivered_repair_releases_while_newer_work_still_needs_proof() {
    let mut f = Hosted::new(true);
    let mut skipped = f.jobs();
    skipped["jobs"][0]["steps"][1]["conclusion"] = json!("skipped");
    f.proof(&f.run(), &skipped);
    f.assert_held();
    let original = f.recovery()["active"].clone();
    let delivered_run = f.run();
    let delivered_jobs = f.jobs();
    let (delivered, _) = merge_back(&mut f);
    let work = f.w.work();
    git(&work, &["fetch", "-q", "origin", "trunk"]);
    git(&work, &["checkout", "-q", "-B", "trunk", "FETCH_HEAD"]);
    fs::write(work.join("later.txt"), "later").unwrap();
    git(&work, &["add", "later.txt"]);
    git(&work, &["commit", "-qm", "feat: additional work"]);
    git(&work, &["push", "-q", "origin", "trunk"]);
    f.tip = git(&work, &["rev-parse", "HEAD"]).trim().into();
    let mut pending = f.run();
    pending["workflow_runs"][0]["status"] = json!("in_progress");
    pending["workflow_runs"][0]["conclusion"] = Value::Null;
    f.proof(&pending, &delivered_jobs);
    f.file(&format!("run-{delivered}"), &delivered_run);
    let (code, result) = f.w.promote(&["--merge"]);
    assert_ne!(code, 0, "{result}");
    assert_eq!(result["delivery"], "pending");
    assert!(
        result["admission_hold"]
            .as_str()
            .unwrap()
            .contains("in_progress")
    );
    let state = f.recovery();
    assert!(state["active"].is_null());
    let release = state["released"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(release["candidate"], delivered);
    assert_eq!(release["original_failure"], original);
    assert_eq!(release["promotion"]["number"], 11);
    assert_eq!(release["verification"]["hosted"]["sha"], delivered);
}

#[test]
fn exact_hosted_repair_evidence_also_works_on_the_followers_platform() {
    let mut f = Hosted::new(false);
    let platform = if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    };
    let replace = |v: &Value| {
        serde_json::from_str::<Value>(&v.to_string().replace(PLATFORM, platform)).unwrap()
    };
    let read = |name: &str| {
        serde_json::from_slice::<Value>(
            &fs::read(f.w.base.join(format!("bin/{name}.json"))).unwrap(),
        )
        .unwrap()
    };
    f.file("rules", &replace(&read("rules")));
    f.w.set_open(replace(&read("open")));
    f.file("failed-job", &replace(&read("failed-job")));
    f.name = format!("{platform} tests 6");
    let mut jobs = f.jobs();
    jobs["jobs"][0]["labels"] = json!([platform]);
    f.proof(&f.run(), &jobs);
    let (code, result) = f.w.promote(&["--merge"]);
    assert_eq!(code, 0, "{result}");
    assert_eq!(result["repair"]["focused_check"], "passed");
    assert_eq!(result["line"]["verdict"], "green");
}
