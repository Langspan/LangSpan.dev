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
        fs::write(work.join(".github/workflows/check.yml"), "name: checks\njobs:\n  test:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: sh scripts/focused-compile.sh\n").unwrap();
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
fn a_changed_workflow_script_cannot_attest_to_the_original_workload() {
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
        f.assert_held();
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
