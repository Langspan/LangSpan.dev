use super::*;

fn assert_shell_call(coverage: &str) {
    let f = Fixture::new();
    if coverage == "shell_unobserved" {
        fs::write(f.root().join("big.bin"), vec![0; 5 * 1024 * 1024]).unwrap();
    }
    let state = f.base.join("state");
    let body = captured_event("pre-run-command.json", &f.root());
    let mut cmd = support::hook_command(
        &state,
        "antigravity",
        "work",
        &f.root(),
        &["--event", "PreToolUse"],
    );
    let output = support::hook_output(&mut cmd, &body);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert_eq!(output.stdout, ALLOW.as_bytes());
    let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    assert_eq!(diagnostic["coverage"], coverage, "{diagnostic}");
}

#[test]
fn an_allowed_shell_command_is_observed() {
    assert_shell_call("shell_observing");
}

#[test]
fn a_shell_command_in_a_large_folder_is_allowed_unobserved() {
    assert_shell_call("shell_unobserved");
}
