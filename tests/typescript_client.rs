//! The TypeScript client in `clients/typescript` (issue #632) is tested by
//! its own `node --test` suite, which starts this build's coordinator and
//! talks to it over its socket. This spawns node because node runs that
//! suite: the operating system's socket and the real coordinator are what it
//! verifies. The client's own CI job runs the same suite.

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
    let package = concat!(env!("CARGO_MANIFEST_DIR"), "/clients/typescript");
    let out = Command::new("node")
        .args(["--test", "test/*.test.ts"])
        .env("LANGSPAN_BIN", env!("CARGO_BIN_EXE_langspan"))
        .current_dir(package)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "node --test in clients/typescript failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
