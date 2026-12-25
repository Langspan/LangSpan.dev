#![cfg(unix)]

use std::path::PathBuf;

const NEXTEST: &str =
    "[profile.default]\nslow-timeout = { period = \"60s\", terminate-after = 3 }\n";

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    fn new(name: &str) -> Tree {
        let root = std::env::temp_dir().join(format!("test-waits-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tree = Tree(root);
        tree.write("Cargo.toml", "[package]\nname = \"x\"\n");
        tree.write("src/lib.rs", "");
        tree.write(".config/nextest.toml", NEXTEST);
        let made = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&tree.0)
            .status();
        assert!(made.unwrap().success());
        tree
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn ratchets(&self, args: &[&str]) -> (i32, String) {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_gate-checks"))
            .arg("ratchets")
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        let text = [output.stdout, output.stderr].concat();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8(text).unwrap(),
        )
    }

    fn failures(&self) -> Vec<String> {
        let (_, out) = self.ratchets(&["--check"]);
        out.lines()
            .filter_map(|line| line.strip_prefix("FAILED: "))
            .filter(|line| !line.contains(" comment lines, 0 allowed"))
            .filter(|line| !line.contains("no test program includes it"))
            .map(|line| {
                line.split("; ")
                    .flat_map(|part| part.split(". "))
                    .next()
                    .unwrap_or("")
                    .to_owned()
            })
            .collect()
    }
}

#[test]
fn a_fixed_sleep_is_refused_in_every_test_directory_and_nothing_excuses_it() {
    for dir in [
        "tests/support",
        "tools/gate-checks/tests",
        "tools/release-smoke/tests",
    ] {
        let tree = Tree::new("fixed");
        tree.write(
            &format!("{dir}/a.rs"),
            "fn a() {\n    thread::sleep(Duration::from_millis(200));\n    // INVARIANT: long\n    sleep(TICK);\n    clock.sleep(Duration::from_secs(1));\n    // sleep(TICK);\n    let text = \"sleep(TICK)\";\n}\nfn sleep(for: Duration) {}\n",
        );
        assert_eq!(
            tree.failures(),
            [2, 4, 5].map(|line| format!("{dir}/a.rs:{line}: a fixed sleep of 200 ms or more"))
        );
    }
}

#[test]
fn short_sleeps_and_waits_count_against_the_files_row() {
    let tree = Tree::new("short");
    tree.write(
        "tests/a.rs",
        "fn a() {\n    std::thread::sleep(Duration::from_millis(50));\n    support::wait_for(\"ready\", Duration::from_millis(4999), || Ok(()));\n    support::poll_until(\n        \"done\",\n        Duration::from_secs(4),\n        || true,\n    );\n    let deadline = Instant::now() + Duration::from_secs(2);\n    while started.elapsed() < Duration::from_millis(500) {}\n    support::settles(\"burst\", Duration::from_millis(200), Duration::from_secs(3), || 1);\n    let _ = rx.recv_timeout(Duration::from_millis(250));\n}\n",
    );
    let sites = [2, 3, 6, 9, 10, 11, 12]
        .map(|line| format!("tests/a.rs:{line}"))
        .join(", ");
    let refused = format!("{sites}: tests: 7 raw sleeps or waits shorter than 5 s, 0 allowed");
    assert_eq!(tree.failures(), [refused]);
}

#[test]
fn a_limit_on_a_programs_whole_run_is_refused() {
    let tree = Tree::new("program");
    tree.write(
        "tests/a.rs",
        "fn a() {\n    support::wait_until(\"end\", Duration::from_secs(10), || {\n        child.try_wait().unwrap().is_some()\n    });\n    assert!(started.elapsed() < Duration::from_secs(9), \"slow\");\n    assert!(\n        run.elapsed\n            < std::time::Duration::from_secs(6)\n    );\n    assert!(took >= Duration::from_secs(6));\n    support::wait_until(\"end\", Duration::from_secs(30), || child.try_wait().is_ok());\n    support::wait_until(\"file\", Duration::from_secs(10), || path.exists());\n}\n",
    );
    let refused = "tests/a.rs:2, tests/a.rs:5, tests/a.rs:8: tests: 3 limits under 30 s on a program's whole run, 0 allowed";
    assert_eq!(tree.failures(), [refused]);
}

#[test]
fn long_waits_quiet_periods_helpers_and_explained_waits_pass() {
    let tree = Tree::new("clean");
    tree.write(
        "tests/a.rs",
        "fn a() {\n    support::wait_until(\"ready\", Duration::from_secs(5), || {\n        started.elapsed() >= Duration::from_millis(300)\n    });\n    support::holds_for(\"quiet\", Duration::from_secs(2), || true);\n    support::settles(\"burst\", Duration::from_millis(200), Duration::from_secs(10), || 1);\n    // INVARIANT: asserts the 50 ms production timeout\n    sleep(Duration::from_millis(50));\n    // INVARIANT: asserts a short wait panics\n    support::wait_until(\n        \"never\",\n        Duration::from_millis(50),\n        || false,\n    );\n}\n",
    );
    tree.write(
        "tests/support/waits.rs",
        "fn wait() {\n    std::thread::sleep(Duration::from_millis(20));\n}\n",
    );
    assert_eq!(tree.failures(), [""; 0]);
    tree.write(
        "tests/b.rs",
        "fn a() {\n    // INVARIANT:\n    sleep(Duration::from_millis(50));\n}\n",
    );
    assert_eq!(tree.failures().len(), 1);
}

#[test]
fn a_limit_nextest_never_lets_run_out_is_refused() {
    let tree = Tree::new("limit");
    tree.write(
        "tests/a.rs",
        "const START_HANG: Duration = Duration::from_secs(300);\nfn a() {\n    let deadline = Instant::now() + Duration::from_secs(240);\n    let old = SystemTime::now() - Duration::from_secs(7200);\n    file.set_modified(UNIX_EPOCH + Duration::from_secs(7200));\n    let far = Instant::now() + Duration::from_secs(3600);\n    wait_for(\"ready\", Duration::from_secs(170), || true);\n    finish(&mut child, Duration::from_micros(180_000_000));\n    run(Settings { check_timeout: Duration::from_secs(600) });\n    // INVARIANT: never reached: the fake exits at once\n    finish(&mut child, Duration::from_secs(600));\n}\n",
    );
    tree.write(
        "tests/b.rs",
        "fn b() {\n    support::wait_until(&format!(\"{} exits\", name()), Duration::from_secs(600), || true);\n    finish(child.as_mut().unwrap(), Duration::from_secs(600));\n    run_until(|| { ready() }, Duration::from_secs(600));\n    support::settles(\"burst\", Duration::from_millis(200), Duration::from_secs(600), || 1);\n    assert!(finish(&mut child, Some(Duration::from_secs(600))));\n    wait_for(n - 1, Duration::from_secs(600), || true);\n}\n",
    );
    tree.write(
        "tests/c.rs",
        "fn c() {\n    assert_eq!(parse(\"1h\"), Some(Duration::from_secs(3600)));\n    assert_eq!(parse(\"1h\"), Ok(Duration::from_secs(3600)));\n    clock.advance(Duration::from_secs(3600));\n    let old = SystemTime::now().checked_sub(Duration::from_secs(7200));\n}\n",
    );
    let sites = [("a", 1), ("a", 3), ("a", 8), ("a", 9)];
    let sites = sites.into_iter().chain((2..=7).map(|line| ("b", line)));
    let why = "a limit no shorter than the time after which nextest kills the test";
    let refused: Vec<String> = sites
        .map(|(file, line)| format!("tests/{file}.rs:{line}: {why}"))
        .collect();
    assert_eq!(tree.failures(), refused);
}

#[test]
fn a_kill_time_that_cannot_be_read_stops_the_check() {
    let tree = Tree::new("unreadable");
    std::fs::remove_file(tree.0.join(".config/nextest.toml")).unwrap();
    let (code, out) = tree.ratchets(&["--check"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains(".config/nextest.toml"), "{out}");
    for (text, expected) in [
        ("[profile.default]\n", "no slow-timeout"),
        (
            "[profile.default]\nslow-timeout = \"60s\"\n",
            "nextest.toml:2:",
        ),
        (
            "[profile.default]\n\"slow-timeout\" = { period = \"1h\", terminate-after = 3 }\n",
            "nextest.toml:2:",
        ),
    ] {
        tree.write(".config/nextest.toml", text);
        let (code, out) = tree.ratchets(&["--check"]);
        assert_eq!(code, 2, "{out}");
        assert!(out.contains(expected), "{out}");
    }
}

#[test]
fn a_shell_loop_that_nothing_ends_is_refused() {
    let tree = Tree::new("loops");
    let naps = "do sleep 0.1; done";
    let endless = format!("while [ ! -f go ]; {naps}");
    let text = format!(
        "fn a() {{\n    let one = \"{endless}\";\n    let two = \"x\\nuntil [ -e go ]; {naps}\";\n    // INVARIANT: a program that has to be stopped\n    let three = \"{endless}\";\n    let four = \"n=0; while [ $n -lt 9 ]; {naps}\";\n    let five = \"while kill -0 $PPID; {naps}\";\n}}\n"
    );
    tree.write("tests/a.rs", &text);
    tree.write("tests/support/b.rs", &text);
    assert_eq!(
        tree.failures(),
        [2, 3].map(|line| format!("tests/a.rs:{line}: a shell loop that nothing ends"))
    );
}
