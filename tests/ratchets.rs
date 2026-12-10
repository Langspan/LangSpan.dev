//! The architecture ratchets (docs/development-process.md#ratchets): file
//! size, function length, module dependencies and public surface may not
//! grow past `scripts/ratchets/baseline/`, as tools/gate-checks checks. Needs
//! `python3` 3.9 or later on `PATH` to build it as Tier 1 does.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

mod support;

fn python(args: &[&str]) -> (bool, String) {
    let output = Command::new("python3")
        .args(["-I", "-B"])
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("the ratchet check needs python3 on PATH");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), report)
}

/// The most test files outside `tests/support/` that may define their own
/// `fn git(` or `fn hook(` (issue #374). Lower it when the count falls.
const OWN_GIT_OR_HOOK_FILES: usize = 32;

/// The most test files outside `tests/support/` that may define their own
/// `fn git(` (issue #375). Lower it when the count falls.
const OWN_GIT_FILES: usize = 1;

/// The `.rs` files under `dir`, recursively, except `tests/support/`.
fn test_sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).expect("read a directory under tests/") {
        let path = entry.expect("read an entry under tests/").path();
        if path.is_dir() {
            if !path.ends_with("tests/support") {
                test_sources(&path, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

fn defines_fn(source: &str, name: &str) -> bool {
    let needle = format!("fn {name}(");
    source.lines().any(|line| {
        let mut rest = line.trim_start();
        for prefix in ["pub(crate) ", "pub(super) ", "pub ", "async ", "unsafe "] {
            if let Some(after) = rest.strip_prefix(prefix) {
                rest = after.trim_start();
            }
        }
        rest.starts_with(&needle)
    })
}

#[test]
fn defines_fn_ignores_messages_and_doc_comments() {
    assert!(!defines_fn(
        "/// names `fn git(` and `fn hook(`\nlet msg = \"fn git(\";\n",
        "git",
    ));
    assert!(defines_fn("    pub async fn hook(a: i32) {}", "hook"));
    assert!(defines_fn("fn git(root: &Path) {}", "git"));
}

fn shallow_checkout_base() -> Option<String> {
    let resolves = |rev: &str| {
        Command::new("git")
            .args(["rev-parse", "--verify", "-q", rev])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let has_trunk = std::env::var_os("LANGSPAN_GATE_BASE").is_some()
        || resolves("refs/langspan/land/origin/trunk").is_some()
        || resolves("refs/remotes/origin/trunk").is_some();
    if has_trunk {
        None
    } else {
        resolves("HEAD^1^{commit}")
    }
}

const RUNS_THE_RATCHETS: [&str; 4] = [
    "scripts/check.sh",
    "scripts/coverage.sh",
    "cargo nextest run --workspace",
    "cargo test --locked --workspace",
];

fn checkout_has_a_base(step: &str) -> bool {
    step.lines().any(|line| {
        let line = line.trim();
        line == "ref: trunk"
            || line
                .strip_prefix("fetch-depth:")
                .is_some_and(|depth| depth.split('#').next().unwrap_or("").trim() != "1")
    })
}

fn workflow_jobs(text: &str) -> Vec<(String, String)> {
    let mut jobs: Vec<(String, String)> = Vec::new();
    let mut in_jobs = false;
    for line in text.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            in_jobs = line == "jobs:";
            continue;
        }
        if !in_jobs {
            continue;
        }
        let id = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with([' ', '#']))
            .and_then(|rest| rest.strip_suffix(':'));
        match (id, jobs.last_mut()) {
            (Some(id), _) => jobs.push((id.to_string(), String::new())),
            (None, Some((_, body))) => {
                body.push_str(line);
                body.push('\n');
            }
            (None, None) => {}
        }
    }
    jobs
}

#[test]
fn every_ci_job_that_runs_the_ratchets_checks_out_a_base() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows");
    let mut lacking = Vec::new();
    let mut runners = 0;
    for entry in fs::read_dir(&dir).expect("read .github/workflows") {
        let path = entry.expect("read a workflow entry").path();
        if path.extension().is_none_or(|ext| ext != "yml") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read a workflow");
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        for (id, body) in workflow_jobs(&text) {
            let runs = body.lines().any(|line| {
                let line = line.trim();
                !line.starts_with('#') && RUNS_THE_RATCHETS.iter().any(|cmd| line.contains(cmd))
            });
            if !runs {
                continue;
            }
            runners += 1;
            let checkouts: Vec<&str> = body
                .split("\n      - ")
                .filter(|step| step.contains("actions/checkout@"))
                .collect();
            if checkouts.is_empty() || !checkouts.iter().all(|step| checkout_has_a_base(step)) {
                lacking.push(format!("{name} job {id}"));
            }
        }
    }
    assert!(
        runners >= 8,
        "found only {runners} jobs that run the ratchets; is RUNS_THE_RATCHETS current?"
    );
    assert!(
        lacking.is_empty(),
        "these jobs run tests/ratchets.rs, whose file-ceilings check fails closed with no base, \
         but check out a bare commit at depth 1: give the checkout `fetch-depth: 2` (the parent \
         is the base) or `ref: trunk`: {lacking:#?}"
    );
}

#[test]
fn no_ratchet_grows_past_its_baseline() {
    let mut check = Command::new(shared_gate_checks());
    check
        .args(["ratchets", "--check", "."])
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    if let Some(parent) = shallow_checkout_base() {
        check.env("LANGSPAN_GATE_BASE", parent);
    }
    let output = check.output().expect("run gate-checks ratchets");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{report}");
    assert!(output.status.success(), "{report}");

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    test_sources(&root.join("tests"), &mut sources);
    let mut own: Vec<String> = sources
        .iter()
        .filter(|path| {
            let text = fs::read_to_string(path).expect("read a test file");
            defines_fn(&text, "git") || defines_fn(&text, "hook")
        })
        .map(|path| path.strip_prefix(root).unwrap().display().to_string())
        .collect();
    own.sort();
    assert!(
        own.len() <= OWN_GIT_OR_HOOK_FILES,
        "{} test files define their own `fn git(` or `fn hook(`, more than the {OWN_GIT_OR_HOOK_FILES} \
         allowed; use tests/support's `git` or `hook_call` instead: {own:#?}",
        own.len()
    );
    let own_git: Vec<&String> = own
        .iter()
        .filter(|path| fs::read_to_string(root.join(path)).is_ok_and(|t| defines_fn(&t, "git")))
        .collect();
    assert!(
        own_git.len() <= OWN_GIT_FILES,
        "{} test files define their own `fn git(`, more than the {OWN_GIT_FILES} allowed; use \
         tests/support's `git` instead: {own_git:#?}",
        own_git.len()
    );
    if own_git.len() < OWN_GIT_FILES {
        eprintln!(
            "only {} test files define their own `fn git(`: lower OWN_GIT_FILES in \
             tests/ratchets.rs to that",
            own_git.len()
        );
    }
    if own.len() < OWN_GIT_OR_HOOK_FILES {
        eprintln!(
            "only {} test files define their own `fn git(` or `fn hook(`: lower \
             OWN_GIT_OR_HOOK_FILES in tests/ratchets.rs to that",
            own.len()
        );
    }
}

/// A second reading of the namespaces, independent of the gate-checks lexer: the
/// files and directories of src/ and the `mod` lines of lib.rs are exactly the
/// `namespace` rows of scripts/ratchets/namespaces.tsv.
#[test]
fn the_top_level_modules_are_the_listed_namespaces() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let rows = fs::read_to_string(root.join("scripts/ratchets/namespaces.tsv"))
        .expect("read scripts/ratchets/namespaces.tsv");
    let listed: BTreeSet<String> = rows
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("namespace")).then(|| words.next())?
        })
        .map(str::to_owned)
        .collect();
    let entries: BTreeSet<String> = fs::read_dir(root.join("src"))
        .expect("read src/")
        .map(|entry| entry.expect("read an entry of src/").path())
        .filter(|path| path.is_dir() || path.extension().is_some_and(|ext| ext == "rs"))
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
        .filter(|name| name != "lib" && name != "main")
        .collect();
    let lib = fs::read_to_string(root.join("src/lib.rs")).expect("read src/lib.rs");
    let declared: BTreeSet<String> = lib
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix("pub ").unwrap_or(line);
            line.strip_prefix("mod ")?.strip_suffix(';')
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(
        entries, listed,
        "files and directories of src/ against namespaces.tsv"
    );
    assert_eq!(
        declared, listed,
        "mod lines of src/lib.rs against namespaces.tsv"
    );
    assert!(
        root.join("scripts/ratchets/src-top-level.tsv").is_file(),
        "scripts/ratchets/src-top-level.tsv must exist to cap top-level modules in src/"
    );
    assert!(
        root.join("scripts/ratchets/scripts-owners.tsv").is_file(),
        "scripts/ratchets/scripts-owners.tsv must exist to hold scripts/ ownership and ceiling"
    );
}

const SHARDED_MODULE: &str = "test_test_integrity";
const SHARDED_MODULE_TESTS: usize = 70;
const SHARDS: usize = 8;
const LAND_PRECHECK: &str = "test_land_precheck";
const LANDING_POLICY: &str = "LandingPolicy";
const FIRST_MODULES: [(&str, &[&str]); 3] = [
    (LAND_PRECHECK, &[LANDING_POLICY]),
    ("test_pr_wip_limit", &[]),
    ("test_fixed_sleeps", &[]),
];
const RATCHET_TESTS_ARE_SLOW_BECAUSE: &str =
    "they build throwaway repositories and run the Python landing scripts over them";
const SHARD: &str = "import sys, unittest
sys.path.insert(0, 'scripts/ratchets')
name, index, count = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])


def flat(suite):
    for test in suite:
        if isinstance(test, unittest.TestSuite):
            yield from flat(test)
        else:
            yield test


tests = sorted(flat(unittest.TestLoader().loadTestsFromName(name)), key=lambda t: t.id())
mine = tests[index::count]
print(f'shard {index} of {count}: {len(mine)} of {len(tests)} tests', file=sys.stderr)
sys.exit(0 if unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(mine)).wasSuccessful() else 1)
";

fn ratchet_module(module: &str, only: &[&str]) {
    let pattern = format!("{module}.py");
    let mut args = vec![
        "-m",
        "unittest",
        "discover",
        "-s",
        "scripts/ratchets",
        "-p",
        &pattern,
    ];
    for class in only {
        args.extend(["-k", class]);
    }
    let (passed, report) = python(&args);
    eprintln!("{report}");
    assert!(
        passed,
        "slow because {RATCHET_TESTS_ARE_SLOW_BECAUSE}: {report}"
    );
    // Python before 3.12 passes a run that found no tests.
    assert!(!report.contains("Ran 0 tests"), "{module}: {report}");
}

fn ratchet_shard(index: usize) {
    let (shard, shards) = (index.to_string(), SHARDS.to_string());
    let (passed, report) = python(&["-c", SHARD, SHARDED_MODULE, &shard, &shards]);
    eprintln!("{report}");
    assert!(
        passed,
        "slow because {RATCHET_TESTS_ARE_SLOW_BECAUSE}: {report}"
    );
    let mine = (SHARDED_MODULE_TESTS - index).div_ceil(SHARDS);
    let expected = format!("shard {index} of {SHARDS}: {mine} of {SHARDED_MODULE_TESTS} tests");
    assert!(report.contains(&expected), "{expected}: {report}");
}

#[test]
fn slow_ratchet_checker_first_modules_pass() {
    for (module, only) in FIRST_MODULES {
        ratchet_module(module, only);
    }
}

#[test]
fn slow_ratchet_checker_remaining_modules_pass() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut rest: Vec<String> = fs::read_dir(root.join("scripts/ratchets"))
        .expect("read scripts/ratchets")
        .map(|entry| {
            entry
                .expect("read an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter_map(|name| name.strip_suffix(".py").map(str::to_string))
        .filter(|name| name.starts_with("test_"))
        .filter(|name| {
            !FIRST_MODULES.iter().any(|(first, _)| first == name) && name != SHARDED_MODULE
        })
        .collect();
    rest.sort();
    assert!(!rest.is_empty());
    for module in &rest {
        ratchet_module(module, &[]);
    }
}

#[test]
fn slow_ratchet_checker_integrity_shard_0_passes() {
    ratchet_shard(0);
}

#[test]
fn slow_ratchet_checker_integrity_shard_1_passes() {
    ratchet_shard(1);
}

#[test]
fn slow_ratchet_checker_integrity_shard_2_passes() {
    ratchet_shard(2);
}

#[test]
fn slow_ratchet_checker_integrity_shard_3_passes() {
    ratchet_shard(3);
}

#[test]
fn slow_ratchet_checker_integrity_shard_4_passes() {
    ratchet_shard(4);
}

#[test]
fn slow_ratchet_checker_integrity_shard_5_passes() {
    ratchet_shard(5);
}

#[test]
fn slow_ratchet_checker_integrity_shard_6_passes() {
    ratchet_shard(6);
}

#[test]
fn slow_ratchet_checker_integrity_shard_7_passes() {
    ratchet_shard(7);
}

fn shared_gate_checks() -> String {
    let script = "import runpy, sys\nfrom pathlib import Path\ntier1 = runpy.run_path('scripts/land-tier1.py')\ncache = Path(sys.argv[1])\ntier1['build_gate_checks'](cache=cache, timeout=600)\nprint(tier1['gate_checks_binary'](cache=cache))\n";
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gate-checks");
    let output = Command::new("python3")
        .args(["-I", "-B", "-c", script])
        .arg(cache)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("building gate-checks needs python3 on PATH");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "build gate-checks: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout.lines().last().unwrap_or_default().to_string()
}

const BUILDS_ARE_SLOW_BECAUSE: &str =
    "each case builds its own variant of tools/gate-checks with cargo";
const BUILD_CASES: [&str; 6] = [
    "test_an_older_tree_runs_its_own_code_and_stale_keys_are_pruned",
    "test_the_build_env_drops_ad_hoc_cargo_settings",
    "test_a_build_past_its_deadline_stops_its_group_and_leaves_no_cargo",
    "test_killing_the_build_step_group_mid_build_leaves_no_cargo",
    "test_reuse_waits_for_the_build_lock_and_a_lock_wait_respects_the_deadline",
    "test_a_build_holds_only_its_own_key",
];
const LAND_PRECHECK_TESTS: usize = 12;
const LIST_LAND_PRECHECK_TESTS: &str = "import sys, unittest
sys.path.insert(0, 'scripts/ratchets')


def flat(suite):
    for test in suite:
        if isinstance(test, unittest.TestSuite):
            yield from flat(test)
        else:
            yield test


for test in flat(unittest.TestLoader().loadTestsFromName(sys.argv[1])):
    print(test.id())
";

#[test]
fn every_land_precheck_test_runs_in_exactly_one_nextest_test() {
    let (passed, report) = python(&["-c", LIST_LAND_PRECHECK_TESTS, LAND_PRECHECK]);
    assert!(passed, "{report}");
    let ids: Vec<&str> = report
        .lines()
        .filter(|line| line.starts_with(&format!("{LAND_PRECHECK}.")))
        .collect();
    assert_eq!(ids.len(), LAND_PRECHECK_TESTS, "{report}");
    for id in &ids {
        let policy = id.starts_with(&format!("{LAND_PRECHECK}.{LANDING_POLICY}."));
        let builds: Vec<&&str> = BUILD_CASES
            .iter()
            .filter(|case| id.ends_with(&format!(".GateChecksBuild.{case}")))
            .collect();
        assert_eq!(
            usize::from(policy) + builds.len(),
            1,
            "{id} runs in {} nextest tests",
            usize::from(policy) + builds.len()
        );
    }
}

fn gate_checks_build_suite(case: &str) {
    let output = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-m",
            "unittest",
            "discover",
            "-v",
            "-s",
            "scripts/ratchets",
            "-p",
            &format!("{LAND_PRECHECK}.py"),
            "-k",
            case,
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("the gate-checks build tests need python3 on PATH");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{report}");
    assert!(
        output.status.success(),
        "slow because {BUILDS_ARE_SLOW_BECAUSE}: {report}"
    );
    assert!(report.contains("Ran 1 test in "), "{report}");
    assert_eq!(
        report
            .matches(&format!("({LAND_PRECHECK}.GateChecksBuild"))
            .count(),
        1,
        "{report}"
    );
}

const GATE_CHECKS_UNIT_TESTS_ARE_SLOW_BECAUSE: &str =
    "they compile tools/gate-checks and its dependencies in a fresh target directory";

#[test]
fn slow_gate_checks_unit_tests_pass_after_a_cold_build() {
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let target = Cleanup(support::scratch_dir("ls-gc"));
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "test",
            "--locked",
            "--manifest-path",
            "tools/gate-checks/Cargo.toml",
            "--bins",
        ])
        .env("CARGO_TARGET_DIR", &target.0)
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo test for tools/gate-checks");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "slow because {GATE_CHECKS_UNIT_TESTS_ARE_SLOW_BECAUSE}: {report}"
    );
    assert!(
        report.contains("test result: ok. 8 passed; 0 failed"),
        "{report}"
    );
    for test in [
        "py::tests::every_pattern_in_the_tool_translates_and_compiles",
        "py::tests::syntax_the_translation_does_not_model_is_refused",
        "py::tests::only_patterns_with_a_word_boundary_view_the_haystack",
        "py::tests::a_hay_views_once_however_many_searches_and_slices_use_it",
        "lex::tests::stripping_does_not_rescan_the_source_per_token",
        "source::tests::str_ids_view_the_source_once",
        "rules::exec_modes::tests::write_scans_view_each_file_a_fixed_number_of_times",
        "rules::stderr_json::tests::typed_bindings_view_the_source_once",
    ] {
        assert!(
            report.contains(&format!("test {test} ... ok")),
            "{test}: {report}"
        );
    }
}

fn gate_checks_build_case(name: &str) {
    gate_checks_build_suite(name);
}

#[test]
fn slow_gate_checks_build_runs_its_own_tree_and_prunes_stale_keys() {
    gate_checks_build_case(BUILD_CASES[0]);
}

#[test]
fn slow_gate_checks_build_drops_ad_hoc_cargo_settings() {
    gate_checks_build_case(BUILD_CASES[1]);
}

#[test]
fn slow_gate_checks_build_past_its_deadline_leaves_no_cargo() {
    gate_checks_build_case(BUILD_CASES[2]);
}

#[test]
fn slow_gate_checks_killed_build_step_leaves_no_cargo() {
    gate_checks_build_case(BUILD_CASES[3]);
}

#[test]
fn slow_gate_checks_reuse_waits_for_the_build_lock_within_its_deadline() {
    gate_checks_build_case(BUILD_CASES[4]);
}

#[test]
fn slow_gate_checks_build_holds_only_its_own_key() {
    gate_checks_build_case(BUILD_CASES[5]);
}

#[test]
fn tests_have_no_new_raw_sleeps_or_short_wait_deadlines() {
    let (passed, report) = python(&["scripts/test-deadlines.py", "tests"]);
    eprintln!("{report}");
    assert!(passed, "{report}");
}

#[test]
fn swarm_uses_the_process_adapter() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = vec![root.join("src/swarm.rs")];
    test_sources(&root.join("src/swarm"), &mut sources);
    for path in sources {
        let source = fs::read_to_string(&path).unwrap();
        let bypasses: Vec<_> = ["rustix::process", "/bin/ps"]
            .into_iter()
            .filter(|pattern| source.contains(pattern))
            .collect();
        assert!(
            bypasses.is_empty(),
            "{} bypasses src/process with {bypasses:?}",
            path.strip_prefix(root).unwrap().display()
        );
    }
}

#[cfg(unix)]
#[test]
fn write_executable_replaces_symlink_without_touching_target() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let base = Cleanup(support::scratch_dir("ls-wexec"));
    let dir = &base.0;
    fs::create_dir(dir.join("bin")).unwrap();
    fs::create_dir(dir.join("tools")).unwrap();

    let real_tool = dir.join("real-tool");
    let original = b"#!/bin/sh\necho real-tool-original\n";
    support::write_executable(&real_tool, original);

    let middle = dir.join("tools/tmux");
    let link = dir.join("bin/tmux");
    symlink(&real_tool, &middle).unwrap();
    symlink(&middle, &link).unwrap();

    let stub = b"#!/bin/sh\necho fake-wrapper\n";
    support::write_executable(&link, stub);

    assert_eq!(fs::read(&real_tool).unwrap(), original);
    let meta = fs::symlink_metadata(&link).unwrap();
    assert!(!meta.file_type().is_symlink());
    assert!(meta.file_type().is_file());
    assert_eq!(meta.permissions().mode() & 0o777, 0o755);
    assert_eq!(fs::read(&link).unwrap(), stub);

    let replaced = b"#!/bin/sh\necho second-wrapper\n";
    support::write_executable(&link, replaced);
    assert_eq!(fs::read(&link).unwrap(), replaced);
    assert_eq!(fs::read(&real_tool).unwrap(), original);

    let missing_target = dir.join("does-not-exist");
    let dangling = dir.join("bin/dangling");
    symlink(&missing_target, &dangling).unwrap();
    support::write_executable(&dangling, stub);
    assert!(
        !fs::symlink_metadata(&dangling)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!missing_target.exists());
    assert_eq!(fs::read(&dangling).unwrap(), stub);
}
