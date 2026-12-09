use super::*;

struct Attempt {
    world: World,
    queue: PathBuf,
    tree: String,
    definition: String,
}

impl Attempt {
    fn new(name: &str) -> Self {
        let world = World::new(name, "exit");
        world.grant(true);
        world.issues(&[(12, &[])]);
        let queue = world.queue("12 -\n");
        fs::write(world.root().join(".git/info/exclude"), "verify\n").unwrap();
        fs::write(world.root().join("verify"), "exit 1\n").unwrap();
        let tree = support::git(&world.root(), &["rev-parse", "HEAD^{tree}"])
            .trim()
            .to_owned();
        let definition = support::git(&world.root(), &["hash-object", "verify"])
            .trim()
            .to_owned();
        assert_eq!(started(&world.pass(&queue, &[])), vec![12]);
        let record = world.records().pop().unwrap();
        if let Some(pid) = record["process"]["pid"].as_u64() {
            support::process_gone(pid as i32);
        }
        Self {
            world,
            queue,
            tree,
            definition,
        }
    }

    fn report(&self, kind: &str, cause: &str) {
        let out = self.submit(kind, cause);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn submit(&self, kind: &str, cause: &str) -> Output {
        self.world.langspan(
            &["dispatch", "record-failure", "12", "1", kind],
            &[
                "--check",
                "verify",
                "--tree",
                &self.tree,
                "--definition",
                &self.definition,
                "--cause",
                cause,
            ],
        )
    }

    fn status(&self) -> String {
        let out = self.world.langspan(&["dispatch", "status"], &[]);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn parked(&self) {
        let pass = self.world.pass(&self.queue, &[]);
        assert!(started(&pass).is_empty(), "{pass}");
        assert_eq!(self.world.records().len(), 1);
        let status = self.status();
        for required in [
            "Parked #12",
            "verify",
            "invalid manifest",
            &self.tree,
            "langspan dispatch retry 12",
        ] {
            assert!(status.contains(required), "{status}");
        }
        let out = self.world.langspan(&["dispatch", "status", "--json"], &[]);
        let status: Value = serde_json::from_slice(&out.stdout).unwrap();
        let failure = &status["parked"][0];
        assert_eq!(failure["issue"], 12);
        assert_eq!(failure["attempt"], 1);
        assert_eq!(failure["kind"], "deterministic");
        assert_eq!(failure["check"], "verify");
        assert_eq!(failure["definition"], self.definition);
        assert_eq!(failure["tree"], self.tree);
        assert_eq!(failure["repository"], "o/r");
        assert_eq!(
            failure["issue_text"],
            self.world.records()[0]["offer"]["issue_text"]
        );
        assert!(failure["issue_text"].is_string());
    }

    fn retries(&self) {
        let pass = self.world.pass(&self.queue, &[]);
        assert_eq!(started(&pass), vec![12], "{pass}");
        assert_eq!(pass["started"][0]["attempt"], 2);
        assert!(!self.status().contains("Parked #12"));
    }
}

#[test]
fn identical_failure_parks_one_attempt_and_the_owner_can_retry() {
    let attempt = Attempt::new("park-owner");
    attempt.report("deterministic", "invalid manifest");
    attempt.parked();
    let out = attempt.world.langspan(&["dispatch", "retry", "12"], &[]);
    assert!(out.status.success(), "{out:?}");
    attempt.report("deterministic", "invalid manifest");
    attempt.retries();
    assert!(
        !attempt
            .submit("deterministic", "late result")
            .status
            .success()
    );
    assert!(!attempt.status().contains("Parked #12"));
}

#[test]
fn edited_issue_body_retries_the_parked_attempt() {
    let attempt = Attempt::new("park-body");
    attempt.report("deterministic", "invalid manifest");
    attempt.parked();
    fs::write(attempt.world.base.join("record/issues.json"),
        json!([{"number":12,"title":"Issue 12","labels":[{"name":"blocked"}],"body":"Corrected acceptance"}]).to_string()).unwrap();
    assert!(started(&attempt.world.pass(&attempt.queue, &[])).is_empty());
    assert!(!attempt.status().contains("Parked #12"));
    attempt.world.issues(&[(12, &[])]);
    attempt.parked();
    attempt.world.issues(&[]);
    assert!(started(&attempt.world.pass(&attempt.queue, &[])).is_empty());
    assert!(!attempt.status().contains("Parked #12"));
    fs::write(
        attempt.world.base.join("record/issues.json"),
        json!([{"number":12,"title":"Issue 12","labels":[],"body":"Corrected acceptance"}])
            .to_string(),
    )
    .unwrap();
    attempt.retries();
}

#[test]
fn changed_working_tree_retries_the_parked_attempt() {
    let attempt = Attempt::new("park-tree");
    attempt.report("deterministic", "invalid manifest");
    attempt.parked();
    fs::write(attempt.world.root().join("manifest"), "fixed").unwrap();
    attempt.retries();
}

#[test]
fn changed_check_definition_retries_on_the_same_tree() {
    let attempt = Attempt::new("park-definition");
    attempt.report("deterministic", "invalid manifest");
    attempt.parked();
    fs::write(attempt.world.root().join("verify"), "exit 0\n").unwrap();
    attempt.retries();
}

#[test]
fn changed_recorded_cause_retries_on_the_same_inputs() {
    let attempt = Attempt::new("park-cause");
    attempt.report("deterministic", "invalid manifest");
    attempt.parked();
    attempt.report("deterministic", "missing dependency");
    attempt.retries();
}

#[test]
fn deterministic_failure_after_a_transient_report_parks_the_same_attempt() {
    let attempt = Attempt::new("park-after-transient");
    attempt.report("transient", "registry unavailable");
    attempt.report("deterministic", "invalid manifest");
    attempt.parked();
}

#[test]
fn transient_failure_retries_and_keeps_its_own_status() {
    let attempt = Attempt::new("park-transient");
    attempt.report("transient", "registry unavailable");
    attempt.retries();
    let status = attempt.status();
    assert!(
        status.contains("Transient retry #12") && status.contains("registry unavailable"),
        "{status}"
    );
}

#[test]
fn the_failed_check_reports_before_its_worker_exits_and_the_next_issue_gets_the_slot() {
    let world = World::new("park-wrapper", "exit");
    world.grant(true);
    world.issues(&[(12, &[]), (13, &[])]);
    let queue = world.queue("12 -\n13 -\n");
    fs::write(world.root().join("verify"), "test -f manifest || exit 23\n").unwrap();
    support::git(&world.root(), &["add", "verify"]);
    support::git(&world.root(), &["commit", "-qm", "Add the check"]);
    std::os::unix::fs::symlink(
        env!("CARGO_BIN_EXE_langspan"),
        world.base.join("bin/langspan"),
    )
    .unwrap();
    support::write_executable(
        world.base.join("bin/claude"),
        r#"#!/bin/sh
cat >/dev/null
[ "$LANGSPAN_DISPATCH_ISSUE" = 13 ] && exit 0
tree=$(git rev-parse 'HEAD^{tree}') || exit 1
definition=$(git hash-object --no-filters -- verify) || exit 1
sh verify
code=$?
if [ "$code" = 23 ]; then
  langspan dispatch record-failure "$LANGSPAN_DISPATCH_ISSUE" "$LANGSPAN_DISPATCH_ATTEMPT" deterministic --check verify --tree "$tree" --definition "$definition" --cause "missing manifest"
  echo "$?" > "$DISPATCH_TEST_RECORD/report-exit"
fi
"#,
    );
    assert_eq!(started(&world.pass(&queue, &[])), vec![12]);
    let exit = world.base.join("record/report-exit");
    support::wait_until("check reports its cause", Duration::from_secs(15), || {
        fs::read_to_string(&exit).is_ok_and(|s| !s.is_empty())
    });
    if let Some(pid) = world.records()[0]["process"]["pid"].as_u64() {
        support::process_gone(pid as i32);
    }
    assert_eq!(started(&world.pass(&queue, &[])), vec![13]);
    assert_eq!(fs::read_to_string(exit).unwrap().trim(), "0");
}
