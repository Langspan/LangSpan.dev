#![cfg(unix)]

mod support;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const JUNIT: &str = r#"<testsuites><testsuite name="langspan::store">
<testcase classname="langspan::store" name="steady"/>
<testcase classname="langspan::store" name="retried"><flakyFailure message="try 1"/></testcase>
<testcase classname="langspan::store" name="broken"><flakyFailure/><failure/></testcase>
</testsuite></testsuites>
"#;

struct Repo {
    root: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let root = support::scratch_dir("ls-ledger");
        std::fs::create_dir_all(root.join("repo")).unwrap();
        let repo = Self { root };
        repo.git(&["init", "-q", "-b", "trunk"], None);
        repo.git(&["config", "user.name", "Fixture"], None);
        repo.git(&["config", "user.email", "fixture@example.org"], None);
        repo
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn git(&self, args: &[&str], at: Option<&str>) -> String {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(self.repo())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        if let Some(at) = at {
            command
                .env("GIT_AUTHOR_DATE", at)
                .env("GIT_COMMITTER_DATE", at);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, message: &str, at: &str) -> String {
        std::fs::write(self.repo().join("f"), message).unwrap();
        self.git(&["add", "f"], None);
        self.git(&["commit", "-q", "-m", message], Some(at));
        self.git(&["rev-parse", "HEAD"], None)
    }

    fn ledger(&self, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(support::langspan_executable())
            .args(["report", "ledger", "--rev", "trunk"])
            .args(args)
            .arg("--state-dir")
            .arg(self.path("state"))
            .env("HOME", &self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(self.repo())
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn read(&self, path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const WINDOW: [&str; 4] = [
    "--since",
    "2026-12-09T00:00:00Z",
    "--until",
    "2026-12-10T00:00:00Z",
];

#[test]
fn counts_reverts_within_a_week_flakes_and_infra_reruns_apart() {
    let repo = Repo::new();
    let old = repo.commit("feat: old", "2026-12-01T00:00:00Z");
    let recent = repo.commit("feat: recent", "2026-12-08T12:00:00Z");
    let revert_recent = repo.commit(
        &format!("Revert \"feat: recent\"\n\nThis reverts commit {recent}."),
        "2026-12-09T01:00:00Z",
    );
    let revert_old = repo.commit(
        &format!("Revert \"feat: old\"\n\nThis reverts commit {old}."),
        "2026-12-09T02:00:00Z",
    );
    repo.commit("fix: plain", "2026-12-09T03:00:00Z");
    let junit = repo.path("junit/1/junit-linux-2");
    std::fs::create_dir_all(&junit).unwrap();
    std::fs::write(junit.join("junit.xml"), JUNIT).unwrap();
    let runs = repo.path("runs.json");
    std::fs::write(
        &runs,
        json!([{"workflow_runs": [
            {"id": 7, "head_sha": "a".repeat(40), "run_attempt": 2, "conclusion": "success", "created_at": "2026-12-09T04:00:00Z"},
            {"id": 8, "head_sha": "b".repeat(40), "run_attempt": 2, "conclusion": "failure", "created_at": "2026-12-09T04:00:00Z"},
            {"id": 9, "head_sha": "c".repeat(40), "run_attempt": 1, "conclusion": "success", "created_at": "2026-12-09T04:00:00Z"},
            {"id": 6, "head_sha": "d".repeat(40), "run_attempt": 3, "conclusion": "success", "created_at": "2026-12-07T04:00:00Z"},
        ]}])
        .to_string(),
    )
    .unwrap();
    let issues = repo.path("issues.json");
    std::fs::write(
        &issues,
        json!([
            {"number": 1391, "state": "CLOSED", "createdAt": "2026-12-09T05:00:00Z"},
            {"number": 1300, "state": "CLOSED", "createdAt": "2026-12-01T05:00:00Z"},
        ])
        .to_string(),
    )
    .unwrap();
    let out = repo.path("ledger.json");
    let mut args = WINDOW.to_vec();
    let (junit_dir, runs_s, issues_s, out_s) = (
        repo.path("junit"),
        runs.to_str().unwrap().to_owned(),
        issues.to_str().unwrap().to_owned(),
        out.to_str().unwrap().to_owned(),
    );
    let junit_s = junit_dir.to_str().unwrap().to_owned();
    args.extend([
        "--junit", &junit_s, "--runs", &runs_s, "--issues", &issues_s, "--out", &out_s,
    ]);
    let (status, markdown, err) = repo.ledger(&args);
    assert_eq!(status, 0, "{err}");
    let data = repo.read(&out);
    assert_eq!(data["landed"], json!(3));
    assert_eq!(
        data["reverts"],
        json!([
            {"commit": revert_old, "reverted": old, "within_7d": false},
            {"commit": revert_recent, "reverted": recent, "within_7d": true},
        ])
    );
    assert_eq!(data["reverts_within_7d"], json!(1));
    assert_eq!(data["revert_rate"], json!(0.3333));
    assert_eq!(data["junit_reports"], json!(1));
    assert_eq!(
        data["flaky"],
        json!([{"report": "1/junit-linux-2/junit.xml", "test": "langspan::store retried"}])
    );
    assert_eq!(
        data["infra_reruns"],
        json!([{"run": 7, "sha": "a".repeat(40), "passed_on_attempt": 2}])
    );
    assert_eq!(
        data["main_red"],
        json!([{"number": 1391, "state": "CLOSED"}])
    );
    assert_eq!(data["trunk_red"], json!([]));
    assert_eq!(data["since"], json!("2026-12-09T00:00:00+00:00"));
    assert_eq!(data["until"], json!("2026-12-10T00:00:00+00:00"));
    assert!(
        markdown.contains("| 3 | 1 | 33.33% | 0 | 1 | 1 | 1 | 1 | 0 |"),
        "{markdown}"
    );
    assert!(
        markdown.contains(&format!(
            "- revert `{}` of `{}` (landed over 7 days earlier, or unknown)",
            &revert_old[..10],
            &old[..10]
        )),
        "{markdown}"
    );
    assert!(
        markdown.contains("- flaky: `langspan::store retried` (1/junit-linux-2/junit.xml)"),
        "{markdown}"
    );
    assert!(
        markdown.contains("- infra: run 7 passed on attempt 2"),
        "{markdown}"
    );
}

#[test]
fn counts_owner_fix_ups_by_their_trailer_within_a_week_of_the_landing() {
    let repo = Repo::new();
    let old = repo.commit("feat: old", "2026-12-01T00:00:00Z");
    let recent = repo.commit("feat: recent", "2026-12-08T12:00:00Z");
    repo.commit(
        &format!("fix: recent's edge\n\nFixes-landed: {recent}"),
        "2026-12-09T01:00:00Z",
    );
    repo.commit(
        &format!("fix: old's edge\n\nFixes-landed: {}", &old[..12]),
        "2026-12-09T02:00:00Z",
    );
    repo.commit(
        &format!("docs: mention it\n\nSee Fixes-landed: {recent} in prose"),
        "2026-12-09T03:00:00Z",
    );
    let out = repo.path("ledger.json");
    let mut args = WINDOW.to_vec();
    args.extend(["--out", out.to_str().unwrap()]);
    let (status, _, err) = repo.ledger(&args);
    assert_eq!(status, 0, "{err}");
    let data = repo.read(&out);
    let fixed: Vec<(Value, Value)> = data["fixups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["fixed"].clone(), row["within_7d"].clone()))
        .collect();
    assert_eq!(
        fixed,
        [
            (json!(&old[..12]), json!(false)),
            (json!(recent), json!(true))
        ]
    );
    assert_eq!(
        (
            &data["fixups_within_7d"],
            &data["reverts_within_7d"],
            &data["revert_rate"]
        ),
        (&json!(1), &json!(0), &json!(0.0))
    );
}

#[test]
fn an_empty_window_has_no_rate_and_an_unreadable_input_fails() {
    let repo = Repo::new();
    repo.commit("feat: before", "2026-12-01T00:00:00Z");
    let out = repo.path("ledger.json");
    let mut args = WINDOW.to_vec();
    args.extend(["--out", out.to_str().unwrap()]);
    let (status, markdown, err) = repo.ledger(&args);
    assert_eq!(status, 0, "{err}");
    let data = repo.read(&out);
    assert_eq!(
        (&data["landed"], &data["revert_rate"], &data["flaky"]),
        (&json!(0), &Value::Null, &json!([]))
    );
    assert!(markdown.contains("| 0 | 0 | n/a |"), "{markdown}");
    let missing = repo.path("missing.json");
    let (status, out, err) = repo.ledger(&[
        "--since",
        "2026-12-09T00:00:00Z",
        "--runs",
        missing.to_str().unwrap(),
    ]);
    assert_eq!((status, out.as_str()), (1, ""), "{err}");
    assert!(err.contains("cannot read the inputs"), "{err}");
    let broken = repo.path("broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("junit.xml"), "<testsuites><testcase>").unwrap();
    let (status, _, err) = repo.ledger(&[
        "--since",
        "2026-12-09T00:00:00Z",
        "--junit",
        broken.to_str().unwrap(),
    ]);
    assert_eq!(status, 1, "{err}");
    assert!(err.contains("is never closed"), "{err}");
}
