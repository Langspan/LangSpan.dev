use serde_json::{Value, json};
use std::{fs, process::Command, sync::OnceLock};

#[cfg(unix)]
#[path = "land_gate_ci/contracts.rs"]
mod contracts;

#[cfg(target_os = "macos")]
#[path = "land_gate_ci/doc_reads.rs"]
mod doc_reads;

#[cfg(unix)]
mod support;

#[cfg(unix)]
#[path = "land_gate_ci/main_red.rs"]
mod main_red;

#[cfg(unix)]
fn fake_gate_checks(scripts: &std::path::Path, real: &[&str], first: &str) {
    let policy = scripts.parent().unwrap().canonicalize().unwrap();
    let real: Vec<&str> = ["tier1", "land-target"]
        .iter()
        .chain(real)
        .copied()
        .collect();
    support::write_prewarmed_executable(
        scripts.join("gate-checks.sh"),
        format!(
            "#!/bin/sh\n{first}case \"$1\" in\n  {})\n    LANGSPAN_GATE_CHECKS_POLICY='{}'\n    export LANGSPAN_GATE_CHECKS_POLICY\n    exec '{}' \"$@\" ;;\nesac\nexit 0\n",
            real.join("|"),
            policy.display(),
            support::gate_checks().display()
        ),
    );
}

#[cfg(unix)]
fn shipped_gate(root: &std::path::Path, real: &[&str], first: &str) {
    let scripts = root.join("scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::copy("scripts/land-gate.sh", scripts.join("land-gate.sh")).unwrap();
    fake_gate_checks(&scripts, real, first);
}

#[cfg(unix)]
#[test]
fn tier1_rejects_a_crate_only_rename_that_breaks_a_model_reference() {
    let root = support::scratch_dir("ls-tier1-model");
    let source = "crates/langspan-core/src/lib.rs";
    let model = root.join("docs/evidence/models/conflicting-edits");
    fs::create_dir_all(&model).unwrap();
    fs::create_dir_all(root.join("crates/langspan-core/src")).unwrap();
    shipped_gate(&root, &["model-refs"], "");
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
    let output = Command::new("sh")
        .args(["scripts/land-gate.sh", "tier1"])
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

fn existing_sdk_path_full_xcode_shim_accepts() -> &'static str {
    static SDK: OnceLock<String> = OnceLock::new();
    SDK.get_or_init(|| {
        let found = cfg!(target_os = "macos")
            .then(|| Command::new("xcrun").arg("--show-sdk-path").output().ok())
            .flatten()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
        found.unwrap_or_else(|| "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk".into())
    })
}

#[cfg(unix)]
#[test]
fn the_tier1_gate_gives_cargo_the_sdk_paths_its_caller_gave() {
    let root = support::scratch_dir("ls-tier1-sdk");
    let bin = root.join("bin");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(&bin).unwrap();
    shipped_gate(&root, &[], "");
    support::write_prewarmed_executable(
        bin.join("cargo"),
        r#"#!/bin/sh
if [ "$1" = metadata ]; then
  printf '{"workspace_root":"%s","packages":[{"name":"fixture","manifest_path":"%s/Cargo.toml"}]}\n' "$PWD" "$PWD"
  exit 0
fi
printf '%s|%s|%s|%s\n' "$1" "${SDKROOT-unset}" "${CPATH-unset}" "${LIBRARY_PATH-unset}" >> "$CARGO_ENV_LOG"
"#,
    );
    support::write_prewarmed_executable(bin.join("gh"), "#!/bin/sh\necho '[]'\n");
    fs::write(root.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
    support::git(&root, &["init", "-q"]);
    support::git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widgets.git",
        ],
    );
    support::git(&root, &["add", "."]);
    support::git(&root, &["commit", "-qm", "fixture"]);
    fs::write(root.join("src/lib.rs"), "pub fn b() {}\n").unwrap();
    support::git(&root, &["commit", "-qam", "change rust"]);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let log = root.join("cargo-env.log");
    let sdk = existing_sdk_path_full_xcode_shim_accepts();
    let homebrew = [
        ("SDKROOT", sdk),
        ("CPATH", "/usr/local/include"),
        ("LIBRARY_PATH", "/usr/local/lib"),
    ];
    let exported = format!("{sdk}|/usr/local/include|/usr/local/lib");
    for (given, expected) in [
        (&[][..], "unset|unset|unset"),
        (&[("SDKROOT", "")][..], "|unset|unset"),
        (&homebrew[..], exported.as_str()),
    ] {
        let _ = fs::remove_file(&log);
        let output = Command::new("sh")
            .args(["scripts/land-gate.sh", "tier1"])
            .current_dir(&root)
            .env_clear()
            .env("PATH", &path)
            .env("HOME", &root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LANGSPAN_GATE_BASE", "HEAD^")
            .env("CARGO_ENV_LOG", &log)
            .envs(given.iter().copied())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let seen = fs::read_to_string(&log).unwrap();
        let mut commands: Vec<_> = seen.lines().map(|l| l.split_once('|').unwrap()).collect();
        commands.sort();
        assert_eq!(
            commands,
            [("clippy", expected), ("fmt", expected)],
            "{given:?}"
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
fn policy_root() -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap()
        .display()
        .to_string()
}

#[cfg(unix)]
fn gate_plan(paths: &[&str]) -> Value {
    let output = support::gate_checks_command("tier1")
        .arg("--plan")
        .args(paths)
        .env("LANGSPAN_GATE_CHECKS_POLICY", policy_root())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[cfg(unix)]
fn gate_checks_step(args: &[&str]) -> Value {
    let mut argv = vec![
        "bash".to_owned(),
        format!("{}/scripts/gate-checks.sh", policy_root()),
    ];
    argv.extend(args.iter().map(|arg| (*arg).to_owned()));
    json!(argv)
}

#[test]
#[cfg(unix)]
fn both_lanes_print_a_utc_start_time_before_the_command() {
    let tree = support::scratch_dir("ls-tier1-start");
    shipped_gate(
        &tree,
        &[],
        "if [ \"$1\" = skill-size ]; then echo ran-skill-size; fi\n",
    );
    fs::create_dir_all(tree.join("bin")).unwrap();
    support::write_prewarmed_executable(tree.join("bin/gh"), "#!/bin/sh\necho '[]'\n");
    fs::write(tree.join("a.md"), "a\n").unwrap();
    support::git(&tree, &["init", "-q"]);
    support::git(
        &tree,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widgets.git",
        ],
    );
    support::git(&tree, &["add", "."]);
    support::git(&tree, &["commit", "-qm", "fixture"]);
    let path = format!("{}:/usr/bin:/bin", tree.join("bin").display());
    let tier_one = Command::new("sh")
        .args(["scripts/land-gate.sh", "tier1"])
        .current_dir(&tree)
        .env("PATH", path)
        .env("LANGSPAN_GATE_BASE", "HEAD")
        .output()
        .unwrap();
    fs::remove_dir_all(&tree).unwrap();
    assert!(tier_one.status.success(), "{tier_one:?}");
    let log = String::from_utf8(tier_one.stdout).unwrap();
    let start = log
        .lines()
        .position(|line| {
            line.starts_with("land-gate: ") && line.contains("gate-checks.sh skill-size (limit 2s)")
        })
        .unwrap_or_else(|| panic!("{log}"));
    let ran = log
        .lines()
        .position(|line| line == "ran-skill-size")
        .unwrap_or_else(|| panic!("{log}"));
    assert!(start < ran, "{log}");
    let stamp = log
        .lines()
        .nth(start)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap();
    assert!(stamp.len() == 20 && stamp.ends_with('Z'), "{log}");

    let root = support::scratch_dir("ls-gate-start");
    fs::create_dir_all(&root).unwrap();
    fs::copy("scripts/land-gate.sh", root.join("land-gate.sh")).unwrap();
    support::write_prewarmed_executable(
        root.join("gate-checks.sh"),
        "#!/bin/sh\n[ \"$1 $2\" = 'content --committed' ] || exit 9\necho ran\nexit 3\n",
    );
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
    let log = String::from_utf8(full.stdout).unwrap();
    let start = log.lines().next().unwrap();
    assert!(start.starts_with("land-gate: "), "{log}");
    let stamp = start
        .split_whitespace()
        .find(|s| s.ends_with('Z'))
        .unwrap_or_else(|| panic!("{log}"));
    assert_eq!(stamp.len(), 20, "{log}");
    assert_eq!(log.lines().nth(1), Some("ran"));
}

#[cfg(unix)]
fn ratchets_and_content_lanes() -> [Value; 2] {
    let blocklist = format!("{}/scripts/content-blocklist.txt", policy_root());
    [
        json!([[5, gate_checks_step(&["ratchets", "--check", "."])]]),
        json!([[
            5,
            gate_checks_step(&["content", "--committed", "--blocklist", &blocklist, "."])
        ]]),
    ]
}

fn lane_seconds(lane: &Value) -> u64 {
    lane.as_array()
        .unwrap()
        .iter()
        .map(|step| step[0].as_u64().unwrap())
        .sum()
}

#[cfg(unix)]
#[test]
fn wire_contracts_run_in_langspan_core_within_the_tier1_budget() {
    let config: Value =
        serde_json::from_str(&fs::read_to_string(".langspan/land.json").unwrap()).unwrap();
    let outer = config["timeout_s"].as_u64().unwrap();

    let plan = gate_plan(&["src/protocol.rs"]);
    let discovery = plan[0].as_u64().unwrap();
    let budget = plan[1].as_u64().unwrap();
    let lanes = plan[2].as_array().unwrap();
    assert_eq!(budget, 59);
    assert!(budget < outer, "land.json must outlast the tier1 budget");
    let mut wire = 0;
    for lane in lanes {
        let steps = lane.as_array().unwrap();
        let is_wire = steps
            .iter()
            .any(|step| step[1].to_string().contains("tolerant_responses"));
        if is_wire {
            wire += 1;
            assert_eq!(steps.len(), 1);
            assert_eq!(steps[0][0], 55);
            assert_eq!(
                steps[0][1],
                json!([
                    "cargo",
                    "nextest",
                    "run",
                    "--locked",
                    "-p",
                    "langspan-core",
                    "--test",
                    "event_vectors",
                    "--test",
                    "tolerant_responses"
                ])
            );
        }
        assert!(discovery + lane_seconds(lane) <= budget, "{lane}");
    }
    assert_eq!(wire, 1);
}

const ACTIONLINT_PREFIX: &str = "actionlint -shellcheck= ";
const GENERATED_DOCS: &[&str] = if cfg!(target_os = "macos") {
    &["doc-read-set", "--generated-docs"]
} else {
    &["gen-docs", "--check", "--root", "."]
};

fn tier1_expected_commands(checks: &str) -> Vec<String> {
    vec![
        format!("{checks} {}", GENERATED_DOCS.join(" ")),
        format!("{checks} knowledge-check --check"),
        format!("{checks} fixed-sleeps tests"),
        format!("{checks} test-budgets tests tools/gate-checks/tests"),
        ACTIONLINT_PREFIX.to_owned(),
        "cargo fmt --all --check".to_owned(),
        format!("{checks} model-refs"),
        format!("{checks} skill-size"),
    ]
}

fn tier1_lane_gaps(commands: &[String], expected: &[String]) -> Vec<String> {
    let mut gaps = Vec::new();
    for wanted in expected {
        let matches = commands.iter().any(|command| {
            if wanted == ACTIONLINT_PREFIX {
                command.starts_with(wanted)
            } else {
                command == wanted
            }
        });
        if !matches {
            gaps.push(format!(
                "tier1 lane 0 no longer runs `{wanted}`; {TIER1_PLAN_FIX}"
            ));
        }
    }
    gaps
}

const DOCS_LANE_STEPS: &[&[&str]] = &[
    GENERATED_DOCS,
    &["knowledge-check", "--check"],
    &["fixed-sleeps", "tests"],
    &["test-budgets", "tests", "tools/gate-checks/tests"],
    &["model-refs"],
    &["skill-size"],
];

fn docs_lane_gaps(checks: &[Value], prefix: &[Value]) -> Vec<String> {
    let mut gaps = Vec::new();
    for args in DOCS_LANE_STEPS {
        let mut command = prefix.to_vec();
        command.extend(args.iter().map(|arg| json!(arg)));
        if !checks
            .iter()
            .any(|step| step[1].as_array() == Some(&command))
        {
            gaps.push(format!(
                "docs lane no longer runs `{}`; {TIER1_PLAN_FIX}",
                args.join(" ")
            ));
        }
    }
    for step in checks {
        if !step[1]
            .as_array()
            .is_some_and(|args| args.starts_with(prefix))
        {
            gaps.push(format!("expected gate-checks prefix in {step}"));
        }
    }
    gaps
}

const TIER1_PLAN_FIX: &str = "restore it in tools/gate-checks tier1 plan or update the expected list in tests/land_gate_ci.rs";

#[test]
fn tier1_lane_tolerates_an_added_command() {
    let expected = tier1_expected_commands("bash scripts/gate-checks.sh");
    let mut commands = expected.clone();
    commands[4].push_str(".github/workflows/check.yml");
    commands.insert(0, "new-check".into());
    let gaps = tier1_lane_gaps(&commands, &expected);
    assert!(gaps.is_empty(), "{gaps:?}");
}

#[test]
fn tier1_lane_reports_a_renamed_command() {
    let expected = tier1_expected_commands("bash scripts/gate-checks.sh");
    let mut commands = expected.clone();
    commands[4].push_str(".github/workflows/check.yml");
    for (index, name) in expected.iter().enumerate() {
        let mut renamed = commands.clone();
        renamed[index] = "renamed".into();
        let gaps = tier1_lane_gaps(&renamed, &expected);
        assert!(
            gaps.iter()
                .any(|gap| gap.contains(name) && gap.contains(TIER1_PLAN_FIX)),
            "{name}: {gaps:?}"
        );
    }
}

fn fixture_docs_step(args: &[&str]) -> Value {
    let mut command = vec!["bash", "scripts/gate-checks.sh"];
    command.extend_from_slice(args);
    json!([2, command])
}

#[test]
fn docs_lane_tolerates_an_added_command() {
    let mut checks: Vec<_> = DOCS_LANE_STEPS
        .iter()
        .map(|args| fixture_docs_step(args))
        .collect();
    checks.insert(0, fixture_docs_step(&["new-check"]));
    let gaps = docs_lane_gaps(&checks, fixture_docs_step(&[])[1].as_array().unwrap());
    assert!(gaps.is_empty(), "{gaps:?}");
}

#[test]
fn docs_lane_reports_a_renamed_command() {
    let checks: Vec<_> = DOCS_LANE_STEPS
        .iter()
        .map(|args| fixture_docs_step(args))
        .collect();
    for (index, args) in DOCS_LANE_STEPS.iter().enumerate() {
        let mut renamed = checks.clone();
        renamed[index] = fixture_docs_step(&["renamed"]);
        let gaps = docs_lane_gaps(&renamed, fixture_docs_step(&[])[1].as_array().unwrap());
        assert!(
            gaps.iter()
                .any(|gap| gap.contains(args[0]) && gap.contains(TIER1_PLAN_FIX)),
            "{}: {gaps:?}",
            args[0]
        );
    }
}

#[cfg(unix)]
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
    assert!(gate.contains(
        "  tier1)
    LANGSPAN_GATE_STARTED=$(date +%s)
    LANGSPAN_GATE_CHECKS_BUILD_SECONDS=20
    export LANGSPAN_GATE_STARTED LANGSPAN_GATE_CHECKS_BUILD_SECONDS
    exec bash \"$policy_scripts/gate-checks.sh\" tier1 ;;"
    ));
    let plan = gate_plan(&["src/lib.rs", ".github/workflows/check.yml"]);
    let lanes = plan[2].as_array().unwrap();
    assert_eq!(lanes.len(), 4);
    assert_eq!(lanes[1].as_array().unwrap().len(), 1);
    for lane in &lanes[2..] {
        assert_eq!(lane.as_array().unwrap().len(), 1);
    }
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
    let expected =
        tier1_expected_commands(&format!("bash {}/scripts/gate-checks.sh", policy_root()));
    let gaps = tier1_lane_gaps(&commands, &expected);
    assert!(gaps.is_empty(), "{gaps:#?}");
    assert_eq!(lanes[2..], ratchets_and_content_lanes());
    assert_eq!(
        lanes[1][0][1],
        json!([
            "cargo",
            "clippy",
            "--locked",
            "--all-targets",
            "-p",
            "langspan",
            "--",
            "-D",
            "warnings"
        ])
    );
}

#[cfg(unix)]
#[test]
fn docs_and_scripts_skip_cargo_and_rust_selects_its_packages() {
    for paths in [
        &[][..],
        &["README.md"],
        &["docs/roadmap.md"],
        &["scripts/check.sh"],
        &["scripts/gate-checks.sh"],
        &["src/cli/task_skills/land.md"],
    ] {
        let plan = gate_plan(paths);
        assert!(plan[2][1].as_array().unwrap().is_empty());
        let checks = plan[2][0].as_array().unwrap();
        let prefix = gate_checks_step(&[]);
        let gaps = docs_lane_gaps(checks, prefix.as_array().unwrap());
        assert!(gaps.is_empty(), "{gaps:#?}");
        assert_eq!(
            plan[2].as_array().unwrap()[2..],
            ratchets_and_content_lanes()
        );
    }
    let model = gate_plan(&["docs/evidence/models/fixture/README.md"]);
    assert!(model[2][1].as_array().unwrap().is_empty());
    assert!(
        model[2][0]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step[1] == gate_checks_step(&["model-refs"]))
    );
    let plan = gate_plan(&["crates/langspan-core/src/lib.rs", "src/lib.rs"]);
    assert_eq!(
        plan[2][1][0][1],
        json!([
            "cargo",
            "clippy",
            "--locked",
            "--all-targets",
            "--workspace",
            "--",
            "-D",
            "warnings"
        ])
    );
    assert_eq!(
        gate_plan(&["Cargo.lock"])[2][1][0][1],
        json!([
            "cargo",
            "clippy",
            "--locked",
            "--all-targets",
            "--workspace",
            "--",
            "-D",
            "warnings"
        ])
    );
}

#[test]
fn main_runs_the_full_lane_and_land_pushes_use_the_fast_lane() {
    let ci = fs::read_to_string(".github/workflows/check.yml").unwrap();
    assert!(ci.contains("\n  push:\n    branches: [main, \"land/**\"]\n"));
    let predicate = "FAST_LANE: &fast-lane ${{ (github.event_name == 'pull_request' && !((startsWith(github.head_ref, 'promote/') || startsWith(github.head_ref, 'release-please--')) && github.event.pull_request.head.repo.full_name == github.repository)) || (github.event_name == 'push' && startsWith(github.ref, 'refs/heads/land/')) }}";
    assert!(ci.contains(predicate));
    assert_eq!(
        ci.matches("startsWith(github.head_ref, 'promote/')")
            .count(),
        1
    );
    assert!(ci.contains("fast: ${{ env.FAST_LANE }}"));
    let linux_tests = ci
        .split("\n  linux-tests:\n")
        .nth(1)
        .unwrap()
        .split("\n  linux-result:\n")
        .next()
        .unwrap();
    for required in [
        "needs.linux.outputs.code == 'true' && needs.linux.outputs.fast != 'true'",
        "shard: [1, 2, 3, 4, 5, 6]",
        "LANGSPAN_CHECK_LANE: shard",
        "LANGSPAN_TEST_PARTITION: time:${{ matrix.shard }}/${{ strategy.job-total }}",
        "run: sh scripts/check.sh",
    ] {
        assert!(linux_tests.contains(required), "{required}");
    }
    for gate in ["trunk-decisions", "trunk-typescript"] {
        let job = ci
            .split(&format!("\n  {gate}:\n"))
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap();
        assert_eq!(
            job.trim(),
            "if: github.event_name == 'merge_group' || (github.event_name == 'push' && github.ref == 'refs/heads/main')"
        );
    }
    let red = ci
        .split("\n  main-red:\n")
        .nth(1)
        .unwrap()
        .split("\n  trunk-decisions:")
        .next()
        .unwrap();
    for required in [
        "needs: [linux-result, macos-result, trunk-decisions, trunk-typescript, workflows]",
        "github.event_name == 'push' && github.ref == 'refs/heads/main'",
        "(needs.trunk-decisions.result == 'failure' || needs.trunk-typescript.result == 'failure' || needs.workflows.result == 'failure') && 'failure'",
        "issues: write",
        "run: bash scripts/gate-checks.sh ci-main-red",
    ] {
        assert!(red.contains(required), "{required}");
    }
    assert!(!ci.contains("\n  trunk-red:\n"));
    assert!(!ci.contains("--label trunk-red"));
}

#[test]
fn proposed_queue_requires_linux_workflows_and_content_without_the_trunk_hold() {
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
    assert_eq!(checks.len(), 3, "{checks:?}");
    assert_eq!(params("merge_queue")["merge_method"], "SQUASH");
    assert_eq!(params("merge_queue")["grouping_strategy"], "ALLGREEN");
    assert_eq!(ruleset["bypass_actors"], serde_json::json!([]));
    let ci = include_str!("../.github/workflows/check.yml");
    assert!(!ci.contains("\n  trunk-hold:\n"));
    assert!(!ci.contains("Trunk hold"));
}

#[test]
fn the_land_gate_and_release_proof_never_retry_a_test() {
    let gate = fs::read_to_string("scripts/land-gate.sh").unwrap();
    let retries: Vec<&str> = gate
        .lines()
        .filter(|line| line.contains("NEXTEST_RETRIES="))
        .collect();
    assert!(!retries.is_empty(), "land-gate.sh sets no NEXTEST_RETRIES");
    for line in retries {
        assert!(line.contains("NEXTEST_RETRIES=0"), "{line}");
    }
}

/// The full verifier trusts only the shard logs its own run wrote.
#[test]
#[cfg(unix)]
fn the_shipped_full_verifier_requires_all_six_shard_summaries_in_its_own_target() {
    let root = support::scratch_dir("ls-full-verifier");
    let scripts = root.join("scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(
        scripts.join("verify-promotion.sh"),
        include_str!("../scripts/verify-promotion.sh"),
    )
    .unwrap();
    fs::write(
        scripts.join("gate-checks.sh"),
        format!("exec '{}' \"$@\"\n", support::gate_checks().display()),
    )
    .unwrap();
    fs::write(
        scripts.join("land-gate.sh"),
        r#"set -eu
test "$LANGSPAN_GATE_SHARDS" = 6
test "$LANGSPAN_REQUIRE_TOOLS" = 1
for n in $(cat shards); do
  echo 'Summary [65s] 2 tests run: 2 passed (1 slow), 0 skipped' > "$CARGO_TARGET_DIR/land-gate-shards/shard-$n.log"
done
"#,
    )
    .unwrap();
    for (shards, passes) in [
        ("1 2 3 4 5", false),
        ("1 2 3 4 5 6", true),
        ("2 3 4 5 6", false),
    ] {
        fs::write(root.join("shards"), shards).unwrap();
        let output = Command::new("sh")
            .arg(scripts.join("verify-promotion.sh"))
            .current_dir(&root)
            .env_remove("LANGSPAN_GATE_TARGET_DIR")
            .env("CARGO_TARGET_DIR", root.join("target"))
            .output()
            .unwrap();
        assert_eq!(output.status.success(), passes, "{shards}: {output:?}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[cfg(unix)]
fn the_gate_runs_its_tests_in_a_short_root_of_its_own_and_checks_only_that_root_for_strays() {
    for (stray_exit, gate_exit, last) in [
        (1, 1, "land-gate: stray followers failed (exit 1)"),
        (0, 0, "land-gate: passed"),
    ] {
        let root = support::scratch_dir("ls-gate-strays");
        let caller_tmp = root.join("tmp");
        fs::create_dir_all(&caller_tmp).unwrap();
        fs::copy("scripts/land-gate.sh", root.join("land-gate.sh")).unwrap();
        fs::write(root.join("gate-tests.sh"), "echo 'test(=named)'\n").unwrap();
        fs::write(
            root.join("test-foreign-home.sh"),
            "echo \"$LANGSPAN_TEST_SCRATCH_ROOT\" > \"$(dirname \"$0\")/tests-root\"\n",
        )
        .unwrap();
        fs::write(
            root.join("gate-checks.sh"),
            format!(
                "[ \"$1\" = stray-followers ] || exit 9\nshift\nmode=$1\nrecorded=$2\nshift 2\nfor dir in \"$@\"; do [ -d \"$dir\" ] || exit 7; done\n[ \"$mode\" = --record ] || [ -f \"$recorded\" ] || exit 8\necho \"$mode $recorded $*\" >> \"$(dirname \"$0\")/calls\"\n[ \"$mode\" = --record ] && exit 0\nexit {stray_exit}\n"
            ),
        )
        .unwrap();
        let gate = Command::new("sh")
            .arg("land-gate.sh")
            .current_dir(&root)
            .env("LANGSPAN_GATE_ONLY", root.join("named"))
            .env("TMPDIR", &caller_tmp)
            .env_remove("LANGSPAN_GATE_FAILURES")
            .env_remove("LANGSPAN_TEST_SCRATCH_ROOT")
            .output()
            .unwrap();
        let calls = fs::read_to_string(root.join("calls")).unwrap_or_default();
        let tests_root = fs::read_to_string(root.join("tests-root")).unwrap_or_default();
        let words: Vec<&str> = calls.split_whitespace().collect();
        let (recorded, scratch) = (
            words.get(1).copied().unwrap_or(""),
            words.get(2).copied().unwrap_or(""),
        );
        let left = [recorded, scratch]
            .iter()
            .filter(|path| !path.is_empty() && std::path::Path::new(path).exists())
            .count();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(gate.status.code(), Some(gate_exit), "{gate:?}");
        let log = String::from_utf8(gate.stdout).unwrap();
        assert_eq!(log.lines().last(), Some(last), "{log}");
        assert_eq!(
            calls,
            format!("--record {recorded} {scratch}\n--baseline {recorded} {scratch}\n"),
            "{log}"
        );
        let name = scratch.strip_prefix("/tmp/").unwrap_or_default();
        assert!(name.len() == 4 && name.starts_with('l'), "{scratch}");
        assert_eq!(tests_root, format!("{scratch}\n"), "{log}");
        assert_eq!(left, 0, "{recorded} or {scratch} outlived the gate");
    }
}
