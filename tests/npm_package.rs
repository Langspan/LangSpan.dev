//! The npm package in `packaging/npm` (issue #85) is tested by its own
//! `node --test` suite. This spawns node because node runs that suite, and
//! the suite verifies what only the operating system shows: a download from
//! a local HTTP server, the system's `tar`, and the launcher's exit status
//! and signal as a child process, with this build's binary behind it.

use std::path::Path;
use std::process::Command;

#[test]
fn the_npm_package_passes_its_node_tests() {
    let required = std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_some_and(|v| v == "1");
    // The package runs on node 18; the suite needs 20 for a recursive
    // `readdirSync` and a stable `node --test`.
    let found = Command::new("node")
        .args([
            "-e",
            "process.exit(process.versions.node.split('.')[0] >= 20 ? 0 : 1)",
        ])
        .status()
        .is_ok_and(|status| status.success());
    if !found {
        assert!(
            !required,
            "LANGSPAN_REQUIRE_TOOLS=1 needs node 20 or later to run this test; install it, or unset the variable to skip"
        );
        eprintln!("skipped: node 20 or later is not available on this machine");
        return;
    }
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/npm");
    let out = Command::new("node")
        .args(["--test", "test/package.test.js"])
        .env("LANGSPAN_BIN", env!("CARGO_BIN_EXE_langspan"))
        .current_dir(package)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "node --test in packaging/npm failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // A skipped node test would leave a contract unchecked while this passes.
    assert!(
        stdout.contains("skipped 0"),
        "a test in packaging/npm was skipped:\n{stdout}"
    );
}
