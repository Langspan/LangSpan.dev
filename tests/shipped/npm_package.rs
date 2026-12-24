//! The npm package in `packaging/npm` (issue #85) is tested by its own
//! `node --test` suite. This spawns node because node runs that suite, and
//! the suite verifies what only the operating system shows: a download from
//! a local HTTP server, the system's `tar`, and the launcher's exit status
//! and signal as a child process, with this build's binary behind it.

use std::path::Path;
#[cfg(unix)]
use std::process::Command;

use serde_json::{Value, json};

fn read_json(relative: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    let text = std::fs::read_to_string(&path).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{relative} doesn't parse: {e}"))
}

/// The npm package carries the crate's version, and release-please bumps
/// it with the crate. It publishes only once staged, which drops `private`.
#[test]
fn the_npm_package_carries_the_crate_version_and_publishes_publicly_with_provenance() {
    let config = read_json("release-please-config.json");
    let extra = config["packages"]["."]["extra-files"]
        .as_array()
        .expect("release-please-config.json lists extra-files");
    let path = "packaging/npm/package.json";
    let manifest = read_json(path);
    assert_eq!(manifest["version"], json!(env!("CARGO_PKG_VERSION")));
    let entry = json!({"type": "json", "path": path, "jsonpath": "$.version"});
    assert!(
        extra.contains(&entry),
        "release-please-config.json doesn't bump {path}: add {entry} to extra-files"
    );
    assert_eq!(manifest.get("private"), Some(&json!(true)));
    assert_eq!(
        manifest["publishConfig"],
        json!({"access": "public", "provenance": true}),
    );
    assert!(manifest["files"].is_array(), "{path} lists no files");
}

// Unix only: the npm package ships macOS and Linux release archives only
// (`"os": ["darwin", "linux"]`), and `packaging/npm/test/package.test.js`
// runs `#!/bin/sh` stub binaries and verifies POSIX `SIGTERM` propagation.
#[cfg(unix)]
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
    assert!(
        stdout.contains("skipped 0"),
        "a test in packaging/npm was skipped:\n{stdout}"
    );
}
