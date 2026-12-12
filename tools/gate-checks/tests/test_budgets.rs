#![cfg(unix)]

use std::path::PathBuf;

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const DEFAULT: &str = "[profile.default]\nslow-timeout = { period = \"60s\", terminate-after = 3 }\n";

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    fn new(name: &str, nextest: &str) -> Tree {
        let root =
            std::env::temp_dir().join(format!("test-budgets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tests")).unwrap();
        let tree = Tree(root);
        tree.write(".config/nextest.toml", nextest);
        tree.write("Cargo.toml", "[package]\nname = \"x\"\n");
        tree
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn lint(&self) -> (i32, String) {
        self.lint_dirs(&["tests"])
    }

    fn lint_dirs(&self, dirs: &[&str]) -> (i32, String) {
        let output = std::process::Command::new(BINARY)
            .arg("test-budgets")
            .args(dirs)
            .current_dir(&self.0)
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    }
}

#[test]
fn a_cli_deadline_under_the_slow_period_fails_and_zero_or_the_period_passes() {
    let tree = Tree::new("cli", DEFAULT);
    tree.write(
        "tests/integrity.rs",
        "#[test]\nfn parses() {\n    run(&[\"diff\", \"--deadline\", \"3.0\"]);\n}\n\n#[test]\nfn misses() {\n    run(&[\"diff\", \"--deadline\", \"0\"]);\n}\n\n#[test]\nfn finishes() {\n    run(&[\"diff\", \"--deadline\", \"60\"]);\n}\n",
    );
    let (code, out) = tree.lint();
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out.lines().filter(|line| line.starts_with("tests/")).collect::<Vec<_>>(),
        vec![
            "tests/integrity.rs:3: parses: --deadline 3.0 s is under the 60 s slow-timeout period a loaded runner may need; pass at least 60, or 0 to test a missed deadline"
        ]
    );
}

#[test]
fn a_hang_guard_longer_than_the_kill_fails_naming_both_limits() {
    let tree = Tree::new("hang", DEFAULT);
    tree.write(
        "tests/starts.rs",
        "const START_HANG: Duration = Duration::from_secs(300);\n\n#[test]\nfn starts() {\n    let deadline = Instant::now() + Duration::from_secs(240);\n    let old = SystemTime::now() - Duration::from_secs(7200);\n    let far = Instant::now() + Duration::from_secs(3600);\n    wait_for(\"ready\", Duration::from_secs(170), || true);\n}\n",
    );
    let (code, out) = tree.lint();
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out.lines().filter(|line| line.starts_with("tests/")).collect::<Vec<_>>(),
        vec![
            "tests/starts.rs:1: starts: a 300 s limit, but nextest kills it at 180 s (60 s x 3); lower the limit or give the test a nextest override that allows it",
            "tests/starts.rs:5: starts: a 240 s limit, but nextest kills it at 180 s (60 s x 3); lower the limit or give the test a nextest override that allows it",
        ]
    );
}

#[test]
fn a_helper_given_seconds_past_the_kill_fails_until_an_override_allows_them() {
    let helper = "struct B;\nimpl B {\n    fn command(&self, seconds: u64, fake: bool) -> u64 {\n        seconds\n    }\n}\n\n#[test]\nfn slow_build() {\n    B.command(600, false);\n    B.command(30, true);\n}\n\n#[test]\nfn sentinel() {\n    B.command(\n        // INVARIANT: never reached: the fake exits at once\n        900,\n        true,\n    );\n}\n";
    let tree = Tree::new("helper", DEFAULT);
    tree.write("tests/ratchets.rs", helper);
    let (code, out) = tree.lint();
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("tests/ratchets.rs:10: slow_build: a 600 s limit, but nextest kills it at 180 s (60 s x 3)"),
        "{out}"
    );
    assert!(!out.contains("ratchets.rs:11"), "{out}");
    assert!(!out.contains("sentinel"), "{out}");

    let allowed = Tree::new(
        "helper-override",
        &format!("{DEFAULT}\n[[profile.default.overrides]]\nfilter = \"binary(=ratchets) & test(=slow_build)\"\nslow-timeout = {{ period = \"120s\", terminate-after = 6 }}\n"),
    );
    allowed.write("tests/ratchets.rs", helper);
    let (code, out) = allowed.lint();
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_binary_override_and_an_invariant_note_allow_a_longer_limit() {
    let tree = Tree::new(
        "binary",
        &format!("{DEFAULT}\n[[profile.default.overrides]]\nfilter = \"binary(benchmark_harness) | binary(=claude_push)\"\nslow-timeout = {{ period = \"120s\", terminate-after = 4 }}\n"),
    );
    tree.write(
        "tests/benchmark_harness.rs",
        "const RUN_LIMIT: Duration = Duration::from_secs(400);\n",
    );
    tree.write(
        "tests/live/claude_push.rs",
        "#[test]\nfn reaches() {\n    wait_until(\"ready\", Duration::from_secs(330), || true);\n}\n",
    );
    tree.write(
        "Cargo.toml",
        "[package]\nname = \"x\"\n\n[[test]]\nname = \"claude_push\"\npath = \"tests/live/claude_push.rs\"\n",
    );
    tree.write(
        "tests/other.rs",
        "// INVARIANT: the test asserts this limit is never reached\nconst NEVER_TIMEOUT: Duration = Duration::from_secs(400);\n",
    );
    tree.write(
        "tests/remote/freshness.rs",
        "const WAIT_LIMIT: Duration = Duration::from_secs(181);\n",
    );
    let (code, out) = tree.lint();
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out.lines().filter(|line| line.starts_with("tests/")).collect::<Vec<_>>(),
        vec![
            "tests/remote/freshness.rs:1: remote: a 181 s limit, but nextest kills it at 180 s (60 s x 3); lower the limit or give the test a nextest override that allows it"
        ]
    );
}

#[test]
fn an_override_with_a_filter_it_cannot_read_fails_closed() {
    let tree = Tree::new(
        "unreadable",
        &format!("{DEFAULT}\n[[profile.default.overrides]]\nfilter = \"package(x) | kind(lib)\"\nslow-timeout = {{ period = \"10s\", terminate-after = 1 }}\n"),
    );
    tree.write("tests/x.rs", "#[test]\nfn a() {}\n");
    let (code, out) = tree.lint();
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("test-budgets: can't tell which tests the override filter \"package(x) | kind(lib)\" covers"),
        "{out}"
    );
}

#[test]
fn a_clean_tree_reports_what_it_checked() {
    let tree = Tree::new("clean", DEFAULT);
    tree.write(
        "tests/x.rs",
        "#[test]\nfn a() {\n    wait_for(\"x\", Duration::from_secs(60), || true);\n}\n",
    );
    let (code, out) = tree.lint();
    assert_eq!(code, 0, "{out}");
    assert_eq!(out, "test-budgets: every test time limit in tests fits nextest's budget\n");
}

fn findings(out: &str) -> Vec<&str> {
    out.lines().filter(|line| line.starts_with("tests/")).collect()
}

fn with_override(filter_line: &str) -> String {
    format!("{DEFAULT}\n[[profile.default.overrides]]\n{filter_line}\n")
}

#[test]
fn an_override_is_read_whatever_its_comments_or_key_order() {
    let tree = Tree::new(
        "toml",
        &with_override(
            "filter = \"binary(=mcp)\" # all mcp tests\nslow-timeout = { terminate-after = 1, period = \"5s\" } # short",
        ),
    );
    tree.write(
        "tests/mcp.rs",
        "const START_HANG: Duration = Duration::from_secs(150);\n",
    );
    let (code, out) = tree.lint();
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        findings(&out),
        ["tests/mcp.rs:1: mcp: a 150 s limit, but nextest kills it at 5 s (5 s x 1); lower the limit or give the test a nextest override that allows it"]
    );
}

#[test]
fn binary_regexes_match_and_a_binary_id_names_its_package() {
    for (filter, flagged) in [
        ("filter = \"binary(/^(mcp)$/)\"", true),
        ("filter = \"binary_id(=x::mcp)\"", true),
        ("filter = \"binary_id(=other::mcp)\"", false),
    ] {
        let tree = Tree::new(
            "binary-matchers",
            &with_override(&format!(
                "{filter}\nslow-timeout = {{ period = \"5s\", terminate-after = 1 }}"
            )),
        );
        tree.write(
            "tests/mcp.rs",
            "const START_HANG: Duration = Duration::from_secs(150);\n",
        );
        let (code, out) = tree.lint();
        assert_eq!(code, i32::from(flagged), "{filter}: {out}");
    }
}

#[test]
fn a_test_override_matches_the_module_qualified_name_and_async_tests_count() {
    let tree = Tree::new(
        "modules",
        &with_override(
            "filter = \"test(=freshness::check)\"\nslow-timeout = { period = \"5s\", terminate-after = 2 }",
        ),
    );
    tree.write(
        "tests/remote.rs",
        "#[path = \"remote/freshness.rs\"]\nmod freshness;\n",
    );
    tree.write(
        "tests/remote/freshness.rs",
        "#[tokio::test]\nasync fn check() {\n    wait_for(\"x\", Duration::from_secs(60), || true);\n}\n",
    );
    let (code, out) = tree.lint_dirs(&["./tests"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        findings(&out),
        ["tests/remote/freshness.rs:3: freshness::check: a 60 s limit, but nextest kills it at 10 s (5 s x 2); lower the limit or give the test a nextest override that allows it"]
    );
}

#[test]
fn deadlines_in_comments_and_noted_values_pass_and_exact_kill_limits_fail() {
    let tree = Tree::new("edges", DEFAULT);
    tree.write(
        "tests/x.rs",
        "#[test]\nfn a() {\n    /* \"--deadline\", \"3\" */\n    run(&[\n        \"--deadline\",\n        // INVARIANT: this run is meant to miss its deadline\n        \"3\",\n    ]);\n    rx.recv_timeout(Duration::from_micros(180_000_000));\n}\n",
    );
    tree.write(
        "tests/y.rs",
        "struct A;\nimpl A {\n    fn run(&self, seconds: u64) {}\n}\nstruct B;\nimpl B {\n    fn run(&self, count: u64) {}\n}\n\n#[test]\nfn b() {\n    B.run(300);\n}\n",
    );
    tree.write(
        "tests/z.rs",
        "fn finish(child: &mut Child, limit: Duration) -> bool {\n    true\n}\n\n#[test]\nfn c() {\n    finish(&mut child, Duration::from_secs(300));\n}\n",
    );
    let (code, out) = tree.lint();
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        findings(&out),
        [
            "tests/x.rs:9: a: a 180 s limit, but nextest kills it at 180 s (60 s x 3); lower the limit or give the test a nextest override that allows it",
            "tests/z.rs:7: c: a 300 s limit, but nextest kills it at 180 s (60 s x 3); lower the limit or give the test a nextest override that allows it",
        ]
    );
}

#[test]
fn a_platform_override_or_a_missing_directory_fails_closed() {
    let tree = Tree::new(
        "platform",
        &with_override(
            "platform = \"cfg(windows)\"\nfilter = \"binary(=x)\"\nslow-timeout = { period = \"5s\", terminate-after = 1 }",
        ),
    );
    tree.write("tests/x.rs", "#[test]\nfn a() {}\n");
    let (code, out) = tree.lint();
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("platform condition"), "{out}");

    let tree = Tree::new("missing", DEFAULT);
    let (code, out) = tree.lint_dirs(&["tests", "no-such-dir"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("no-such-dir is not a directory"), "{out}");
}
