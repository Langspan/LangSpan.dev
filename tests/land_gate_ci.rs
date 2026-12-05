use serde_json::{Value, json};
use std::{fs, process::Command};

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
fn the_declared_tier1_subset_fits_the_wall_clock_budget() {
    let config: Value =
        serde_json::from_str(&fs::read_to_string(".langspan/land.json").unwrap()).unwrap();
    assert_eq!(
        config["gate"],
        json!(["sh", "scripts/land-gate.sh", "tier1"])
    );
    assert_eq!(config["timeout_s"], 60);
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
    assert_eq!(commands.len(), 8);
    assert!(commands[3].starts_with("actionlint -shellcheck= "));
    for (index, expected) in [
        (0, "python3 -I -B scripts/gen-docs.py --check --root ."),
        (1, "python3 -I -B scripts/knowledge-check.py --check"),
        (2, "python3 -I -B scripts/fixed-sleeps.py tests"),
        (4, "cargo fmt --all --check"),
        (5, "python3 -I -B scripts/ratchets.py --check ."),
        (6, "python3 -I -B scripts/content-check.py --committed ."),
        (7, "python3 -I -B scripts/model-refs.py"),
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
    for path in ["README.md", "docs/roadmap.md", "scripts/check.sh"] {
        let plan = gate_plan(&[path]);
        assert!(plan[2][1].as_array().unwrap().is_empty());
        let checks = plan[2][0].as_array().unwrap();
        assert_eq!(checks.len(), 5);
        assert!(checks.iter().all(|step| step[1][0] == "python3"));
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
