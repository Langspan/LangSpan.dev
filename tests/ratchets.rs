//! The architecture ratchets (docs/development-process.md#ratchets): file
//! size, function length, module dependencies and public surface may not
//! grow past `scripts/ratchets/baseline/`. Needs `python3` 3.9 or later on
//! `PATH`, like the benchmark harness tests.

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

#[test]
fn no_ratchet_grows_past_its_baseline() {
    let (passed, report) = python(&["scripts/ratchets.py", "--check", "."]);
    eprintln!("{report}");
    assert!(passed, "{report}");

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

/// A second reading of the namespaces, independent of the Python lexer: the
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

#[test]
fn the_ratchet_checker_passes_its_own_tests() {
    let (passed, report) = python(&[
        "-m",
        "unittest",
        "discover",
        "-s",
        "scripts/ratchets",
        "-p",
        "test_*.py",
    ]);
    eprintln!("{report}");
    assert!(passed, "{report}");
    // Python before 3.12 passes a run that found no tests.
    assert!(!report.contains("Ran 0 tests"), "{report}");
}

fn gate_checks_suite(filter: &str, classes: &[(&str, usize)]) {
    let (passed, report) = python(&[
        "-m",
        "unittest",
        "discover",
        "-v",
        "-s",
        "scripts/ratchets",
        "-p",
        "parity_gate_checks.py",
        "-k",
        filter,
    ]);
    eprintln!("{report}");
    assert!(passed, "{report}");
    let total: usize = classes.iter().map(|c| c.1).sum();
    assert!(report.contains(&format!("Ran {total} tests")), "{report}");
    for (class, count) in classes {
        let ran = report
            .matches(&format!("(parity_gate_checks.{class}"))
            .count();
        assert_eq!(ran, *count, "{class}: {report}");
    }
}

#[test]
fn gate_checks_matches_the_python_ratchets_and_content_check() {
    gate_checks_suite("Parity", &[("GateChecksParity", 6), ("ContentParity", 5)]);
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

#[test]
fn gate_checks_builds_and_caches_its_binary_safely() {
    gate_checks_suite("GateChecksBuild", &[("GateChecksBuild", 6)]);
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
