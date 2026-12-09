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
printf '%s\n' "$FAKE_ISSUES"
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
            .env("FAKE_ISSUES", issues.to_string())
            .env("FAKE_GH_ERROR", gh_error.unwrap_or(""))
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

fn red(number: u64) -> Value {
    json!([{
        "number": number,
        "title": "Trunk postsubmit failed",
        "url": format!("https://github.com/acme/widgets/issues/{number}"),
    }])
}

#[test]
fn tier1_asks_the_landing_repository_for_open_trunk_red_issues_and_passes_with_none() {
    let gate = Gate::new("https://github.com/acme/widgets.git");
    gate.commit("docs: more");
    let (output, calls) = gate.run("HEAD^", json!([]), None);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].starts_with("issue list -R acme/widgets --state open --label trunk-red "),
        "{calls:?}"
    );
}

#[test]
fn tier1_refuses_a_landing_while_a_trunk_red_issue_is_open() {
    let gate = Gate::new("git@github.com:acme/widgets.git");
    gate.commit("docs: more");
    let (output, _) = gate.run("HEAD^", red(7), None);
    assert!(!output.status.success(), "{output:?}");
    let error = stderr(&output);
    assert!(error.contains("trunk is red"), "{error}");
    assert!(error.contains("#7"), "{error}");
    assert!(
        error.contains("https://github.com/acme/widgets/issues/7"),
        "{error}"
    );
    assert!(error.contains("Fixes-trunk-red: #7"), "{error}");
    assert!(error.contains("only a repair of #7 may land"), "{error}");
    assert!(
        error.contains("add the line only to that repair's commits"),
        "{error}"
    );
}

#[test]
fn tier1_lets_only_a_declared_trunk_red_repair_land_while_trunk_is_red() {
    let gate = Gate::new("https://github.com/acme/widgets");
    gate.commit("fix(ci): repair the red postsubmit\n\nFixes-trunk-red: #7");
    let (output, _) = gate.run("HEAD^", red(7), None);
    assert!(output.status.success(), "{output:?}");
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(
        log.contains("land-gate: TRUNK-RED REPAIR: landing while trunk-red #7 is open"),
        "{log}"
    );
    assert!(log.contains("fix(ci): repair the red postsubmit"), "{log}");

    let (output, _) = gate.run("HEAD^", red(8), None);
    assert!(
        !output.status.success(),
        "a repair of #7 landed while #8 was open"
    );
    assert!(stderr(&output).contains("#8"), "{}", stderr(&output));

    gate.commit("docs: unrelated");
    let (output, _) = gate.run("HEAD~2", red(7), None);
    assert!(
        !output.status.success(),
        "an unrelated commit rode along with the repair"
    );
    assert!(
        stderr(&output).contains("docs: unrelated"),
        "{}",
        stderr(&output)
    );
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
    assert!(stderr(&output).contains("trunk-red"), "{}", stderr(&output));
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
fn tier1_refuses_at_once_while_trunk_is_red_without_waiting_for_the_slow_lanes() {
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
        stderr(&output).contains("trunk is red"),
        "{}",
        stderr(&output)
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}
