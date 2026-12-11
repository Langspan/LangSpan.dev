#![cfg(unix)]

use std::path::PathBuf;
use std::process::Output;

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    fn new(name: &str) -> Tree {
        let root =
            std::env::temp_dir().join(format!("test-deadlines-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tests")).unwrap();
        let tree = Tree(root);
        tree.write("allowlist.tsv", "");
        tree
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn lint(&self, extra: &[&str]) -> (i32, String, String) {
        let output: Output = std::process::Command::new(BINARY)
            .args(["test-deadlines", "tests", "--allowlist"])
            .arg(self.0.join("allowlist.tsv"))
            .args(extra)
            .current_dir(&self.0)
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
}

fn lines(text: &str) -> Vec<&str> {
    text.trim().lines().collect()
}

#[test]
fn flags_raw_sleeps_with_one_line_stderr_hint() {
    let tree = Tree::new("raw");
    tree.write(
        "tests/x.rs",
        "fn a() {\n    std::thread::sleep(Duration::from_millis(50));\n}\n",
    );
    let (code, _, err) = tree.lint(&[]);
    assert_eq!(code, 1);
    assert_eq!(
        lines(&err),
        vec![
            "tests/x.rs:2: raw sleep in a test; wait on the real signal with support::wait_for(...) (or mark a deliberate short-timeout test with // INVARIANT: why)"
        ]
    );
}

#[test]
fn flags_tokio_and_bare_sleep() {
    let tree = Tree::new("tokio");
    tree.write(
        "tests/async_t.rs",
        "async fn a() {\n    tokio::time::sleep(Duration::from_millis(10)).await;\n    sleep(Duration::from_secs(1)).await;\n}\n",
    );
    let (code, _, err) = tree.lint(&[]);
    assert_eq!(code, 1);
    let found = lines(&err);
    assert_eq!(found.len(), 2, "{err}");
    assert!(
        found[0].starts_with("tests/async_t.rs:2: raw sleep"),
        "{err}"
    );
    assert!(
        found[1].starts_with("tests/async_t.rs:3: raw sleep"),
        "{err}"
    );
}

#[test]
fn exempts_tests_support_helpers() {
    let tree = Tree::new("support");
    tree.write(
        "tests/support/mod.rs",
        "pub fn wait() {\n    let d = Instant::now() + Duration::from_secs(1);\n    std::thread::sleep(Duration::from_millis(20));\n}\n",
    );
    let (code, out, err) = tree.lint(&[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "test-deadlines: 0 allowlisted violation(s) in tests, as allowlist.tsv allows\n"
    );
}

#[test]
fn invariant_exemption_requires_a_reason() {
    let tree = Tree::new("invariant");
    tree.write(
        "tests/exempt.rs",
        "fn a() {\n    // INVARIANT: asserts 50 ms production timeout fires\n    std::thread::sleep(Duration::from_millis(50));\n    sleep(Duration::from_millis(10)); // INVARIANT: exercises retry window\n    // INVARIANT: asserts short wait panics on live pid\n    support::wait_until(\n        \"never\",\n        Duration::from_millis(50),\n        || false,\n    );\n}\n",
    );
    let (code, _, err) = tree.lint(&[]);
    assert_eq!(code, 0, "{err}");

    tree.write(
        "tests/no_reason.rs",
        "fn a() {\n    // INVARIANT:\n    std::thread::sleep(Duration::from_millis(50));\n}\n",
    );
    let (code, _, err) = tree.lint(&[]);
    assert_eq!(code, 1);
    assert!(err.contains("tests/no_reason.rs:3: raw sleep"), "{err}");
    assert_eq!(lines(&err).len(), 1, "{err}");
}

#[test]
fn flags_short_wait_poll_and_loop_deadlines_under_five_seconds() {
    let tree = Tree::new("short");
    tree.write(
        "tests/short.rs",
        "fn a() {\n    support::wait_for(\"ready\", Duration::from_millis(4999), || Ok(()));\n    support::poll_until(\"done\", Duration::from_secs(4), || true);\n    let deadline = Instant::now() + Duration::from_secs(2);\n    while started.elapsed() < Duration::from_millis(500) {}\n    support::settles(\"burst\", Duration::from_millis(200), Duration::from_secs(3), || 1);\n    let _ = rx.recv_timeout(Duration::from_millis(250));\n}\n",
    );
    let (code, _, err) = tree.lint(&[]);
    assert_eq!(code, 1);
    let found = lines(&err);
    assert_eq!(found.len(), 6, "{err}");
    for (line, detail) in [
        (2, "Duration::from_millis(4999)"),
        (3, "Duration::from_secs(4)"),
        (4, "Duration::from_secs(2)"),
        (5, "Duration::from_millis(500)"),
        (6, "Duration::from_secs(3)"),
        (7, "Duration::from_millis(250)"),
    ] {
        let expected = format!(
            "tests/short.rs:{line}: short wait/poll ceiling ({detail}) under 5 s; wait on the real signal with support::wait_for(...) using >= 5 s (or mark a deliberate short-timeout test with // INVARIANT: why)"
        );
        assert!(found.contains(&expected.as_str()), "{expected}: {err}");
    }
}

#[test]
fn allows_five_seconds_or_more_holds_for_comments_and_strings() {
    let tree = Tree::new("clean");
    tree.write(
        "tests/clean.rs",
        "fn a() {\n    // std::thread::sleep(Duration::from_millis(10));\n    let cmd = \"sleep(10); Duration::from_secs(1)\";\n    support::wait_for(\"ready\", Duration::from_secs(5), || Ok(()));\n    support::wait_until(\"ready\", Duration::from_millis(5000), || {\n        started.elapsed() >= Duration::from_millis(300)\n    });\n    support::holds_for(\"stays quiet\", Duration::from_secs(2), || true);\n    support::settles(\"burst\", Duration::from_millis(200), Duration::from_secs(10), || 1);\n}\n",
    );
    let (code, _, err) = tree.lint(&[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(err, "");
}

#[test]
fn allowlist_ratchet_blocks_growth_and_requires_shrinking() {
    let tree = Tree::new("ratchet");
    tree.write(
        "tests/legacy.rs",
        "fn a() {\n    std::thread::sleep(Duration::from_millis(10));\n}\n",
    );
    tree.write("allowlist.tsv", "tests/legacy.rs\t1\n");
    assert_eq!(tree.lint(&[]).0, 0);

    tree.write(
        "tests/legacy.rs",
        "fn a() {\n    std::thread::sleep(Duration::from_millis(10));\n    std::thread::sleep(Duration::from_millis(20));\n}\n",
    );
    let (code, _, err) = tree.lint(&[]);
    assert_eq!(code, 1);
    assert!(
        err.contains("tests/legacy.rs: 2 test-deadline violation(s), 1 allowed in allowlist.tsv"),
        "{err}"
    );

    tree.write("tests/legacy.rs", "fn a() {}\n");
    let (code, out, err) = tree.lint(&[]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("improved: tests/legacy.rs: 0 test-deadline violation(s), ceiling 1; run `bash scripts/gate-checks.sh test-deadlines tests --tighten`"),
        "{out}"
    );
}

#[test]
fn tighten_lowers_and_removes_rows_without_raising() {
    let tree = Tree::new("tighten");
    tree.write(
        "tests/a.rs",
        "fn a() {\n    std::thread::sleep(Duration::from_millis(10));\n}\n",
    );
    tree.write("tests/b.rs", "fn b() {}\n");
    tree.write(
        "tests/c.rs",
        "fn c() {\n    std::thread::sleep(Duration::from_millis(10));\n    std::thread::sleep(Duration::from_millis(20));\n}\n",
    );
    tree.write(
        "allowlist.tsv",
        "# header\nother/outside.rs\t3\ntests/a.rs\t3\ntests/b.rs\t2\ntests/c.rs\t1\n",
    );
    let (code, _, err) = tree.lint(&["--tighten"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        std::fs::read_to_string(tree.0.join("allowlist.tsv")).unwrap(),
        "# header\nother/outside.rs\t3\ntests/a.rs\t1\ntests/c.rs\t1\n"
    );
}
