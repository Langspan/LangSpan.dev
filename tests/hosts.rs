#![cfg(unix)]

#[path = "support/fixture_name.rs"]
mod fixture_name;
#[allow(dead_code)]
mod support;

#[path = "hosts/antigravity.rs"]
mod antigravity;
#[path = "hosts/capture_codex.rs"]
mod capture_codex;
#[path = "hosts/capture_swarm_host.rs"]
mod capture_swarm_host;
#[path = "hosts/codex.rs"]
mod codex;
#[path = "hosts/formatter_notice.rs"]
mod formatter_notice;
#[path = "hosts/grok_host.rs"]
mod grok_host;
#[path = "hosts/hook.rs"]
mod hook;
#[path = "hosts/hook_liveness.rs"]
mod hook_liveness;
#[path = "hosts/hook_replies.rs"]
mod hook_replies;
#[path = "hosts/mcp.rs"]
mod mcp;
#[path = "hosts/mcp_doctor.rs"]
mod mcp_doctor;
#[path = "hosts/mcp_hooked.rs"]
mod mcp_hooked;
#[path = "hosts/outline_reads.rs"]
mod outline_reads;
#[path = "hosts/shell_cd_workspace.rs"]
mod shell_cd_workspace;
#[path = "hosts/shell_concurrent_edits.rs"]
mod shell_concurrent_edits;
#[path = "hosts/shell_writes.rs"]
mod shell_writes;
#[path = "hosts/spool.rs"]
mod spool;
#[path = "hosts/stale_source.rs"]
mod stale_source;
#[path = "hosts/status_line.rs"]
mod status_line;
#[path = "hosts/turn_events.rs"]
mod turn_events;
#[path = "hosts/user_install.rs"]
mod user_install;

#[test]
#[ignore = "runs as the fake agy for the permission capture"]
fn stand_in() {
    support::stand_in::serve(|_, args| capture_swarm_host::agy(&args));
}
