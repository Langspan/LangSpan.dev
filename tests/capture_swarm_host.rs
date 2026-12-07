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

#[test]
fn agy_permission_capture_orders_hooks_against_operator_actions() {
    let status = Command::new("python3")
        .args(["-I", "-B", "tests/capture_swarm_host/permission.py"])
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .unwrap();
    assert!(status.success());
}
