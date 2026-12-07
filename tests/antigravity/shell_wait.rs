use super::*;

fn assert_open_shell_call(coverage: &str) {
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
    cmd.env("LANGSPAN_SWARM", "shell-wait");
    let output = support::hook_output(&mut cmd, &body);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert_eq!(output.stdout, ALLOW.as_bytes());
    let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    assert_eq!(diagnostic["coverage"], coverage, "{diagnostic}");
    let calls: Vec<Value> = fs::read_dir(state.join("swarm/calls"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_none())
        .map(|p| serde_json::from_slice(&fs::read(p).unwrap()).unwrap())
        .collect();
    assert_eq!(calls, [json!({"step": body["stepIdx"], "phase": "Open"})]);
}

#[test]
fn observing_an_allowed_shell_command_opens_the_call() {
    assert_open_shell_call("shell_observing");
}

#[test]
fn an_allowed_unobserved_shell_command_opens_the_call() {
    assert_open_shell_call("shell_unobserved");
}
