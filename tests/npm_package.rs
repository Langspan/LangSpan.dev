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

/// Both npm packages carry the crate's version, and release-please bumps
/// each copy of it with the crate. The client publishes from the checkout;
/// the CLI only once staged, which drops `private`.
#[test]
fn the_npm_packages_carry_the_crate_version_and_publish_publicly_with_provenance() {
    let config = read_json("release-please-config.json");
    let extra = config["packages"]["."]["extra-files"]
        .as_array()
        .expect("release-please-config.json lists extra-files");
    for (path, jsonpath, version) in [
        ("packaging/npm/package.json", "$.version", "/version"),
        ("clients/typescript/package.json", "$.version", "/version"),
        (
            "clients/typescript/package-lock.json",
            "$.version",
            "/version",
        ),
        (
            "clients/typescript/package-lock.json",
            "$.packages[''].version",
            "/packages//version",
        ),
    ] {
        let manifest = read_json(path);
        assert_eq!(
            manifest.pointer(version),
            Some(&json!(env!("CARGO_PKG_VERSION"))),
            "{path} {jsonpath}"
        );
        let entry = json!({"type": "json", "path": path, "jsonpath": jsonpath});
        assert!(
            extra.contains(&entry),
            "release-please-config.json doesn't bump {path}: add {entry} to extra-files"
        );
    }
    for (path, private) in [
        ("packaging/npm/package.json", Some(&json!(true))),
        ("clients/typescript/package.json", None),
    ] {
        let manifest = read_json(path);
        assert_eq!(manifest.get("private"), private, "{path}");
        assert_eq!(
            manifest["publishConfig"],
            json!({"access": "public", "provenance": true}),
            "{path}"
        );
        assert!(manifest["files"].is_array(), "{path} lists no files");
    }
}

// Unix only: the npm package currently ships macOS and Linux release archives
// only (`"os": ["darwin", "linux"]`; Windows `.zip` archives and launcher
// support are ADR 0055 slice (e)), and `packaging/npm/test/package.test.js`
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
    // A skipped node test would leave a contract unchecked while this passes.
    assert!(
        stdout.contains("skipped 0"),
        "a test in packaging/npm was skipped:\n{stdout}"
    );
}
