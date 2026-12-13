#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const TABLE: &str = "scripts/ratchets/file-ceilings.tsv";

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    fn new(name: &str, table: &str) -> Tree {
        let root = std::env::temp_dir().join(format!("gate-checks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("scripts/ratchets")).expect("make the tree");
        let tree = Tree(root);
        tree.write(TABLE, table);
        tree.write("Cargo.toml", "[package]\nname = \"planted\"\n");
        tree.git(&["init", "-q"]);
        tree.commit("planted base");
        tree.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        tree
    }

    fn write(&self, path: &str, text: &str) {
        let full = self.0.join(path);
        std::fs::create_dir_all(full.parent().expect("a parent")).expect("make the parent");
        std::fs::write(full, text).expect("write the file");
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?}");
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=Planted",
            "-c",
            "user.email=planted@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ]);
    }

    fn ratchets(&self, args: &[&str]) -> Output {
        Command::new(BINARY)
            .arg("ratchets")
            .args(args)
            .arg(path(&self.0))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("LANGSPAN_GATE_BASE")
            .output()
            .expect("run gate-checks ratchets")
    }

    fn table(&self) -> String {
        std::fs::read_to_string(self.0.join(TABLE)).expect("read the table")
    }
}

fn path(root: &Path) -> &str {
    root.to_str().expect("a UTF-8 temp dir")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn a_python_file_past_the_ceiling_fails_naming_every_python_file() {
    let tree = Tree::new("py-grows", "# shrink only\npython_files\t1\n");
    tree.write("scripts/old.py", "print(1)\n");
    tree.git(&["add", "scripts/old.py"]);
    let at_ceiling = tree.ratchets(&["--check"]);
    assert_eq!(at_ceiling.status.code(), Some(0), "{at_ceiling:?}");
    assert!(stdout(&at_ceiling).ends_with("ratchets: 0 failed, 0 can be tightened\n"));

    tree.write("tools/new.py", "print(2)\n");
    let grown = tree.ratchets(&["--check"]);
    assert_eq!(grown.status.code(), Some(1), "{grown:?}");
    let report = stdout(&grown);
    assert!(
        report.contains(&format!(
            "FAILED: {TABLE}: 2 Python files, ceiling 1; write new tooling in Rust"
        )),
        "{report}"
    );
    assert!(report.contains("scripts/old.py, tools/new.py"), "{report}");
}

#[test]
fn a_test_file_past_an_own_helper_ceiling_fails_naming_every_such_file() {
    let tree = Tree::new(
        "own-helpers",
        "own_git_test_files\t1\nown_git_or_hook_test_files\t2\n",
    );
    tree.write(
        "tests/support/mod.rs",
        "pub fn git() {}\npub fn hook() {}\n",
    );
    tree.write("tests/a.rs", "fn git(root: &Path) {}\n");
    tree.write("tests/b.rs", "    pub async fn hook(a: i32) {}\n");
    tree.write(
        "tests/c.rs",
        "/// names `fn git(` and `fn hook(`\nlet m = \"fn git(\";\n",
    );
    let at_ceiling = tree.ratchets(&["--check"]);
    assert_eq!(at_ceiling.status.code(), Some(0), "{at_ceiling:?}");
    assert!(
        stdout(&at_ceiling).ends_with("ratchets: 0 failed, 0 can be tightened\n"),
        "{at_ceiling:?}"
    );

    tree.write("tests/nested/d.rs", "fn git(x: &str) {}\n");
    let grown = tree.ratchets(&["--check"]);
    assert_eq!(grown.status.code(), Some(1), "{grown:?}");
    let report = stdout(&grown);
    assert!(
        report.contains(&format!(
            "FAILED: {TABLE}: 2 test files define their own `fn git(`, ceiling 1; use tests/support's `git` instead: tests/a.rs, tests/nested/d.rs\n"
        )),
        "{report}"
    );
    assert!(
        report.contains(&format!(
            "FAILED: {TABLE}: 3 test files define their own `fn git(` or `fn hook(`, ceiling 2; use tests/support's `git` or `hook_call` instead: tests/a.rs, tests/b.rs, tests/nested/d.rs\n"
        )),
        "{report}"
    );

    std::fs::remove_file(tree.0.join("tests/nested/d.rs")).expect("remove d.rs");
    std::fs::remove_file(tree.0.join("tests/b.rs")).expect("remove b.rs");
    let shrunk = tree.ratchets(&["--check"]);
    assert_eq!(shrunk.status.code(), Some(0), "{shrunk:?}");
    assert!(
        stdout(&shrunk).contains("own_git_or_hook_test_files is 1, ceiling 2"),
        "{shrunk:?}"
    );
    let tightened = Command::new(BINARY)
        .args(["ratchets", "--tighten", TABLE, "--root", path(&tree.0)])
        .output()
        .expect("run --tighten");
    assert_eq!(tightened.status.code(), Some(0), "{tightened:?}");
    assert_eq!(
        tree.table(),
        "own_git_test_files\t1\nown_git_or_hook_test_files\t1\n"
    );
}

#[test]
fn without_a_frozen_row_python_files_counts_every_python_file() {
    let tree = Tree::new("py-unsplit", "python_files\t4\n");
    tree.write("scripts/old.py", "\n");
    tree.write("benchmarks/coordination/old.py", "\n");
    tree.write("tests/fixtures/conformance/sessions_coordinator.py", "\n");
    tree.write("fuzz/corpus/graph_python/sample.py", "\n");
    let at_ceiling = tree.ratchets(&["--check"]);
    assert_eq!(at_ceiling.status.code(), Some(0), "{at_ceiling:?}");
    assert!(
        stdout(&at_ceiling).ends_with("ratchets: 0 failed, 0 can be tightened\n"),
        "{at_ceiling:?}"
    );

    tree.write("benchmarks/skills/new.py", "\n");
    let grown = tree.ratchets(&["--check"]);
    assert_eq!(grown.status.code(), Some(1), "{grown:?}");
    let report = stdout(&grown);
    assert!(
        report.contains(&format!(
            "FAILED: {TABLE}: 5 Python files, ceiling 4; write new tooling in Rust"
        )),
        "{report}"
    );
    assert!(
        report.contains("benchmarks/coordination/old.py, benchmarks/skills/new.py, fuzz/corpus/graph_python/sample.py, scripts/old.py, tests/fixtures/conformance/sessions_coordinator.py\n"),
        "{report}"
    );
}

#[test]
fn frozen_benchmark_python_has_its_own_ceiling_and_two_files_are_exempt() {
    let tree = Tree::new(
        "py-split",
        "python_files\t1\nfrozen_benchmark_python_files\t2\n",
    );
    tree.write("scripts/old.py", "\n");
    tree.write("benchmarks/coordination/old.py", "\n");
    tree.write("benchmarks/skills/history/old.py", "\n");
    tree.write("tests/fixtures/conformance/sessions_coordinator.py", "\n");
    tree.write("fuzz/corpus/graph_python/sample.py", "\n");
    let split = tree.ratchets(&["--check"]);
    assert_eq!(split.status.code(), Some(0), "{split:?}");
    assert!(
        stdout(&split).ends_with("ratchets: 0 failed, 0 can be tightened\n"),
        "{split:?}"
    );

    tree.write("benchmarks/factory/new.py", "\n");
    let runtime = tree.ratchets(&["--check"]);
    assert_eq!(runtime.status.code(), Some(1), "{runtime:?}");
    let report = stdout(&runtime);
    assert!(
        report.contains(&format!(
            "FAILED: {TABLE}: 2 Python files, ceiling 1; write new tooling in Rust"
        )),
        "{report}"
    );
    assert!(
        report.contains("benchmarks/factory/new.py, scripts/old.py\n"),
        "{report}"
    );
    assert!(
        report.ends_with("ratchets: 1 failed, 0 can be tightened\n"),
        "{report}"
    );
    std::fs::remove_file(tree.0.join("benchmarks/factory/new.py")).expect("remove the file");

    tree.write("benchmarks/coordination/new.py", "\n");
    let frozen = tree.ratchets(&["--check"]);
    assert_eq!(frozen.status.code(), Some(1), "{frozen:?}");
    let report = stdout(&frozen);
    assert!(
        report.contains(&format!(
            "FAILED: {TABLE}: 3 frozen benchmark Python files, ceiling 2; benchmarks/coordination and benchmarks/skills are frozen"
        )),
        "{report}"
    );
    assert!(
        report.ends_with("ratchets: 1 failed, 0 can be tightened\n"),
        "{report}"
    );
}

#[test]
fn ignored_and_non_python_files_do_not_count() {
    let tree = Tree::new("py-ignored", "python_files\t0\n");
    tree.write(".gitignore", "build/\n");
    tree.write("build/generated.py", "print(1)\n");
    tree.write("scripts/tool.pyc", "\n");
    tree.write("scripts/check.sh", "true\n");
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn a_deleted_python_file_tightens_the_ceiling_and_never_raises_it() {
    let tree = Tree::new("py-shrinks", "# keep me\npython_files\t3\n");
    tree.write("a.py", "\n");
    let loose = tree.ratchets(&["--check"]);
    assert_eq!(loose.status.code(), Some(0), "{loose:?}");
    assert!(
        stdout(&loose).contains(&format!(
            "improved: {TABLE}: python_files is 1, ceiling 3; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {TABLE}`"
        )),
        "{loose:?}"
    );
    let tightened = Command::new(BINARY)
        .args(["ratchets", "--tighten", TABLE, "--root", path(&tree.0)])
        .output()
        .expect("run --tighten");
    assert_eq!(tightened.status.code(), Some(0), "{tightened:?}");
    assert_eq!(tree.table(), "# keep me\npython_files\t1\n");

    tree.write("b.py", "\n");
    tree.write("c.py", "\n");
    let raised = Command::new(BINARY)
        .args(["ratchets", "--tighten", TABLE, "--root", path(&tree.0)])
        .output()
        .expect("run --tighten");
    assert_eq!(raised.status.code(), Some(0), "{raised:?}");
    assert_eq!(tree.table(), "# keep me\npython_files\t1\n");
}

#[test]
fn a_malformed_row_stops_the_check() {
    for row in [
        "python_files 3",
        "AGENTS.md:words\t3",
        "../AGENTS.md:bytes\t3",
        "/AGENTS.md:lines\t3",
        "CLAUDE.md:bytes\t-1",
    ] {
        let tree = Tree::new("malformed", &format!("{row}\n"));
        let output = tree.ratchets(&["--check"]);
        assert_eq!(output.status.code(), Some(2), "{row}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(&format!(
                "ratchets: {TABLE}:1: expected `python_files\\tN`, `frozen_benchmark_python_files\\tN`, `FILE:bytes\\tN` or `FILE:lines\\tN`"
            )),
            "{row}: {output:?}"
        );
    }
}

const PROSE: &str =
    "AGENTS.md:bytes\t12\nAGENTS.md:lines\t2\nCLAUDE.md:bytes\t5\nCLAUDE.md:lines\t1\n";

#[test]
fn root_prose_at_its_ceiling_passes() {
    let tree = Tree::new("prose-at", PROSE);
    tree.write("AGENTS.md", "# Agents\nok\n");
    tree.write("CLAUDE.md", "See.\n");
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(stdout(&output).ends_with("ratchets: 0 failed, 0 can be tightened\n"));
}

#[test]
fn root_prose_past_its_byte_or_line_ceiling_fails_naming_the_file() {
    let tree = Tree::new("prose-grows", PROSE);
    tree.write("AGENTS.md", "# Agents\nok\nmore\n");
    tree.write("CLAUDE.md", "See it\n");
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = stdout(&output);
    for failure in [
        "AGENTS.md has 17 bytes, ceiling 12",
        "AGENTS.md has 3 lines, ceiling 2",
        "CLAUDE.md has 7 bytes, ceiling 5",
    ] {
        assert!(
            report.contains(&format!("FAILED: {TABLE}: {failure}; ")),
            "{failure}: {report}"
        );
    }
    assert!(report.contains("keep it to pointers"), "{report}");
    assert!(
        report.ends_with("ratchets: 3 failed, 0 can be tightened\n"),
        "{report}"
    );
}

#[test]
fn shorter_root_prose_tightens_its_ceiling() {
    let tree = Tree::new("prose-shrinks", PROSE);
    tree.write("AGENTS.md", "# A\n");
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(stdout(&output).ends_with("ratchets: 0 failed, 4 can be tightened\n"));
    let tightened = Command::new(BINARY)
        .args(["ratchets", "--tighten", "--all", "--root", path(&tree.0)])
        .output()
        .expect("run --tighten --all");
    assert_eq!(tightened.status.code(), Some(0), "{tightened:?}");
    assert_eq!(
        tree.table(),
        "AGENTS.md:bytes\t4\nAGENTS.md:lines\t1\nCLAUDE.md:bytes\t0\nCLAUDE.md:lines\t0\n"
    );
}

const BASE_TABLE: &str = "python_files\t1\nAGENTS.md:bytes\t12\nAGENTS.md:lines\t2\n";

fn planted_base(name: &str) -> Tree {
    let tree = Tree::new(name, BASE_TABLE);
    tree.write("a.py", "\n");
    tree.write("AGENTS.md", "# Agents\nok\n");
    tree.commit("base");
    tree
}

#[test]
fn a_ceiling_raised_in_the_worktree_fails_against_head() {
    let tree = planted_base("raise-worktree");
    tree.write(
        TABLE,
        "python_files\t2\nAGENTS.md:bytes\t40\nAGENTS.md:lines\t2\n",
    );
    tree.write("b.py", "\n");
    tree.write("AGENTS.md", "# Agents\nok, and a longer line\n");
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = stdout(&output);
    for raised in [
        "python_files ceiling 2 is higher than 1 at HEAD",
        "AGENTS.md:bytes ceiling 40 is higher than 12 at HEAD",
    ] {
        assert!(
            report.contains(&format!("FAILED: {TABLE}: {raised}; ceilings only go down")),
            "{raised}: {report}"
        );
    }
    assert!(!report.contains("AGENTS.md:lines ceiling"), "{report}");
}

#[test]
fn a_ceiling_raised_in_a_commit_fails_against_the_merge_base_with_main() {
    let tree = planted_base("raise-commit");
    tree.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    tree.write(
        TABLE,
        "python_files\t2\nAGENTS.md:bytes\t12\nAGENTS.md:lines\t2\n",
    );
    tree.write("b.py", "\n");
    tree.commit("raise the Python ceiling");
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = stdout(&output);
    assert!(
        report.contains(&format!(
            "FAILED: {TABLE}: python_files ceiling 2 is higher than 1 at the merge base with refs/remotes/origin/main; ceilings only go down"
        )),
        "{report}"
    );
}

#[test]
fn a_lowered_or_new_ceiling_passes_against_the_base() {
    let tree = planted_base("lower-commit");
    tree.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    tree.write(
        TABLE,
        "python_files\t1\nAGENTS.md:bytes\t12\nAGENTS.md:lines\t2\nCLAUDE.md:bytes\t9\n",
    );
    tree.write("CLAUDE.md", "See it.\n");
    tree.commit("add a ceiling");
    tree.write(
        TABLE,
        "python_files\t1\nAGENTS.md:bytes\t12\nAGENTS.md:lines\t2\nCLAUDE.md:bytes\t8\n",
    );
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

fn fails_with(tree: &Tree, failure: &str) {
    let output = tree.ratchets(&["--check"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = stdout(&output);
    assert!(
        report.contains(&format!("FAILED: {TABLE}: {failure}")),
        "{failure}: {report}"
    );
}

#[test]
fn a_deleted_row_fails_against_head_and_the_base() {
    let tree = planted_base("delete-row");
    tree.write(TABLE, "python_files\t1\nAGENTS.md:bytes\t12\n");
    fails_with(
        &tree,
        "AGENTS.md:lines has a ceiling of 2 at HEAD and no row now; ceilings only go down: restore the row `AGENTS.md:lines\t2`, or a lower ceiling",
    );
    tree.commit("drop a row");
    fails_with(
        &tree,
        "AGENTS.md:lines has a ceiling of 2 at the merge base with refs/remotes/origin/main and no row now",
    );
}

#[test]
fn a_deleted_table_fails_against_head_and_the_base() {
    let tree = planted_base("delete-table");
    std::fs::remove_file(tree.0.join(TABLE)).expect("delete the table");
    fails_with(
        &tree,
        "missing, but HEAD has it; ceilings only go down: restore it with `git checkout HEAD -- scripts/ratchets/file-ceilings.tsv`",
    );
    tree.commit("drop the table");
    fails_with(
        &tree,
        "missing, but the merge base with refs/remotes/origin/main has it",
    );
}

#[test]
fn no_base_fails_closed_until_one_is_named() {
    let tree = planted_base("no-base");
    tree.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    fails_with(
        &tree,
        "cannot verify file ceilings: no base; set LANGSPAN_GATE_BASE or fetch the branch .langspan/land.json lands onto",
    );
    let named = Command::new(BINARY)
        .args(["ratchets", "--check", path(&tree.0)])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("LANGSPAN_GATE_BASE", "HEAD")
        .output()
        .expect("run gate-checks ratchets");
    assert_eq!(named.status.code(), Some(0), "{named:?}");
}

#[test]
fn a_committed_table_deletion_with_no_base_fails_closed() {
    let tree = planted_base("delete-table-no-base");
    tree.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    std::fs::remove_file(tree.0.join(TABLE)).expect("delete the table");
    tree.commit("drop the table");
    fails_with(
        &tree,
        "cannot verify file ceilings: no base; set LANGSPAN_GATE_BASE or fetch the branch .langspan/land.json lands onto",
    );
}

#[test]
fn a_shallow_clone_without_a_common_base_fails_closed() {
    let origin = planted_base("shallow-origin");
    origin.git(&["branch", "-M", "main"]);
    origin.git(&["checkout", "-q", "-b", "feature"]);
    origin.write("b.py", "\n");
    origin.write(
        TABLE,
        BASE_TABLE
            .replace("python_files\t1", "python_files\t2")
            .as_str(),
    );
    origin.commit("feature");
    let clone = std::env::temp_dir().join(format!("gate-checks-shallow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&clone);
    let url = format!("file://{}", path(&origin.0));
    let status = Command::new("git")
        .args([
            "clone",
            "-q",
            "--depth",
            "1",
            "--no-single-branch",
            "--branch",
            "feature",
        ])
        .arg(&url)
        .arg(&clone)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .expect("clone");
    assert!(status.success());
    let shallow = Tree(clone);
    fails_with(
        &shallow,
        "cannot verify file ceilings: no base; set LANGSPAN_GATE_BASE or fetch the branch .langspan/land.json lands onto",
    );
}
