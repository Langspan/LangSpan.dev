use serde_json::{Value, json};
use std::{fs, process::Command};

#[cfg(unix)]
mod support;

#[cfg(unix)]
#[test]
fn tier1_rejects_a_crate_only_rename_that_breaks_a_model_reference() {
    let root = support::scratch_path("tier1-crate-model");
    let source = "crates/langspan-core/src/lib.rs";
    let model = root.join("docs/evidence/models/conflicting-edits");
    fs::create_dir_all(&model).unwrap();
    fs::create_dir_all(root.join("crates/langspan-core/src")).unwrap();
    fs::create_dir(root.join("scripts")).unwrap();
    for name in ["land-tier1.py", "model-refs.py"] {
        let path = format!("scripts/{name}");
        fs::copy(&path, root.join(&path)).unwrap();
    }
    for check in [
        "gen-docs",
        "knowledge-check",
        "fixed-sleeps",
        "ratchets",
        "content-check",
        "skill-size",
    ] {
        fs::write(root.join(format!("scripts/{check}.py")), "").unwrap();
    }
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = ['crates/langspan-core']\nresolver = '3'\n",
    )
    .unwrap();
    fs::write(
        root.join("crates/langspan-core/Cargo.toml"),
        "[package]\nname = 'tier1-model-fixture'\nversion = '0.1.0'\nedition = '2024'\n",
    )
    .unwrap();
    fs::write(root.join(source), "pub fn grant() {}\n").unwrap();
    fs::write(model.join("README.md"), format!("`{source}::grant`")).unwrap();
    assert!(
        Command::new("cargo")
            .arg("generate-lockfile")
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    support::git(&root, &["init", "-q"]);
    support::git(&root, &["add", "."]);
    support::git(&root, &["commit", "-qm", "valid model reference"]);
    fs::write(root.join(source), "pub fn renamed() {}\n").unwrap();
    support::git(&root, &["commit", "-qam", "rename core transition"]);
    let output = Command::new("python3")
        .args(["-I", "-B", "scripts/land-tier1.py"])
        .env("LANGSPAN_GATE_BASE", "HEAD^")
        .current_dir(&root)
        .output()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(
        !output.status.success(),
        "tier1 accepted the stale reference"
    );
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains(&format!("{source} no longer declares grant")),
        "{error}"
    );
}

fn gate_plan(paths: &[&str]) -> Value {
    let output = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            r#"
import json, runpy, sys
gate = runpy.run_path("scripts/land-tier1.py")
print(json.dumps([gate["DISCOVERY"], gate["TOTAL"], gate["plan"](sys.argv[1:])]))
"#,
        ])
        .args(paths)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
#[cfg(unix)]
fn both_lanes_print_a_utc_start_time_before_the_command() {
    let tier_one = Command::new("python3")
        .args(["-I", "-B", "-c", "import runpy; runpy.run_path('scripts/land-tier1.py')['run_lane']([(2, ['echo', 'ran'])])"])
        .output()
        .unwrap();
    assert!(tier_one.status.success(), "{tier_one:?}");
    let root = support::scratch_path("gate-start");
    fs::create_dir_all(&root).unwrap();
    fs::copy("scripts/land-gate.sh", root.join("land-gate.sh")).unwrap();
    fs::write(
        root.join("content-check.py"),
        "print('ran')\nraise SystemExit(3)\n",
    )
    .unwrap();
    let full = Command::new("sh")
        .arg("land-gate.sh")
        .current_dir(&root)
        .env_remove("LANGSPAN_GATE_ONLY")
        .env_remove("LANGSPAN_GATE_FAILURES")
        .output()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(full.status.code(), Some(3), "{full:?}");
    assert!(String::from_utf8_lossy(&full.stdout).ends_with("content check failed (exit 3)\n"));
    for output in [tier_one, full] {
        let log = String::from_utf8(output.stdout).unwrap();
        let start = log.lines().next().unwrap();
        assert!(start.starts_with("land-gate: "), "{log}");
        let stamp = start
            .split_whitespace()
            .find(|s| s.ends_with('Z'))
            .unwrap_or_else(|| panic!("{log}"));
        assert_eq!(stamp.len(), 20, "{log}");
        assert_eq!(log.lines().nth(1), Some("ran"));
    }
}

#[test]
#[cfg(unix)]
fn frozen_decisions_resolves_the_gate_target_before_switching_worktrees() {
    use std::os::unix::fs::PermissionsExt;
    let root = support::scratch_path("oracle-target");
    let tests = root.join("crates/langspan-core/tests");
    fs::create_dir_all(tests.join("golden/decisions")).unwrap();
    fs::write(tests.join("decision_golden.rs"), "").unwrap();
    fs::write(tests.join("golden/decisions/vector"), "").unwrap();
    support::git(&root, &["init", "-q"]);
    support::git(&root, &["add", "."]);
    support::git(&root, &["commit", "-qm", "frozen vectors"]);
    let probe = root.join("cargo");
    fs::write(
        &probe,
        "#!/bin/sh\nprintf '%s\\n' \"$CARGO_TARGET_DIR\" >> \"$PROBE\"\nexit 23\n",
    )
    .unwrap();
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o755)).unwrap();
    let script = fs::canonicalize("scripts/frozen-decision-oracle.sh").unwrap();
    let path = format!("{}:{}", root.display(), std::env::var("PATH").unwrap());
    for _ in 0..2 {
        let result = Command::new("bash")
            .arg(&script)
            .args(["HEAD", "HEAD"])
            .current_dir(&root)
            .env("PATH", &path)
            .env("LANGSPAN_GATE_TARGET_DIR", "build")
            .env("CARGO_TARGET_DIR", "wrong")
            .env("PROBE", root.join("targets"))
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(23), "{result:?}");
    }
    let observed = fs::read_to_string(root.join("targets")).unwrap();
    let expected = root.canonicalize().unwrap().join("build");
    fs::remove_dir_all(root).unwrap();
    assert_eq!(observed, format!("{}\n", expected.display()).repeat(2));
}

#[test]
fn the_declared_tier1_subset_fits_the_wall_clock_budget() {
    let config: Value =
        serde_json::from_str(&fs::read_to_string(".langspan/land.json").unwrap()).unwrap();
    assert_eq!(
        config["gate"],
        json!(["sh", "scripts/land-gate.sh", "tier1"])
    );
    assert_eq!(config["timeout_s"], 60);
    assert_eq!(config["quarantine"], ".langspan/quarantine.json");
    let gate = fs::read_to_string("scripts/land-gate.sh").unwrap();
    assert!(gate.contains("tier1) exec python3 -I -B \"$policy_scripts/land-tier1.py\" ;;"));
    let plan = gate_plan(&["src/lib.rs", ".github/workflows/check.yml"]);
    let lanes = plan[2].as_array().unwrap();
    assert_eq!(lanes.len(), 2);
    assert_eq!(lanes[1].as_array().unwrap().len(), 1);
    for lane in lanes {
        let mut total = plan[0].as_u64().unwrap();
        for step in lane.as_array().unwrap() {
            let seconds = step[0].as_u64().unwrap();
            assert!(seconds > 0);
            total += seconds;
        }
        assert!(total <= plan[1].as_u64().unwrap());
    }
    assert!(plan[1].as_u64().unwrap() <= 60);
    let commands: Vec<_> = lanes[0]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| {
            let args = step[1].as_array().unwrap();
            args.iter()
                .map(|arg| arg.as_str().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    assert_eq!(commands.len(), 9);
    assert!(commands[3].starts_with("actionlint -shellcheck= "));
    for (index, expected) in [
        (0, "python3 -I -B scripts/gen-docs.py --check --root ."),
        (1, "python3 -I -B scripts/knowledge-check.py --check"),
        (2, "python3 -I -B scripts/fixed-sleeps.py tests"),
        (4, "cargo fmt --all --check"),
        (5, "python3 -I -B scripts/ratchets.py --check ."),
        (6, "python3 -I -B scripts/content-check.py --committed ."),
        (7, "python3 -I -B scripts/model-refs.py"),
        (8, "python3 -I -B scripts/skill-size.py"),
    ] {
        assert_eq!(commands[index], expected);
    }
    assert_eq!(
        lanes[1][0][1],
        json!(["cargo", "check", "--locked", "-p", "langspan"])
    );
}

#[test]
fn docs_and_scripts_skip_cargo_and_rust_selects_its_packages() {
    for paths in [
        &[][..],
        &["README.md"],
        &["docs/roadmap.md"],
        &["scripts/check.sh"],
        &["scripts/model-refs.py"],
        &["src/task_skills/land.md"],
    ] {
        let plan = gate_plan(paths);
        assert!(plan[2][1].as_array().unwrap().is_empty());
        let checks = plan[2][0].as_array().unwrap();
        assert_eq!(checks.len(), 7);
        assert!(checks.iter().all(|step| step[1][0] == "python3"));
        assert!(
            checks
                .iter()
                .any(|step| step[1] == json!(["python3", "-I", "-B", "scripts/model-refs.py"]))
        );
        assert!(
            checks
                .iter()
                .any(|step| step[1] == json!(["python3", "-I", "-B", "scripts/skill-size.py"]))
        );
    }
    let model = gate_plan(&["docs/evidence/models/fixture/README.md"]);
    assert!(model[2][1].as_array().unwrap().is_empty());
    assert!(
        model[2][0]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step[1] == json!(["python3", "-I", "-B", "scripts/model-refs.py"]))
    );
    let plan = gate_plan(&["crates/langspan-core/src/lib.rs", "src/lib.rs"]);
    assert_eq!(
        plan[2][1][0][1],
        json!([
            "cargo",
            "check",
            "--locked",
            "-p",
            "langspan",
            "-p",
            "langspan-core"
        ])
    );
    assert_eq!(
        gate_plan(&["Cargo.lock"])[2][1][0][1],
        json!(["cargo", "check", "--locked", "--workspace"])
    );
}

#[test]
fn every_trunk_push_runs_the_linux_full_lane_and_reports_a_failure() {
    let ci = fs::read_to_string(".github/workflows/check.yml").unwrap();
    assert!(ci.contains("\n  push:\n    branches: [main, trunk]\n"));
    let linux_tests = ci
        .split("\n  linux-tests:\n")
        .nth(1)
        .unwrap()
        .split("\n  linux-result:\n")
        .next()
        .unwrap();
    for required in [
        "needs.linux.outputs.code == 'true' && !(github.event_name == 'pull_request'",
        "shard: [1, 2, 3, 4, 5, 6]",
        "LANGSPAN_CHECK_LANE: shard",
        "LANGSPAN_TEST_PARTITION: time:${{ matrix.shard }}/${{ strategy.job-total }}",
        "run: sh scripts/check.sh",
    ] {
        assert!(linux_tests.contains(required), "{required}");
    }
    let red = ci
        .split("\n  trunk-red:\n")
        .nth(1)
        .unwrap()
        .split("\n  workflows:")
        .next()
        .unwrap();
    for required in [
        "needs: [linux-result, trunk-decisions, trunk-typescript, workflows]",
        "github.event_name == 'push' && github.ref == 'refs/heads/trunk' && contains(needs.*.result, 'failure')",
        "needs.linux-result.outputs.failed",
        "issues: write",
        "group: trunk-red\n      queue: max",
        "gh issue list --state open --label trunk-red",
        "gh issue create",
        "gh issue comment",
    ] {
        assert!(red.contains(required), "{required}");
    }
    assert!(!red.contains("actions/checkout"));
    assert!(!red.contains("contents: write"));
}

#[test]
fn proposed_queue_requires_the_hold_workflow_on_the_checked_group() {
    let ruleset: serde_json::Value =
        serde_json::from_str(include_str!("../.github/main-merge-queue.proposed.json")).unwrap();
    let rules = ruleset["rules"].as_array().unwrap();
    let params = |name| &rules.iter().find(|rule| rule["type"] == name).unwrap()["parameters"];
    let checks = params("required_status_checks")["required_status_checks"]
        .as_array()
        .unwrap();
    for required in ["Linux", "Workflows", "Content"] {
        assert!(checks.iter().any(|check| check["context"] == required));
    }
    assert!(checks.contains(&serde_json::json!({"context":"Trunk hold","integration_id":15368})));
    assert_eq!(params("merge_queue")["merge_method"], "MERGE");
    assert_eq!(params("merge_queue")["grouping_strategy"], "ALLGREEN");
    assert_eq!(ruleset["bypass_actors"], serde_json::json!([]));
    let ci = include_str!("../.github/workflows/check.yml");
    let hold = ci
        .split_once("\n  trunk-hold:\n")
        .unwrap()
        .1
        .split_once("\n  trunk-red:")
        .unwrap()
        .0;
    for required in [
        "name: Trunk hold",
        "if: always() && (github.event_name == 'merge_group'",
        "github.event.merge_group.base_sha",
        "python3 -I -B scripts/trunk-hold.py",
    ] {
        assert!(hold.contains(required), "{required}");
    }
    let watcher = include_str!("../.github/workflows/trunk-hold-watch.yml");
    for required in [
        "workflow_run:",
        "branches: [trunk]",
        "schedule:",
        "github.event.repository.default_branch",
        "scripts/watch-merge-queue.py",
    ] {
        assert!(watcher.contains(required), "{required}");
    }
}
