use super::support;
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command, process::Output};

struct Gate {
    root: PathBuf,
}

impl Gate {
    fn new(remote: &str) -> Self {
        let root = support::scratch_dir("ls-tier1-red");
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        for name in ["land-gate.sh", "land-tier1.py"] {
            fs::copy(format!("scripts/{name}"), root.join("scripts").join(name)).unwrap();
        }
        for check in [
            "gen-docs",
            "doc-read-set",
            "knowledge-check",
            "fixed-sleeps",
            "ratchets",
            "content-check",
            "model-refs",
            "skill-size",
        ] {
            fs::write(root.join(format!("scripts/{check}.py")), "").unwrap();
        }
        support::write_prewarmed_executable(
            root.join("bin/gh"),
            r#"#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_GH_LOG"
if [ -n "${FAKE_GH_ERROR:-}" ]; then echo "$FAKE_GH_ERROR" >&2; exit 4; fi
case "$*" in
  *macos-postmerge*)
    if [ -n "${FAKE_MAC_ERROR:-}" ]; then echo "$FAKE_MAC_ERROR" >&2; exit 1; fi
    printf '%s\n' "${FAKE_MAC_RUNS:-[]}"
    exit 0 ;;
  "api repos/"*"/actions/runs/"*"/artifacts"*)
    id=${2%/artifacts}; id=${id##*/}
    if [ -f "$FAKE_MAC_ARTIFACTS_DIR/$id.json" ]; then cat "$FAKE_MAC_ARTIFACTS_DIR/$id.json"; exit 0; fi
    printf '%s\n' "${FAKE_MAC_ARTIFACTS:-{\"artifacts\":[]\}}"
    exit 0 ;;
esac
if [ "$1 $2" = "run list" ]; then
  if [ -n "${FAKE_RUNS_ERROR:-}" ]; then echo "$FAKE_RUNS_ERROR" >&2; exit 1; fi
  printf '%s\n' "$FAKE_RUNS"
  exit 0
fi
printf '%s\n' "$FAKE_ISSUES"
"#,
        );
        support::write_prewarmed_executable(
            root.join("bin/git"),
            r#"#!/bin/sh
if [ -n "${FAKE_GIT_OLD:-}" ] && [ "$1" = version ]; then echo "git version 2.39.5"; exit 0; fi
exec /usr/bin/git "$@"
"#,
        );
        fs::write(root.join("docs/a.md"), "a\n").unwrap();
        support::git(&root, &["init", "-q"]);
        support::git(&root, &["remote", "add", "origin", remote]);
        support::git(&root, &["add", "."]);
        support::git(&root, &["commit", "-qm", "base"]);
        Gate { root }
    }

    fn commit(&self, message: &str) {
        let doc = self.root.join("docs/a.md");
        let mut text = fs::read_to_string(&doc).unwrap();
        text.push_str("more\n");
        fs::write(doc, text).unwrap();
        support::git(&self.root, &["commit", "-qam", message]);
    }

    fn run(&self, base: &str, issues: Value, gh_error: Option<&str>) -> (Output, Vec<String>) {
        self.run_with(base, issues, gh_error, &[])
    }

    fn write(&self, path: &str, text: &str, message: &str) -> String {
        fs::write(self.root.join(path), text).unwrap();
        support::git(&self.root, &["add", path]);
        support::git(&self.root, &["commit", "-qm", message]);
        self.head()
    }

    fn head(&self) -> String {
        support::git(&self.root, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }

    fn run_with(
        &self,
        base: &str,
        issues: Value,
        gh_error: Option<&str>,
        env: &[(&str, String)],
    ) -> (Output, Vec<String>) {
        let log = self.root.join("gh.log");
        let _ = fs::remove_file(&log);
        let output = Command::new("sh")
            .args(["scripts/land-gate.sh", "tier1"])
            .current_dir(&self.root)
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LANGSPAN_GATE_BASE", base)
            .env("FAKE_GH_LOG", &log)
            .env(
                "FAKE_MAC_ARTIFACTS_DIR",
                self.root.join(".git/fake-artifacts"),
            )
            .env("FAKE_ISSUES", issues.to_string())
            .env("FAKE_GH_ERROR", gh_error.unwrap_or(""))
            .envs(env.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        let calls = fs::read_to_string(&log).unwrap_or_default();
        (output, calls.lines().map(str::to_owned).collect())
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn report(red: &str, reporter: &str) -> String {
    format!(
        "The {reporter} checks ended with failure on main at [`{}`](https://github.com/acme/widgets/commit/{red}).\n\nRun: https://github.com/acme/widgets/actions/runs/1\n\n### Failed tests\n\n- `failed test`",
        &red[..7]
    )
}

fn red(number: u64) -> Value {
    json!([{
        "number": number,
        "title": "main-red: Linux checks failing on main",
        "url": format!("https://github.com/acme/widgets/issues/{number}"),
    }])
}

#[test]
fn tier1_asks_the_landing_repository_for_open_main_red_issues_and_passes_with_none() {
    let gate = Gate::new("https://github.com/acme/widgets.git");
    gate.commit("docs: more");
    let (output, calls) = gate.run("HEAD^", json!([]), None);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].starts_with("issue list -R acme/widgets --state open --label main-red "),
        "{calls:?}"
    );
}

#[test]
fn tier1_refuses_a_landing_while_a_main_red_issue_is_open() {
    let gate = Gate::new("git@github.com:acme/widgets.git");
    gate.commit("docs: more");
    let (output, _) = gate.run("HEAD^", red(7), None);
    assert!(!output.status.success(), "{output:?}");
    let error = stderr(&output);
    assert!(error.contains("main is red"), "{error}");
    assert!(error.contains("#7"), "{error}");
    assert!(
        error.contains("https://github.com/acme/widgets/issues/7"),
        "{error}"
    );
    assert!(error.contains("Fixes-main-red: #7"), "{error}");
    assert!(error.contains("only a revert"), "{error}");
    assert!(error.contains("owner's explicit approval"), "{error}");
    assert!(error.contains("docs: more"), "{error}");
}

struct Red {
    gate: Gate,
    old: String,
    green: String,
    broke: String,
    tip: String,
    runs: Value,
    issues: Value,
    mac: Value,
    artifacts: Value,
    env: Vec<(&'static str, String)>,
}

impl Red {
    fn new() -> Self {
        let gate = Gate::new("https://github.com/acme/widgets");
        let old = gate.write("docs/old.md", "old\n", "docs: old");
        let green = gate.write("docs/green.md", "green\n", "docs: green");
        let broke = gate.write("docs/a.md", "broken\n", "docs: break a");
        let tip = gate.head();
        let runs = json!([
            {"headSha": broke, "status": "completed", "conclusion": "failure"},
            {"headSha": green, "status": "completed", "conclusion": "success"},
            {"headSha": old, "status": "completed", "conclusion": "success"},
        ]);
        Red {
            gate,
            old,
            green,
            broke,
            tip,
            runs,
            issues: red(7),
            mac: json!([]),
            artifacts: json!({"artifacts": []}),
            env: Vec::new(),
        }
    }

    fn reset(&self) {
        support::git(&self.gate.root, &["reset", "-q", "--hard", &self.tip]);
    }

    fn revert_message(sha: &str) -> String {
        format!("Revert a commit\n\nThis reverts commit {sha}.\n\nFixes-main-red: #7")
    }

    fn land(&self) -> (Output, Vec<String>) {
        self.gate.run_with(
            &self.tip,
            self.issues.clone(),
            None,
            &[
                &[
                    ("FAKE_RUNS", self.runs.to_string()),
                    ("FAKE_MAC_RUNS", self.mac.to_string()),
                    ("FAKE_MAC_ARTIFACTS", self.artifacts.to_string()),
                ][..],
                &self.env,
            ]
            .concat(),
        )
    }

    fn reported(&mut self, red: &str, reporter: &str) {
        self.issues[0]["author"] = json!({"is_bot": true, "login": "app/github-actions"});
        self.issues[0]["body"] = json!(report(red, reporter));
        self.issues[0]["comments"] = json!([]);
    }

    fn comment(&mut self, login: &str, red: &str, reporter: &str) {
        let comments = self.issues[0]["comments"].as_array_mut().unwrap();
        comments.push(json!({"author": {"login": login}, "body": report(red, reporter)}));
    }

    fn revert(&self, target: &str, message: &str) -> String {
        let root = &self.gate.root;
        support::git(root, &["revert", "--no-commit", target]);
        support::git(root, &["commit", "-qm", message]);
        self.gate.head()
    }

    fn macos_only_red(&mut self) {
        let run = |sha: &str, conclusion: &str| json!({"headSha": sha, "status": "completed", "conclusion": conclusion});
        self.runs = json!([
            run(&self.broke, "success"),
            run(&self.green, "success"),
            run(&self.old, "success")
        ]);
        let main_merge = "4152202457aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        self.mac = json!([
            {"databaseId": 102, "headSha": main_merge, "status": "completed", "conclusion": "failure"},
            {"databaseId": 101, "headSha": main_merge, "status": "completed", "conclusion": "success"},
        ]);
        self.artifacts = json!({"artifacts": [
            {"name": "junit-macos-1", "workflow_run": {"id": 101, "head_sha": main_merge}},
            {"name": format!("macos-postmerge-{}", self.green), "workflow_run": {"id": 101, "head_sha": main_merge}},
        ]});
        let broke = self.broke.clone();
        self.reported(&broke, "macOS");
    }

    fn mac_lookback(&mut self, without: u64, tested: bool) {
        self.macos_only_red();
        let main_merge = "4152202457aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let dir = self.gate.root.join(".git/fake-artifacts");
        fs::create_dir_all(&dir).unwrap();
        let mut mac = vec![
            json!({"databaseId": 300, "headSha": main_merge, "status": "completed", "conclusion": "failure"}),
        ];
        for id in (201..=200 + without).rev() {
            mac.push(json!({"databaseId": id, "headSha": main_merge, "status": "completed", "conclusion": "success"}));
        }
        mac.push(json!({"databaseId": 200, "headSha": main_merge, "status": "completed", "conclusion": "success"}));
        self.mac = json!(mac);
        self.artifacts = json!({"artifacts": [{"name": "junit-macos-1"}, {"name": "tests-macos"}]});
        if tested {
            let artifacts = json!({"artifacts": [
                {"name": "junit-macos-1"},
                {"name": format!("macos-postmerge-{}", self.green)},
            ]});
            fs::write(dir.join("200.json"), artifacts.to_string()).unwrap();
        }
    }

    fn refused(&self, why: &str) {
        let (output, _) = self.land();
        assert!(!output.status.success(), "{why}: {output:?}");
        let error = stderr(&output);
        assert!(
            error.contains("owner's explicit approval"),
            "{why}: {error}"
        );
        assert!(error.contains(why), "{why}: {error}");
        self.reset();
    }
}

#[test]
fn tier1_lets_a_trailered_revert_of_a_commit_after_the_last_green_run_land_while_main_is_red() {
    let fx = Red::new();
    let root = &fx.gate.root;
    support::git(root, &["revert", "--no-commit", &fx.broke]);
    support::git(root, &["commit", "-qm", &Red::revert_message(&fx.broke)]);
    let revert = fx.gate.head();
    let (output, calls) = fx.land();
    assert!(output.status.success(), "{output:?}");
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(
        log.contains(&format!(
            "land-gate: MAIN-RED REPAIR: {} reverts {} for #7",
            &revert[..12],
            &fx.broke[..12]
        )),
        "{log}"
    );
    assert!(
        calls
            .iter()
            .any(|call| call.starts_with("run list -R acme/widgets --branch main ")),
        "{calls:?}"
    );
}

#[test]
fn tier1_still_takes_the_fixes_trunk_red_trailer_on_an_exact_revert() {
    let fx = Red::new();
    let root = &fx.gate.root;
    support::git(root, &["revert", "--no-commit", &fx.broke]);
    let message = Red::revert_message(&fx.broke).replace("Fixes-main-red", "Fixes-trunk-red");
    support::git(root, &["commit", "-qm", &message]);
    let (output, _) = fx.land();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("land-gate: MAIN-RED REPAIR: "),
        "{output:?}"
    );
}

#[test]
fn tier1_refuses_a_main_red_repair_that_is_not_a_real_revert_of_a_commit_since_green() {
    let fx = Red::new();
    let root = &fx.gate.root;

    fx.gate.write(
        "docs/a.md",
        "fixed by hand\n",
        "fix(docs): repair a\n\nFixes-main-red: #7",
    );
    fx.refused("isn't a git revert");

    fx.gate
        .write("docs/old.md", "older\n", &Red::revert_message(&fx.old));
    fx.refused("before main's last green run");

    support::git(root, &["revert", "--no-commit", &fx.broke]);
    fs::write(root.join("docs/extra.md"), "extra\n").unwrap();
    support::git(root, &["add", "docs/extra.md"]);
    support::git(root, &["commit", "-qm", &Red::revert_message(&fx.broke)]);
    fx.refused("not an exact revert");

    fx.gate.write(
        "docs/a.md",
        "fixed by hand\n",
        &Red::revert_message(&fx.broke),
    );
    fx.refused("not an exact revert");

    support::git(root, &["rm", "-q", "docs/a.md"]);
    support::git(root, &["commit", "-qm", &Red::revert_message(&fx.broke)]);
    fx.refused("not an exact revert");

    fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    fx.gate.write(
        "docs/b.md",
        "rides along\n",
        "docs: ride along\n\nFixes-main-red: #7",
    );
    fx.refused("docs: ride along");

    support::git(root, &["checkout", "-qb", "side", &fx.old]);
    let side = fx.gate.write("docs/a.md", "side\n", "docs: side");
    support::git(root, &["checkout", "-q", "-"]);
    fx.reset();
    fx.gate
        .write("docs/a.md", "a\n", &Red::revert_message(&side));
    fx.refused("not on main");

    let unknown = "0123456789abcdef0123456789abcdef01234567";
    fx.gate
        .write("docs/a.md", "a\n", &Red::revert_message(unknown));
    fx.refused("not on main");

    support::git(root, &["revert", "--no-commit", &fx.broke]);
    support::git(
        root,
        &[
            "commit",
            "-qm",
            &format!("Revert a commit\n\nThis reverts commit {}.", fx.broke),
        ],
    );
    fx.refused("Fixes-main-red");
}

#[test]
fn tier1_refuses_a_main_red_revert_when_it_cannot_read_the_main_runs() {
    let fx = Red::new();
    let root = &fx.gate.root;
    support::git(root, &["revert", "--no-commit", &fx.broke]);
    support::git(root, &["commit", "-qm", &Red::revert_message(&fx.broke)]);
    let (output, _) = fx.gate.run_with(
        &fx.tip,
        red(7),
        None,
        &[("FAKE_RUNS_ERROR", "HTTP 502: Bad Gateway".to_owned())],
    );
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr(&output).contains("HTTP 502"), "{}", stderr(&output));

    let (output, _) = fx.gate.run_with(
        &fx.tip,
        red(7),
        None,
        &[(
            "FAKE_RUNS",
            json!([{"headSha": fx.broke, "status": "completed", "conclusion": "failure"}])
                .to_string(),
        )],
    );
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr(&output).contains("green"), "{}", stderr(&output));
}

#[test]
fn tier1_refuses_a_landing_when_it_cannot_ask_github() {
    let gate = Gate::new("https://github.com/acme/widgets.git");
    gate.commit("docs: more");
    let (output, _) = gate.run(
        "HEAD^",
        json!([]),
        Some("To get started with GitHub CLI, please run:  gh auth login"),
    );
    assert!(!output.status.success(), "{output:?}");
    let error = stderr(&output);
    assert!(error.contains("gh auth login"), "{error}");
    assert!(error.contains("gh auth status"), "{error}");

    let (output, _) = gate.run("HEAD^", json!({"not": "a list"}), None);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr(&output).contains("main-red"), "{}", stderr(&output));
}

#[test]
fn tier1_refuses_a_landing_whose_remote_is_not_on_github() {
    let gate = Gate::new("/srv/git/widgets.git");
    gate.commit("docs: more");
    let (output, calls) = gate.run("HEAD^", json!([]), None);
    assert!(!output.status.success(), "{output:?}");
    assert!(calls.is_empty(), "{calls:?}");
    let error = stderr(&output);
    assert!(error.contains("/srv/git/widgets.git"), "{error}");
    assert!(error.contains("GitHub"), "{error}");
}

#[test]
fn tier1_refuses_at_once_while_main_is_red_without_waiting_for_the_slow_lanes() {
    let gate = Gate::new("https://github.com/acme/widgets.git");
    fs::write(
        gate.root.join("scripts/content-check.py"),
        "import threading\nthreading.Event().wait(40)\n",
    )
    .unwrap();
    support::git(&gate.root, &["commit", "-qam", "slow content check"]);
    gate.commit("docs: more");
    let started = std::time::Instant::now();
    let (output, _) = gate.run("HEAD^", red(7), None);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        stderr(&output).contains("main is red"),
        "{}",
        stderr(&output)
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn tier1_refuses_a_revert_whose_trailer_names_an_issue_that_is_not_open() {
    let mut fx = Red::new();
    fx.issues = red(8);
    fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    let (output, _) = fx.land();
    assert!(!output.status.success(), "{output:?}");
    let error = stderr(&output);
    assert!(error.contains("#8"), "{error}");
    assert!(
        error.contains("no `Fixes-main-red` line for an open"),
        "{error}"
    );
}

#[test]
fn tier1_refuses_a_revert_conflict_resolved_by_hand() {
    let mut fx = Red::new();
    fx.gate
        .write("docs/a.md", "broken and edited\n", "docs: edit a again");
    fx.tip = fx.gate.head();
    fx.gate
        .write("docs/a.md", "a\n", &Red::revert_message(&fx.broke));
    fx.refused("not an exact revert");
}

#[test]
fn tier1_reads_the_red_commit_from_the_issue_when_only_macos_failed() {
    let mut fx = Red::new();
    fx.macos_only_red();
    let revert = fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    let (output, calls) = fx.land();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(&format!(
            "MAIN-RED REPAIR: {} reverts {} for #7",
            &revert[..12],
            &fx.broke[..12]
        )),
        "{output:?}"
    );
    assert!(
        calls
            .iter()
            .any(|call| call.contains("--workflow macos-postmerge.yml")),
        "{calls:?}"
    );
    fx.reset();

    fx.revert(&fx.old, &Red::revert_message(&fx.old));
    fx.refused("before");

    fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    fx.env = vec![("FAKE_MAC_ERROR", "HTTP 502".to_owned())];
    let (output, _) = fx.land();
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr(&output).contains("HTTP 502"), "{}", stderr(&output));
}

#[test]
fn tier1_lets_a_revert_of_the_linux_red_commit_the_bot_reported_land() {
    let mut fx = Red::new();
    let broke = fx.broke.clone();
    fx.reported(&broke, "Linux");
    let revert = fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    let (output, _) = fx.land();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(&format!(
            "MAIN-RED REPAIR: {} reverts {}",
            &revert[..12],
            &fx.broke[..12]
        )),
        "{output:?}"
    );
}

#[test]
fn tier1_reads_later_red_commits_only_from_the_bots_comments() {
    let mut fx = Red::new();
    let broke = fx.broke.clone();
    fx.reported(&broke, "Linux");
    let later = fx.gate.write("docs/b.md", "broken too\n", "docs: break b");
    fx.tip = later.clone();
    let mut runs = fx.runs.as_array().unwrap().clone();
    runs.insert(
        0,
        json!({"headSha": later, "status": "completed", "conclusion": "failure"}),
    );
    fx.runs = Value::Array(runs);

    fx.comment("a-maintainer", &later, "Linux");
    fx.revert(&later, &Red::revert_message(&later));
    fx.refused("isn't at or before a red commit the bot reported");

    fx.comment("github-actions", &later, "Linux");
    fx.revert(&later, &Red::revert_message(&later));
    let (output, _) = fx.land();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn tier1_refuses_a_merge_commit_while_main_is_red() {
    let fx = Red::new();
    let root = &fx.gate.root;
    support::git(root, &["checkout", "-qb", "repair"]);
    fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    support::git(root, &["checkout", "-q", "-"]);
    support::git(
        root,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge repair\n\nFixes-main-red: #7",
            "repair",
        ],
    );
    fx.refused("plain revert commits");
}

#[test]
fn tier1_names_the_git_it_needs_to_check_a_revert() {
    let mut fx = Red::new();
    fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    fx.env = vec![("FAKE_GIT_OLD", "1".to_owned())];
    fx.refused("git 2.40+ needed to verify a revert");
}

#[test]
fn tier1_looks_past_successful_macos_runs_that_tested_no_commit() {
    let mut fx = Red::new();
    fx.mac_lookback(6, true);
    let revert = fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    let (output, calls) = fx.land();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(&format!(
            "MAIN-RED REPAIR: {} reverts {} for #7",
            &revert[..12],
            &fx.broke[..12]
        )),
        "{output:?}"
    );
    assert!(
        calls
            .iter()
            .any(|call| call.contains("actions/runs/200/artifacts")),
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|call| call.contains("actions/runs/300/artifacts")),
        "{calls:?}"
    );
}

#[test]
fn tier1_tells_the_owner_to_dispatch_a_macos_run_when_none_tested_a_commit() {
    let mut fx = Red::new();
    fx.mac_lookback(6, false);
    fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    let (output, _) = fx.land();
    assert!(!output.status.success(), "{output:?}");
    let error = stderr(&output);
    assert!(
        error.contains("dispatch macos-postmerge.yml with sha=<a known-green main commit>"),
        "{error}"
    );
    assert!(error.contains("then land again"), "{error}");
}

#[test]
fn tier1_keeps_a_linux_report_linux_when_a_failed_test_names_macos_post_merge() {
    let mut fx = Red::new();
    let broke = fx.broke.clone();
    fx.reported(&broke, "Linux");
    let body = format!(
        "{}\n    macOS post-merge summary parser test",
        fx.issues[0]["body"].as_str().unwrap()
    );
    fx.issues[0]["body"] = json!(body);
    fx.env = vec![("FAKE_MAC_ERROR", "HTTP 502".to_owned())];
    let revert = fx.revert(&fx.broke, &Red::revert_message(&fx.broke));
    let (output, _) = fx.land();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(&format!(
            "MAIN-RED REPAIR: {} reverts {}",
            &revert[..12],
            &fx.broke[..12]
        )),
        "{output:?}"
    );
}
