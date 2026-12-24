#![cfg(unix)]

use std::path::PathBuf;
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

    fn run(&self, args: &[&str]) -> Output {
        Command::new(BINARY)
            .args(args)
            .current_dir(&self.0)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("LANGSPAN_GATE_BASE")
            .output()
            .expect("run gate-checks")
    }
}

#[test]
fn test_integrity_handles_nextest_comments_reordered_keys_and_binary_regexes() {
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

    tree.git(&["init", "-q"]);
    tree.commit("base");
    tree.git(&["tag", "base"]);

    tree.write(
        "tests/mcp.rs",
        "#[test]\nfn fast_case() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n\n#[test]\nfn plain() {\n    assert_eq!(1, 1);\n}\n",
    );
    tree.commit("rename filtered test");

    let ti = tree.run(&["test-integrity", "diff", "--base", "base"]);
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
    let ti_clean = solo.run(&["test-integrity", "diff", "--base", "base"]);
    assert_eq!(ti_clean.status.code(), Some(0), "{ti_clean:?}");
}

#[test]
fn nextest_crlf_comments_work() {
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

    tree.git(&["init", "-q"]);
    tree.commit("base");
    tree.git(&["tag", "base"]);
    tree.write(
        "tests/mcp.rs",
        "#[test]\nfn fast_case() {\n    let timeout = Duration::from_secs(30);\n    assert_eq!(1, 1);\n}\n",
    );
    tree.commit("rename filtered test");

    let ti = tree.run(&["test-integrity", "diff", "--base", "base"]);
    assert_eq!(ti.status.code(), Some(1), "{ti:?}");
    let stdout = String::from_utf8_lossy(&ti.stdout);
    assert!(
        stdout.contains("renamed test in tests/mcp.rs matches a name filter in .config/nextest.toml: slow_case -> fast_case"),
        "{stdout}"
    );
}
