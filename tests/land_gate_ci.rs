use serde_json::{Value, json};
use std::{fs, process::Command, sync::OnceLock};

#[path = "land_gate_ci/contracts.rs"]
mod contracts;

#[cfg(target_os = "macos")]
#[path = "land_gate_ci/doc_reads.rs"]
mod doc_reads;

#[cfg(unix)]
mod support;

#[cfg(unix)]
#[path = "land_gate_ci/trunk_red.rs"]
mod trunk_red;

#[cfg(unix)]
#[test]
fn tier1_rejects_a_crate_only_rename_that_breaks_a_model_reference() {
    let root = support::scratch_dir("ls-tier1-model");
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
        "doc-read-set",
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

fn caller_env(python: &str, env: &[(&str, &str)]) -> Value {
    let output = Command::new(python)
        .args([
            "-I",
            "-B",
            "-c",
            r#"
import json, os, runpy
gate = runpy.run_path("scripts/land-tier1.py")
env = gate["without_xcode_shim_paths"](os.environ)
print(json.dumps({k: env.get(k) for k in ("SDKROOT", "CPATH", "LIBRARY_PATH")}))
"#,
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn tier1_removes_only_the_sdk_paths_the_xcode_python_shim_added() {
    let sdk = existing_sdk_path_full_xcode_shim_accepts();
    let unset = json!({"SDKROOT": null, "CPATH": null, "LIBRARY_PATH": null});
    let shim_like = [
        ("SDKROOT", sdk),
        ("CPATH", "/usr/local/include"),
        ("LIBRARY_PATH", "/usr/local/lib"),
    ];
    let with_marker = |marker, given: &[(&'static str, &'static str)]| {
        let mut env = vec![("LANGSPAN_CALLER_SDKROOT", marker)];
        env.extend_from_slice(given);
        env
    };
    for (given, expected) in [
        (with_marker("", &shim_like), unset.clone()),
        (
            with_marker(
                "",
                &[
                    ("SDKROOT", sdk),
                    ("CPATH", "/opt/include:/usr/local/include"),
                    ("LIBRARY_PATH", "/opt/lib:/usr/local/lib"),
                ],
            ),
            json!({"SDKROOT": null, "CPATH": "/opt/include", "LIBRARY_PATH": "/opt/lib"}),
        ),
        (
            with_marker("set", &shim_like),
            json!({"SDKROOT": sdk, "CPATH": "/usr/local/include", "LIBRARY_PATH": "/usr/local/lib"}),
        ),
        (
            with_marker("empty", &shim_like),
            json!({"SDKROOT": "", "CPATH": null, "LIBRARY_PATH": null}),
        ),
        (shim_like.to_vec(), unset.clone()),
        (
            vec![("SDKROOT", sdk), ("CPATH", "/opt/include")],
            json!({"SDKROOT": sdk, "CPATH": "/opt/include", "LIBRARY_PATH": null}),
        ),
    ] {
        assert_eq!(caller_env("python3", &given), expected, "{given:?}");
    }
    if cfg!(target_os = "macos") && fs::metadata("/usr/bin/python3").is_ok() {
        assert_eq!(caller_env("/usr/bin/python3", &[]), unset);
        assert_eq!(
            caller_env("/usr/bin/python3", &[("CPATH", "/opt/include")]),
            json!({"SDKROOT": null, "CPATH": "/opt/include", "LIBRARY_PATH": null})
        );
    }
}

#[cfg(unix)]
#[test]
fn the_tier1_gate_gives_cargo_the_sdk_paths_its_caller_gave() {
    let root = support::scratch_dir("ls-tier1-sdk");
    let bin = root.join("bin");
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(&bin).unwrap();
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
            [("check", expected), ("fmt", expected)],
            "{given:?}"
        );
    }
    fs::remove_dir_all(root).unwrap();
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
    let root = support::scratch_dir("ls-gate-start");
    fs::create_dir_all(&root).unwrap();
    fs::copy("scripts/land-gate.sh", root.join("land-gate.sh")).unwrap();
    fs::write(
        root.join("land-tier1.py"),
        "from pathlib import Path\n\
         def build_gate_checks(timeout):\n    pass\n\
         def gate_checks_binary():\n    return Path(__file__).with_name('gate-checks')\n",
    )
    .unwrap();
    support::write_prewarmed_executable(
        root.join("gate-checks"),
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

fn ratchets_and_content_lanes() -> [Value; 2] {
    let output = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            r#"
import json, runpy, sys
from pathlib import Path
gate = runpy.run_path("scripts/land-tier1.py")
print(json.dumps([sys.executable, str(Path("scripts").resolve()), str(gate["gate_checks_binary"]())]))
"#,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let found: Vec<String> = serde_json::from_slice(&output.stdout).unwrap();
    let [python, scripts, binary] = &found[..] else {
        panic!("{found:?}")
    };
    let key = std::path::Path::new(binary)
        .parent()
        .and_then(|dir| dir.file_name())
        .and_then(|name| name.to_str())
        .unwrap();
    assert!(binary.ends_with(&format!("/langspan/gate-checks/{key}/gate-checks")));
    assert!(
        key.len() == 20 && key.bytes().all(|b| b.is_ascii_hexdigit()),
        "{binary}"
    );
    assert!(
        !binary.starts_with(scripts.trim_end_matches("/scripts")),
        "{binary}"
    );
    let build = json!([
        20,
        [
            python,
            "-I",
            "-B",
            format!("{scripts}/land-tier1.py"),
            "--build-gate-checks"
        ]
    ]);
    let blocklist = format!("{scripts}/content-blocklist.txt");
    [
        json!([build, [5, [binary, "ratchets", "--check", "."]]]),
        json!([
            build,
            [
                5,
                [
                    binary,
                    "content",
                    "--committed",
                    "--blocklist",
                    blocklist,
                    "."
                ]
            ]
        ]),
    ]
}

fn lane_seconds(lane: &Value) -> u64 {
    lane.as_array()
        .unwrap()
        .iter()
        .map(|step| step[0].as_u64().unwrap())
        .sum()
}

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
    case ${SDKROOT+x}${SDKROOT:+y} in
      xy) LANGSPAN_CALLER_SDKROOT=set ;;
      x) LANGSPAN_CALLER_SDKROOT=empty ;;
      *) LANGSPAN_CALLER_SDKROOT= ;;
    esac
    export LANGSPAN_CALLER_SDKROOT
    exec python3 -I -B \"$policy_scripts/land-tier1.py\" ;;"
    ));
    let plan = gate_plan(&["src/lib.rs", ".github/workflows/check.yml"]);
    let lanes = plan[2].as_array().unwrap();
    assert_eq!(lanes.len(), 4);
    assert_eq!(lanes[1].as_array().unwrap().len(), 1);
    for lane in &lanes[2..] {
        assert_eq!(lane.as_array().unwrap().len(), 2);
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
    assert_eq!(commands.len(), 7);
    assert!(commands[3].starts_with("actionlint -shellcheck= "));
    for (index, expected) in [
        (
            0,
            if cfg!(target_os = "macos") {
                "python3 -I -B scripts/doc-read-set.py --generated-docs"
            } else {
                "python3 -I -B scripts/gen-docs.py --check --root ."
            },
        ),
        (1, "python3 -I -B scripts/knowledge-check.py --check"),
        (2, "python3 -I -B scripts/fixed-sleeps.py tests"),
        (4, "cargo fmt --all --check"),
        (5, "python3 -I -B scripts/model-refs.py"),
        (6, "python3 -I -B scripts/skill-size.py"),
    ] {
        assert_eq!(commands[index], expected);
    }
    assert_eq!(lanes[2..], ratchets_and_content_lanes());
    assert_eq!(
        lanes[1][0][1],
        json!([
            "cargo",
            "check",
            "--locked",
            "--all-targets",
            "-p",
            "langspan"
        ])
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
        &["src/cli/task_skills/land.md"],
    ] {
        let plan = gate_plan(paths);
        assert!(plan[2][1].as_array().unwrap().is_empty());
        let checks = plan[2][0].as_array().unwrap();
        assert_eq!(checks.len(), 5);
        assert_eq!(
            plan[2].as_array().unwrap()[2..],
            ratchets_and_content_lanes()
        );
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
            "--all-targets",
            "-p",
            "langspan",
            "-p",
            "langspan-core"
        ])
    );
    assert_eq!(
        gate_plan(&["Cargo.lock"])[2][1][0][1],
        json!(["cargo", "check", "--locked", "--all-targets", "--workspace"])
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
        "!cancelled() && github.event_name == 'push' && github.ref == 'refs/heads/trunk' && contains(needs.*.result, 'failure')",
        "needs.linux-result.outputs.failed",
        "issues: write",
        "group: trunk-red\n      queue: max",
        "gh issue list --state open --label trunk-red",
        "gh issue create",
        "gh issue comment",
    ] {
        assert!(red.contains(required), "{required}");
    }
    assert!(!red.contains("always()"), "{red}");
    assert!(!red.contains("actions/checkout"));
    assert!(!red.contains("contents: write"));
}

struct Run<'a> {
    cancelled: bool,
    event_name: &'a str,
    git_ref: &'a str,
    linux_result: &'a str,
    linux_outcome: &'a str,
    trunk_decisions: &'a str,
    trunk_typescript: &'a str,
    workflows: &'a str,
}

impl Run<'_> {
    fn value(&self, key: &str) -> &str {
        match key {
            "github.event_name" => self.event_name,
            "github.ref" => self.git_ref,
            "needs.linux-result.result" => self.linux_result,
            "needs.linux-result.outputs.outcome" => self.linux_outcome,
            "needs.trunk-decisions.result" => self.trunk_decisions,
            "needs.trunk-typescript.result" => self.trunk_typescript,
            "needs.workflows.result" => self.workflows,
            other => panic!("trunk-red's condition reads {other}, which this test doesn't model"),
        }
    }

    fn results(&self) -> [&str; 4] {
        [
            self.linux_result,
            self.trunk_decisions,
            self.trunk_typescript,
            self.workflows,
        ]
    }
}

fn either<'a>(input: &'a str, run: &Run<'_>) -> (bool, &'a str) {
    let (mut value, mut rest) = both(input, run);
    while let Some(after) = rest.trim_start().strip_prefix("||") {
        let (next, after) = both(after, run);
        value |= next;
        rest = after;
    }
    (value, rest.trim_start())
}

fn both<'a>(input: &'a str, run: &Run<'_>) -> (bool, &'a str) {
    let (mut value, mut rest) = negated(input, run);
    while let Some(after) = rest.trim_start().strip_prefix("&&") {
        let (next, after) = negated(after, run);
        value &= next;
        rest = after;
    }
    (value, rest.trim_start())
}

fn negated<'a>(input: &'a str, run: &Run<'_>) -> (bool, &'a str) {
    let input = input.trim_start();
    match input.strip_prefix('!') {
        Some(after) if !after.starts_with('=') => {
            let (value, rest) = negated(after, run);
            (!value, rest)
        }
        _ => term(input, run),
    }
}

fn term<'a>(input: &'a str, run: &Run<'_>) -> (bool, &'a str) {
    if let Some(after) = input.strip_prefix('(') {
        let (value, rest) = either(after, run);
        return (
            value,
            rest.strip_prefix(')').expect("a closing parenthesis"),
        );
    }
    if let Some(after) = input.strip_prefix("always()") {
        return (true, after);
    }
    if let Some(after) = input.strip_prefix("cancelled()") {
        return (run.cancelled, after);
    }
    if let Some(after) = input.strip_prefix("contains(needs.*.result, '") {
        let (wanted, rest) = after.split_once("')").expect("a closed contains()");
        return (run.results().contains(&wanted), rest);
    }
    let end = input
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
        .unwrap_or(input.len());
    let (key, rest) = input.split_at(end);
    let rest = rest.trim_start();
    let (equal, rest) = match rest.strip_prefix("==") {
        Some(rest) => (true, rest),
        None => (false, rest.strip_prefix("!=").expect("== or !=")),
    };
    let (literal, rest) = rest
        .trim_start()
        .strip_prefix('\'')
        .and_then(|rest| rest.split_once('\''))
        .expect("a quoted string");
    ((run.value(key) == literal) == equal, rest)
}

fn files_trunk_red(ci: &str, run: &Run<'_>) -> bool {
    let red = ci.split("\n  trunk-red:\n").nth(1).unwrap();
    let condition = red
        .lines()
        .find_map(|line| line.trim().strip_prefix("if:"))
        .unwrap()
        .trim();
    let condition = condition
        .strip_prefix("${{")
        .and_then(|inner| inner.strip_suffix("}}"))
        .unwrap_or(condition);
    let (value, rest) = either(condition, run);
    assert!(rest.trim().is_empty(), "unparsed {rest:?} in {condition:?}");
    value
}

#[test]
fn trunk_red_files_every_failure_but_one_in_a_cancelled_run() {
    let ci = fs::read_to_string(".github/workflows/check.yml").unwrap();
    let push = || Run {
        cancelled: false,
        event_name: "push",
        git_ref: "refs/heads/trunk",
        linux_result: "success",
        linux_outcome: "success",
        trunk_decisions: "success",
        trunk_typescript: "success",
        workflows: "success",
    };
    let linux = |outcome| Run {
        linux_result: "failure",
        linux_outcome: outcome,
        ..push()
    };
    for (case, run, files) in [
        (
            "a shard cancelled by its job timeout in a run that wasn't cancelled",
            linux("cancelled"),
            true,
        ),
        (
            "a run cancelled by concurrency or by hand",
            Run {
                cancelled: true,
                ..linux("cancelled")
            },
            false,
        ),
        (
            "linux-result failed before it wrote an outcome",
            linux(""),
            true,
        ),
        ("a shard failed", linux("failure"), true),
        (
            "no shard ran in a run that wasn't cancelled",
            linux("skipped"),
            true,
        ),
        (
            "the frozen decisions failed",
            Run {
                trunk_decisions: "failure",
                ..push()
            },
            true,
        ),
        (
            "the workflows check failed",
            Run {
                workflows: "failure",
                ..push()
            },
            true,
        ),
        ("everything passed", push(), false),
        (
            "a failure on another branch",
            Run {
                git_ref: "refs/heads/main",
                ..linux("failure")
            },
            false,
        ),
    ] {
        assert_eq!(files_trunk_red(&ci, &run), files, "{case}");
    }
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
        "name: ${{ (github.event_name == 'merge_group' || github.event_name == 'pull_request') && 'Trunk hold' || 'Queue admission inactive' }}",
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
            root.join("stray-followers.py"),
            format!(
                "import os, sys\nmode, recorded, *dirs = sys.argv[1:]\nassert all(os.path.isdir(d) for d in dirs)\nassert mode == '--record' or os.path.isfile(recorded)\nopen(os.path.join(os.path.dirname(__file__), 'calls'), 'a').write(' '.join(sys.argv[1:]) + '\\n')\nsys.exit(0 if mode == '--record' else {stray_exit})\n"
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
