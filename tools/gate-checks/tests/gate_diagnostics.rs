#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    fn new(name: &str) -> Tree {
        let root = std::env::temp_dir().join(format!("gate-diag-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("make tree");
        let tree = Tree(root);
        tree.write("Cargo.toml", "[package]\nname = \"x\"\n");
        tree.write("src/lib.rs", "fn ok() {}\n");
        tree
    }

    fn write(&self, rel: &str, text: &str) {
        let full = self.0.join(rel);
        std::fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        std::fs::write(full, text).expect("write");
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn commit(&self, msg: &str) {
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
            msg,
        ]);
    }

    fn run(&self, args: &[&str], base: Option<&str>) -> Output {
        let mut cmd = Command::new(BINARY);
        cmd.args(args)
            .current_dir(&self.0)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("LANGSPAN_GATE_BASE");
        if let Some(rev) = base {
            cmd.env("LANGSPAN_GATE_BASE", rev);
        }
        cmd.output().expect("run gate-checks")
    }
}

fn path_str(p: &Path) -> &str {
    p.to_str().expect("utf8 path")
}

#[test]
fn comment_ratchet_without_base_explains_missing_comparison_and_rerun_works() {
    let tree = Tree::new("comment-no-base");
    tree.write("scripts/ratchets/comments.tsv", "sh\t1\n");
    tree.write("tools/run.sh", "#!/bin/sh\n# existing\necho ok\n");
    tree.git(&["init", "-q"]);
    tree.commit("base");

    tree.write(
        "tools/run.sh",
        "#!/bin/sh\n# existing\n# added one\n# added two\necho ok\n",
    );
    tree.commit("add comments");

    let no_base = tree.run(&["ratchets", "--check", path_str(&tree.0)], None);
    assert_eq!(no_base.status.code(), Some(1), "{no_base:?}");
    let out = String::from_utf8_lossy(&no_base.stdout);
    assert!(!out.contains("most are in"), "{out}");
    assert!(out.contains("cannot identify added lines"), "{out}");
    assert!(out.contains("no base comparison"), "{out}");
    assert!(
        out.contains("LANGSPAN_GATE_BASE=HEAD~1 cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check"),
        "{out}"
    );

    let same_base = tree.run(&["ratchets", "--check", path_str(&tree.0)], Some("HEAD"));
    assert_eq!(same_base.status.code(), Some(1), "{same_base:?}");
    let out = String::from_utf8_lossy(&same_base.stdout);
    assert!(!out.contains("most are in"), "{out}");
    assert!(out.contains("cannot identify added lines"), "{out}");
    assert!(
        out.contains("no added comment lines found against HEAD or the base comparison"),
        "{out}"
    );

    let with_base = tree.run(&["ratchets", "--check", path_str(&tree.0)], Some("HEAD~1"));
    assert_eq!(with_base.status.code(), Some(1), "{with_base:?}");
    let out = String::from_utf8_lossy(&with_base.stdout);
    assert!(out.contains("in tools/run.sh:3, tools/run.sh:4"), "{out}");
}

#[test]
fn common_tighten_tsv_errors_report_file_line_shape_and_tabs() {
    for (name, content) in [
        ("spaces", "# header\nsrc/a.rs 1\n"),
        ("extra-tab", "# header\nsrc/a.rs\t1\textra\n"),
        ("vtab", "# header\nsrc/a.rs\x0bmore\t1\n"),
    ] {
        let tree = Tree::new(&format!("common-{name}"));
        tree.write("src/a.rs", "fn a() {}\n");
        tree.write("scripts/ratchets/stdout.tsv", content);
        let out = tree.run(
            &[
                "ratchets",
                "--tighten",
                "scripts/ratchets/stdout.tsv",
                "--root",
                path_str(&tree.0),
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(2), "{name}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!err.contains("values to unpack"), "{name}: {err}");
        assert!(
            err.contains("scripts/ratchets/stdout.tsv:2:"),
            "{name}: {err}"
        );
        assert!(err.contains("`PATH\\tN`"), "{name}: {err}");
        assert!(err.contains("tab"), "{name}: {err}");
    }
}

#[test]
fn registry_reader_rejects_removed_check_rule_calls_and_reports_tsv_shape() {
    let tree = Tree::new("registry-removed");
    tree.write(
        "scripts/ratchets/registries.tsv",
        "# header\nscripts/ratchets.py\tcheck_rule_calls\t2\n",
    );
    let out = tree.run(&["ratchets", "--check", path_str(&tree.0)], None);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("check_rule_calls, "), "{err}");
    assert!(err.contains("scripts/ratchets/registries.tsv:2:"), "{err}");
    assert!(err.contains("`PATH\\tMETRIC\\tN`"), "{err}");
    assert!(err.contains("tab"), "{err}");

    for (name, content) in [
        ("spaces", "# header\nsrc/mcp.rs mcp_tool_names 2\n"),
        (
            "extra-tab",
            "# header\nsrc/mcp.rs\tmcp_tool_names\t2\textra\n",
        ),
    ] {
        let tree = Tree::new(&format!("registry-{name}"));
        tree.write("src/mcp.rs", "const A: &str = \"langspan_status\";\n");
        tree.write("scripts/ratchets/registries.tsv", content);
        let out = tree.run(
            &[
                "ratchets",
                "--tighten",
                "scripts/ratchets/registries.tsv",
                "--root",
                path_str(&tree.0),
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(2), "{name}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!err.contains("values to unpack"), "{name}: {err}");
        assert!(
            err.contains("scripts/ratchets/registries.tsv:2:"),
            "{name}: {err}"
        );
        assert!(err.contains("`PATH\\tMETRIC\\tN`"), "{name}: {err}");
        assert!(err.contains("tab"), "{name}: {err}");
    }
}

#[test]
fn restricted_reader_tsv_errors_report_file_line_shape_and_tabs() {
    for (name, content) in [
        ("spaces", "sleep\tsrc/a.rs\t1\nsleep src/b.rs 1\n"),
        (
            "extra-tab",
            "sleep\tsrc/a.rs\t1\nsleep\tsrc/b.rs\t1\textra\n",
        ),
        ("vtab", "sleep\tsrc/a.rs\t1\nsleep\tsrc/b.rs\x0bmore\t1\n"),
    ] {
        let tree = Tree::new(&format!("restricted-{name}"));
        tree.write("src/a.rs", "fn a() {}\n");
        tree.write("src/b.rs", "fn b() {}\n");
        tree.write("scripts/ratchets/restricted-apis.tsv", content);
        let out = tree.run(
            &[
                "ratchets",
                "--tighten",
                "scripts/ratchets/restricted-apis.tsv",
                "--root",
                path_str(&tree.0),
            ],
            None,
        );
        assert_eq!(out.status.code(), Some(2), "{name}: {out:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!err.contains("values to unpack"), "{name}: {err}");
        assert!(
            err.contains("scripts/ratchets/restricted-apis.tsv:2:"),
            "{name}: {err}"
        );
        assert!(err.contains("`API\\tPATH\\tN`"), "{name}: {err}");
        assert!(err.contains("tab"), "{name}: {err}");
    }
}

#[test]
fn both_nextest_callers_handle_comments_reordered_keys_and_binary_regexes() {
    let config = "\
# leading comment
[profile.default] # profile comment
slow-timeout = { terminate-after = 3, period = \"60s\" } # reordered inline table

[[profile.default.overrides]] # override comment
slow-timeout = { terminate-after = 1, period = \"5s\" } # slow-timeout before filter
filter = \"binary(/^(mcp|docs)$/) & test(=slow_case)\" # binary regex + test filter

[[profile.default.overrides]]
slow-timeout = { terminate-after = 1, period = \"10s\" }
filter = \"binary(/^(solo)$/)\" # standalone binary regex
";
    let tree = Tree::new("shared-nextest");
    tree.write(".config/nextest.toml", config);
    tree.write(
        "tests/mcp.rs",
        "#[test]\nfn slow_case() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n\n#[test]\nfn plain() {\n    assert_eq!(1, 1);\n}\n",
    );
    tree.write(
        "tests/solo.rs",
        "#[test]\nfn run() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n",
    );
    tree.write(
        "tests/other.rs",
        "#[test]\nfn slow_case() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n",
    );

    let budgets = tree.run(&["test-budgets", "tests"], None);
    assert_eq!(budgets.status.code(), Some(1), "{budgets:?}");
    let stderr = String::from_utf8_lossy(&budgets.stderr);
    assert!(
        stderr.contains(
            "tests/mcp.rs:3: slow_case: a 30 s limit, but nextest kills it at 5 s (5 s x 1)"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "tests/solo.rs:3: run: a 30 s limit, but nextest kills it at 10 s (10 s x 1)"
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("tests/other.rs"), "{stderr}");

    tree.git(&["init", "-q"]);
    tree.commit("base");
    tree.git(&["tag", "base"]);

    tree.write(
        "tests/mcp.rs",
        "#[test]\nfn fast_case() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n\n#[test]\nfn plain() {\n    assert_eq!(1, 1);\n}\n",
    );
    tree.commit("rename filtered test");

    let ti = tree.run(&["test-integrity", "diff", "--base", "base"], None);
    assert_eq!(ti.status.code(), Some(1), "{ti:?}");
    let stdout = String::from_utf8_lossy(&ti.stdout);
    assert!(
        stdout.contains("renamed test in tests/mcp.rs matches a name filter in .config/nextest.toml: slow_case -> fast_case"),
        "{stdout}"
    );

    let solo = Tree::new("shared-nextest-solo");
    solo.write(".config/nextest.toml", config);
    solo.write(
        "tests/solo.rs",
        "#[test]\nfn old_plain() {\n    assert_eq!(1, 1);\n}\n",
    );
    solo.git(&["init", "-q"]);
    solo.commit("base");
    solo.git(&["tag", "base"]);
    solo.write(
        "tests/solo.rs",
        "#[test]\nfn new_plain() {\n    assert_eq!(1, 1);\n}\n",
    );
    solo.commit("rename unfiltered test");
    let ti_clean = solo.run(&["test-integrity", "diff", "--base", "base"], None);
    assert_eq!(ti_clean.status.code(), Some(0), "{ti_clean:?}");
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

#[test]
fn nextest_crlf_comments_work_for_both_callers() {
    let config = "# CI\r\n\
[profile.default] # default\r\n\
slow-timeout = { terminate-after = 3, period = \"60s\" } # reordered\r\n\
\r\n\
[[profile.default.overrides]] # first\r\n\
slow-timeout = { terminate-after = 1, period = \"5s\" } # tight\r\n\
filter = \"binary(/^(mcp|docs)$/) & test(=slow_case)\" # binary regex\r\n";

    let tree = Tree::new("nextest-crlf");
    tree.write(".config/nextest.toml", config);
    tree.write(
        "tests/mcp.rs",
        "#[test]\nfn slow_case() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n",
    );

    let budgets = tree.run(&["test-budgets", "tests"], None);
    assert_eq!(budgets.status.code(), Some(1), "{budgets:?}");
    let stderr = String::from_utf8_lossy(&budgets.stderr);
    assert!(!stderr.contains("can't read line"), "{stderr}");
    assert!(
        stderr.contains(
            "tests/mcp.rs:3: slow_case: a 30 s limit, but nextest kills it at 5 s (5 s x 1)"
        ),
        "{stderr}"
    );

    tree.git(&["init", "-q"]);
    tree.commit("base");
    tree.git(&["tag", "base"]);
    tree.write(
        "tests/mcp.rs",
        "#[test]\nfn fast_case() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n",
    );
    tree.commit("rename filtered test");

    let ti = tree.run(&["test-integrity", "diff", "--base", "base"], None);
    assert_eq!(ti.status.code(), Some(1), "{ti:?}");
    let stdout = String::from_utf8_lossy(&ti.stdout);
    assert!(
        stdout.contains("renamed test in tests/mcp.rs matches a name filter in .config/nextest.toml: slow_case -> fast_case"),
        "{stdout}"
    );
}

#[test]
fn comment_ratchet_shallow_checkout_gives_fetch_and_rerun_path() {
    let origin = Tree::new("comment-shallow-origin");
    origin.write("scripts/ratchets/comments.tsv", "sh\t1\n");
    origin.write("tools/run.sh", "#!/bin/sh\n# existing\necho ok\n");
    origin.git(&["init", "-q", "-b", "main"]);
    origin.commit("base");

    origin.git(&["checkout", "-q", "-b", "feature"]);
    origin.write(
        "tools/run.sh",
        "#!/bin/sh\n# existing\n# added one\n# added two\necho ok\n",
    );
    origin.commit("add comments");
    origin.git(&["checkout", "-q", "main"]);

    let url = format!("file://{}", path_str(&origin.0));

    let shallow_branch =
        Tree(std::env::temp_dir().join(format!("gate-diag-shallow-branch-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&shallow_branch.0);
    run_git(
        &origin.0,
        &[
            "clone",
            "-q",
            "--depth=1",
            "--branch",
            "feature",
            &url,
            path_str(&shallow_branch.0),
        ],
    );

    let first = shallow_branch.run(&["ratchets", "--check", path_str(&shallow_branch.0)], None);
    assert_eq!(first.status.code(), Some(1), "{first:?}");
    let out = String::from_utf8_lossy(&first.stdout);
    assert!(out.contains("cannot identify added lines"), "{out}");
    assert!(out.contains("shallow"), "{out}");
    assert!(out.contains("git fetch --deepen=1"), "{out}");

    shallow_branch.git(&["fetch", "-q", "--deepen=1"]);
    let rerun = shallow_branch.run(
        &["ratchets", "--check", path_str(&shallow_branch.0)],
        Some("HEAD~1"),
    );
    assert_eq!(rerun.status.code(), Some(1), "{rerun:?}");
    let out = String::from_utf8_lossy(&rerun.stdout);
    assert!(out.contains("in tools/run.sh:3, tools/run.sh:4"), "{out}");

    let detached = Tree(
        std::env::temp_dir().join(format!("gate-diag-shallow-detached-{}", std::process::id())),
    );
    let _ = std::fs::remove_dir_all(&detached.0);
    std::fs::create_dir_all(&detached.0).expect("mkdir detached");
    detached.git(&["init", "-q"]);
    detached.git(&["remote", "add", "origin", &url]);
    detached.git(&["fetch", "-q", "--depth=1", "origin", "feature"]);
    detached.git(&["checkout", "-q", "--detach", "FETCH_HEAD"]);

    let no_ref = detached.run(&["ratchets", "--check", path_str(&detached.0)], None);
    assert_eq!(no_ref.status.code(), Some(1), "{no_ref:?}");
    let out = String::from_utf8_lossy(&no_ref.stdout);
    assert!(out.contains("cannot identify added lines"), "{out}");
    assert!(out.contains("shallow"), "{out}");
    assert!(out.contains("git fetch origin main"), "{out}");

    detached.git(&["fetch", "-q", "origin", "main"]);
    let with_fetch_head = detached.run(
        &["ratchets", "--check", path_str(&detached.0)],
        Some("FETCH_HEAD"),
    );
    assert_eq!(
        with_fetch_head.status.code(),
        Some(1),
        "{with_fetch_head:?}"
    );
    let out = String::from_utf8_lossy(&with_fetch_head.stdout);
    assert!(out.contains("in tools/run.sh:3, tools/run.sh:4"), "{out}");
}

#[test]
fn explicit_gate_base_ignores_stale_fallback_refs() {
    let tree = Tree::new("comment-explicit-base");
    tree.write("scripts/ratchets/comments.tsv", "sh\t0\n");
    tree.write("tools/run.sh", "#!/bin/sh\necho ok\n");
    tree.git(&["init", "-q", "-b", "main"]);
    tree.commit("stale base");
    tree.git(&["update-ref", "refs/langspan/land/origin/main", "HEAD"]);
    tree.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);

    tree.write("tools/run.sh", "#!/bin/sh\n# parent comment\necho ok\n");
    tree.commit("parent");

    tree.write(
        "tools/run.sh",
        "#!/bin/sh\n# parent comment\n# child comment\necho ok\n",
    );
    tree.commit("child");

    let out = tree.run(&["ratchets", "--check", path_str(&tree.0)], Some("HEAD~1"));
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("in tools/run.sh:3."), "{stdout}");
    assert!(!stdout.contains("tools/run.sh:2"), "{stdout}");
}

#[test]
fn tighten_matches_check_physical_row_boundaries_and_keeps_rejected_tables_unchanged() {
    let common_raw = "src/a.rs\t1\x0bsrc/b.rs\t2\n";
    let common_tree = Tree::new("common-vtab-two-rows");
    common_tree.write("src/a.rs", "fn a() {}\n");
    common_tree.write("src/b.rs", "fn b() {}\n");
    common_tree.write("scripts/ratchets/stdout.tsv", common_raw);

    let check = common_tree.run(&["ratchets", "--check", path_str(&common_tree.0)], None);
    assert_eq!(check.status.code(), Some(2), "{check:?}");

    let tighten = common_tree.run(
        &[
            "ratchets",
            "--tighten",
            "scripts/ratchets/stdout.tsv",
            "--root",
            path_str(&common_tree.0),
        ],
        None,
    );
    assert_eq!(tighten.status.code(), Some(2), "{tighten:?}");
    let err = String::from_utf8_lossy(&tighten.stderr);
    assert!(!err.contains("values to unpack"), "{err}");
    assert!(err.contains("scripts/ratchets/stdout.tsv:1:"), "{err}");
    assert!(err.contains("`PATH\\tN`"), "{err}");
    assert!(err.contains("tab"), "{err}");
    let after =
        std::fs::read(common_tree.0.join("scripts/ratchets/stdout.tsv")).expect("read stdout.tsv");
    assert_eq!(after, common_raw.as_bytes());

    let restricted_raw = "sleep\tsrc/a.rs\t1\x0bsleep\tsrc/b.rs\t1\n";
    let restricted_tree = Tree::new("restricted-vtab-two-rows");
    restricted_tree.write("src/a.rs", "fn a() {}\n");
    restricted_tree.write("src/b.rs", "fn b() {}\n");
    restricted_tree.write("scripts/ratchets/restricted-apis.tsv", restricted_raw);

    let check = restricted_tree.run(&["ratchets", "--check", path_str(&restricted_tree.0)], None);
    assert_eq!(check.status.code(), Some(2), "{check:?}");

    let tighten = restricted_tree.run(
        &[
            "ratchets",
            "--tighten",
            "scripts/ratchets/restricted-apis.tsv",
            "--root",
            path_str(&restricted_tree.0),
        ],
        None,
    );
    assert_eq!(tighten.status.code(), Some(2), "{tighten:?}");
    let err = String::from_utf8_lossy(&tighten.stderr);
    assert!(!err.contains("values to unpack"), "{err}");
    assert!(
        err.contains("scripts/ratchets/restricted-apis.tsv:1:"),
        "{err}"
    );
    assert!(err.contains("`API\\tPATH\\tN`"), "{err}");
    assert!(err.contains("tab"), "{err}");
    let after = std::fs::read(
        restricted_tree
            .0
            .join("scripts/ratchets/restricted-apis.tsv"),
    )
    .expect("read restricted-apis.tsv");
    assert_eq!(after, restricted_raw.as_bytes());
}
