#![cfg(unix)]

use std::process::Command;

#[test]
fn capture_hooks_defer_to_the_private_coordinator() {
    let result = Command::new("python3")
        .args(["-I", "-B", "tests/capture_swarm_host/deferral.py"])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .unwrap();
    assert!(result.success());
}
