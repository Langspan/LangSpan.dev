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

/// Process 1, which belongs to the superuser, as LangSpan identifies it.
fn the_first_process() -> langspan_core::ProcessIdentity {
    use sha2::{Digest, Sha256};
    #[cfg(target_os = "macos")]
    let input = {
        let output = std::process::Command::new("/bin/ps")
            .args(["-o", "lstart=", "-p", "1"])
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        let start = String::from_utf8(output.stdout).unwrap();
        let start: Vec<_> = start.split_whitespace().collect();
        format!("langspan-process-v1-macos\0{}\0{}", 1, start.join(" "))
    };
    #[cfg(target_os = "linux")]
    let input = {
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        let stat = std::fs::read_to_string("/proc/1/stat").unwrap();
        let start = stat.rsplit_once(") ").unwrap().1.split_whitespace().nth(19);
        format!(
            "langspan-process-v1\0{}\0{}\0{}",
            boot.trim(),
            1,
            start.unwrap()
        )
    };
    let digest = Sha256::digest(input);
    langspan_core::ProcessIdentity {
        pid: 1,
        start_token: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
    }
}
