#![cfg(unix)]

use std::process::Command;

#[test]
#[ignore = "opens signed-in Claude Code panes with tmux and records them with asciinema 3"]
fn start_and_stop_real_claude_panes_with_the_keyboard() {
    let binary = std::env::var_os("LANGSPAN_LIVE_BINARY")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_langspan").into());
    let status = Command::new("python3")
        .args(["-I", "-B", "tests/live/claude_swarm.py"])
        .arg(binary)
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
}
