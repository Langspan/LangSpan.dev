//! The TypeScript client in `clients/typescript` (issue #632) is tested by
//! its own `node --test` suite, which starts this build's coordinator and
//! talks to it over its socket. This spawns node because node runs that
//! suite: the operating system's socket and the real coordinator are what it
//! verifies. The client's own CI job runs the same suite.

use std::path::Path;
use std::process::Command;

/// Node's major and minor version, when node runs at all.
fn node_version() -> Option<(u32, u32)> {
    let out = Command::new("node").arg("--version").output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut parts = text.trim().trim_start_matches('v').split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

#[test]
fn the_typescript_client_passes_its_suite_against_this_coordinator() {
    // Node strips TypeScript types without a flag from 22.18. The runners'
    // preinstalled node can be older, so an older one skips here even under
    // LANGSPAN_REQUIRE_TOOLS; the client's CI job pins a supported one.
    match node_version() {
        Some(version) if version >= (22, 18) => {}
        found => {
            eprintln!("skipped: the TypeScript client needs node 22.18 or later, found {found:?}");
            return;
        }
    }
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("clients/typescript");
    // The package test needs the client's dev tools (`npm ci`), which only
    // the client's CI job installs and requires; here it skips without them.
    // On non-Unix systems, `clients/typescript/src/node.ts` only speaks the
    // owner-only Unix socket (`daemon.sock`) and refuses Windows until a
    // Windows named-pipe adapter with peer-user verification exists; run the
    // transport-agnostic protocol and Rust-source checks there instead.
    #[cfg(unix)]
    let suites: &[&str] = &["test/*.test.ts", "test/package/*.test.ts"];
    #[cfg(not(unix))]
    let suites: &[&str] = &["test/protocol.test.ts", "test/rust-source.test.ts"];
    let out = Command::new("node")
        .arg("--test")
        .args(suites)
        .env("LANGSPAN_BIN", env!("CARGO_BIN_EXE_langspan"))
        .env_remove("LANGSPAN_REQUIRE_TOOLS")
        .current_dir(package)
        .output()
        .unwrap();
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(
        out.status.success(),
        "node --test in clients/typescript failed:\n{stdout}\n{stderr}"
    );
    // A node test that skipped says why: pass its line on.
    for line in stdout.lines().chain(stderr.lines()) {
        if line.contains("skipped:") {
            eprintln!("{}", line.trim());
        }
    }
}
