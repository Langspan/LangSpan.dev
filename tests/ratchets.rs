//! The architecture ratchets (docs/development-process.md#ratchets): file
//! size, function length, module dependencies and public surface may not
//! grow past `scripts/ratchets/baseline/`, as tools/gate-checks checks. Needs
//! `python3` 3.9 or later on `PATH` for the test-integrity checker's suite.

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
    let has_target = std::env::var_os("LANGSPAN_GATE_BASE").is_some()
        || resolves("refs/langspan/land/origin/main").is_some()
        || resolves("refs/remotes/origin/main").is_some();
    if has_target {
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
        line == "ref: main"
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
         is the base) or `ref: main`: {lacking:#?}"
    );
}

#[test]
fn no_ratchet_grows_past_its_baseline() {
    let mut check = Command::new(support::gate_checks());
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
        report.contains("test result: ok. 24 passed; 0 failed"),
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

const BUILDS_ARE_SLOW_BECAUSE: &str =
    "each case builds its own variant of tools/gate-checks with cargo";

#[cfg(unix)]
struct Builder {
    dir: std::path::PathBuf,
    main: std::path::PathBuf,
    source: String,
}

#[cfg(unix)]
impl Drop for Builder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
impl Builder {
    fn new() -> Builder {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = support::scratch_dir("ls-gcb");
        let checkout = dir.join("checkout");
        let tool = checkout.join("tools/gate-checks");
        for file in ["Cargo.toml", "Cargo.lock"] {
            fs::create_dir_all(&tool).unwrap();
            fs::copy(root.join("tools/gate-checks").join(file), tool.join(file)).unwrap();
        }
        copy_tree(&root.join("tools/gate-checks/src"), &tool.join("src"));
        fs::create_dir_all(checkout.join("scripts")).unwrap();
        fs::copy(
            root.join("scripts/gate-checks.sh"),
            checkout.join("scripts/gate-checks.sh"),
        )
        .unwrap();
        fs::copy(
            root.join("rust-toolchain.toml"),
            checkout.join("rust-toolchain.toml"),
        )
        .unwrap();
        fs::create_dir_all(dir.join("fake")).unwrap();
        support::write_prewarmed_executable(
            dir.join("fake/cargo"),
            "#!/bin/sh\nenv > \"$FAKE_CARGO_DIR/env\"\necho $$ > \"$FAKE_CARGO_DIR/pid\"\nwhile [ \"$1\" != --target-dir ]; do shift; done\nif [ -n \"${FAKE_CARGO_HANGS:-}\" ]; then exec tail -f /dev/null; fi\nmkdir -p \"$2/release\"\nprintf '#!/bin/sh\\nenv\\n' > \"$2/release/gate-checks\"\nchmod +x \"$2/release/gate-checks\"\n",
        );
        let main = tool.join("src/main.rs");
        let source = fs::read_to_string(&main).unwrap();
        assert!(source.contains("\"usage: gate-checks ("));
        Builder { dir, main, source }
    }

    fn cache(&self) -> std::path::PathBuf {
        self.dir.join("cache")
    }

    fn variant(&self, marker: &str) {
        let text = self.source.replace(
            "\"usage: gate-checks (",
            &format!("\"usage: gate-checks-{marker} ("),
        );
        fs::write(&self.main, text).unwrap();
    }

    fn command(&self, seconds: u64, fake: bool) -> Command {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new("bash");
        command
            .arg(self.dir.join("checkout/scripts/gate-checks.sh"))
            .arg("--binary")
            .env("LANGSPAN_GATE_CHECKS_CACHE", self.cache())
            .env("LANGSPAN_GATE_CHECKS_BUILD_SECONDS", seconds.to_string())
            .env("FAKE_CARGO_DIR", &self.dir)
            .process_group(0);
        if fake {
            let path = std::env::var("PATH").unwrap_or_default();
            command.env(
                "PATH",
                format!("{}:{path}", self.dir.join("fake").display()),
            );
        }
        command
    }

    fn built(&self, seconds: u64, fake: bool) -> std::path::PathBuf {
        let output = self.command(seconds, fake).output().unwrap();
        assert!(
            output.status.success(),
            "slow because {BUILDS_ARE_SLOW_BECAUSE}: {output:?}"
        );
        std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
    }

    fn cargo_pid(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("pid"))
            .ok()
            .map(|pid| pid.trim().to_owned())
    }
}

#[cfg(unix)]
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(unix)]
fn assert_no_cargo(builder: &Builder) {
    let pid = builder.cargo_pid().expect("the fake cargo started");
    support::wait_for(
        "the build's cargo to stop",
        std::time::Duration::from_secs(10),
        || {
            if alive(&pid) {
                Err(format!("cargo {pid} still runs"))
            } else {
                Ok(())
            }
        },
    );
}

#[cfg(unix)]
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
fn usage(binary: &Path) -> String {
    String::from_utf8_lossy(&Command::new(binary).output().unwrap().stderr).into_owned()
}

#[cfg(unix)]
fn held_lock(builder: &Builder, marker: &str) -> std::path::PathBuf {
    builder.variant(marker);
    let dir = builder.built(600, true).parent().unwrap().to_path_buf();
    fs::remove_file(dir.join("gate-checks")).unwrap();
    let lock = dir.join("build.lock");
    fs::create_dir(&lock).unwrap();
    fs::write(lock.join("pid"), std::process::id().to_string()).unwrap();
    lock
}

#[cfg(unix)]
fn killed_waiting_for_the_lock(builder: &Builder) {
    use std::os::unix::process::ExitStatusExt;
    let late = builder.command(1, true).output().unwrap();
    assert_eq!(late.status.signal(), Some(9), "{late:?}");
    assert!(
        String::from_utf8_lossy(&late.stderr).contains(
            "land-gate: building tools/gate-checks waited past its deadline for the build lock; stopping the gate"
        ),
        "{late:?}"
    );
}

#[cfg(unix)]
#[test]
fn slow_gate_checks_build_runs_its_own_tree_and_prunes_stale_keys() {
    let builder = Builder::new();
    builder.variant("first");
    let hostile = [
        ("RUSTC_WRAPPER", "/usr/bin/false"),
        ("RUSTFLAGS", "--no-such-flag"),
        ("CARGO_TARGET_DIR", "/dev/null"),
    ];
    let build = |builder: &Builder| {
        let output = builder.command(600, false).envs(hostile).output().unwrap();
        assert!(
            output.status.success(),
            "slow because {BUILDS_ARE_SLOW_BECAUSE}: {output:?}"
        );
        std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
    };
    let first = build(&builder);
    assert!(
        usage(&first).contains("usage: gate-checks-first ("),
        "{}",
        usage(&first)
    );
    let first_dir = first.parent().unwrap().to_path_buf();
    assert_eq!(entries(&first_dir), ["gate-checks"]);
    let cache = builder.cache();
    let (stale, fresh) = (cache.join("0".repeat(20)), cache.join("1".repeat(20)));
    fs::create_dir(&stale).unwrap();
    fs::create_dir(&fresh).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    fs::File::open(&stale).unwrap().set_modified(old).unwrap();
    builder.variant("second");
    let second = build(&builder);
    assert!(
        usage(&second).contains("usage: gate-checks-second ("),
        "{}",
        usage(&second)
    );
    assert!(!stale.exists());
    assert!(fresh.exists() && first_dir.exists());
    assert_ne!(first_dir, second.parent().unwrap());
    assert_eq!(entries(second.parent().unwrap()), ["gate-checks"]);
    for key in entries(&cache) {
        assert!(!cache.join(key).join("target").exists());
    }
}

#[cfg(unix)]
#[test]
fn gate_checks_build_drops_ad_hoc_cargo_settings_and_runs_with_the_callers() {
    let builder = Builder::new();
    let given = [
        ("CARGO_HOME", "/h"),
        ("CARGO_BUILD_JOBS", "6"),
        ("CARGO_BUILD_TARGET_DIR", "t"),
        ("CARGO_BUILD_RUSTC_WRAPPER", "sccache"),
        ("RUSTC_WRAPPER", "sccache"),
        ("RUSTC_WORKSPACE_WRAPPER", "w"),
        ("RUSTFLAGS", "-Cx"),
        ("CARGO_ENCODED_RUSTFLAGS", "x"),
        ("CARGO_PROFILE_RELEASE_LTO", "true"),
        ("CARGO_TARGET_DIR", "t"),
        ("RUSTUP_TOOLCHAIN", "nightly"),
        ("CARGO_INCREMENTAL", "1"),
        ("SDKROOT", "/sdk"),
        ("CPATH", "/a:/usr/local/include"),
        ("LIBRARY_PATH", "/b:/usr/local/lib"),
    ];
    let output = builder.command(600, true).envs(given).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let seen = fs::read_to_string(builder.dir.join("env")).unwrap();
    let set: BTreeSet<&str> = seen.lines().collect();
    for kept in [
        "CARGO_HOME=/h",
        "CARGO_BUILD_JOBS=6",
        "SDKROOT=/sdk",
        "CPATH=/a:/usr/local/include",
        "LIBRARY_PATH=/b:/usr/local/lib",
    ] {
        assert!(set.contains(kept), "{kept}: {seen}");
    }
    for dropped in [
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_PROFILE_RELEASE_LTO",
        "CARGO_TARGET_DIR",
        "RUSTUP_TOOLCHAIN",
        "CARGO_INCREMENTAL",
    ] {
        assert!(
            !seen
                .lines()
                .any(|line| line.starts_with(&format!("{dropped}="))),
            "{dropped}: {seen}"
        );
    }
    let ran = Command::new("bash")
        .arg(builder.dir.join("checkout/scripts/gate-checks.sh"))
        .arg("ratchets")
        .env("LANGSPAN_GATE_CHECKS_CACHE", builder.cache())
        .envs(given)
        .output()
        .unwrap();
    let ran = String::from_utf8_lossy(&ran.stdout);
    for (name, value) in given {
        assert!(
            ran.lines().any(|line| line == format!("{name}={value}")),
            "{name}: {ran}"
        );
    }
}

#[cfg(unix)]
#[test]
fn gate_checks_build_past_its_deadline_stops_its_group_and_leaves_no_cargo() {
    use std::os::unix::process::ExitStatusExt;
    let builder = Builder::new();
    builder.variant("slow");
    let output = builder
        .command(1, true)
        .env("FAKE_CARGO_HANGS", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.signal(), Some(9), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(
            "land-gate: building tools/gate-checks passed its deadline; stopping the gate"
        ),
        "{output:?}"
    );
    assert_no_cargo(&builder);
    let key = entries(&builder.cache());
    assert_eq!(key.len(), 1, "{key:?}");
    assert!(!builder.cache().join(&key[0]).join("gate-checks").exists());
}

#[cfg(unix)]
#[test]
fn gate_checks_killed_build_step_group_leaves_no_cargo() {
    let builder = Builder::new();
    builder.variant("killed");
    let mut step = builder
        .command(600, true)
        .env("FAKE_CARGO_HANGS", "1")
        .spawn()
        .unwrap();
    support::wait_for(
        "the fake cargo to start",
        std::time::Duration::from_secs(60),
        || {
            builder
                .cargo_pid()
                .filter(|pid| alive(pid))
                .ok_or_else(|| "no cargo yet".to_owned())
        },
    );
    let group = format!("-{}", step.id());
    assert!(
        Command::new("kill")
            .args(["-KILL", "--", &group])
            .status()
            .unwrap()
            .success()
    );
    step.wait().unwrap();
    assert_no_cargo(&builder);
    let key = entries(&builder.cache());
    assert!(!builder.cache().join(&key[0]).join("gate-checks").exists());
}

#[cfg(unix)]
#[test]
fn gate_checks_build_waits_for_its_key_lock_within_its_deadline() {
    let builder = Builder::new();
    let lock = held_lock(&builder, "shared");
    let mut waiting = builder
        .command(600, true)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    killed_waiting_for_the_lock(&builder);
    assert!(
        waiting.try_wait().unwrap().is_none(),
        "the build did not wait for the lock"
    );
    fs::remove_dir_all(&lock).unwrap();
    let output = waiting.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let binary = String::from_utf8_lossy(&output.stdout);
    assert!(Path::new(binary.trim()).is_file(), "{binary}");
}

#[cfg(unix)]
#[test]
fn gate_checks_build_holds_only_its_own_key() {
    let builder = Builder::new();
    builder.variant("ready");
    let ready = builder.built(600, true);
    let _lock = held_lock(&builder, "building");
    killed_waiting_for_the_lock(&builder);
    builder.variant("ready");
    assert_eq!(builder.built(600, true), ready);
    assert!(ready.is_file());
}

#[test]
fn tests_have_no_new_raw_sleeps_or_short_wait_deadlines() {
    let output = support::gate_checks_command("test-deadlines")
        .arg("tests")
        .output()
        .unwrap();
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{report}");
    assert!(output.status.success(), "{report}");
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
