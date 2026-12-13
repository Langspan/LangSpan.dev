mod support;

use langspan::cli::doctor::findings;
use langspan::install::{UserRegistration, Vendor, user_install::detect::UserHome};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;

#[test]
fn doctor_checks_recorded_trust_for_each_managed_codex_hook() {
    let base = support::scratch_dir("ls-codex-trust");
    let home = UserHome::new(Some(base.join("home"))).unwrap();
    let state = base.join("state");
    let files = home.files(Vendor::Codex);
    fs::create_dir_all(files.hooks.parent().unwrap()).unwrap();
    let registration = UserRegistration {
        executable: "langspan".into(),
        state_dir: state.clone(),
        share_prompt: true,
        presence: Default::default(),
        outline_reads: false,
        usage: false,
    };
    let command = registration.command_for_event(Vendor::Codex, Some("PreToolUse"));
    let foreign = json!({"type":"command", "command":"echo example"});
    let managed = json!({"type":"command", "command":command, "timeout":12});
    let settings = json!({"hooks":{"PreToolUse":[{"hooks":[foreign]},
        {"matcher":"Bash","hooks":[foreign,managed]}]}});
    fs::write(&files.hooks, settings.to_string()).unwrap();
    let path = fs::canonicalize(&files.hooks).unwrap();
    let key = json!(format!("{}:pre_tool_use:1:1", path.display()));
    let identity = format!(
        r#"{{"event_name":"pre_tool_use","hooks":[{{"async":false,"command":{},"timeout":12,"type":"command"}}],"matcher":"Bash"}}"#,
        json!(command)
    );
    let hex: String = Sha256::digest(identity)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let reviewed = format!("sha256:{hex}");
    for (hash, issue) in [
        (Some(reviewed.as_str()), None),
        (Some("sha256:old"), Some("stale")),
        (None, Some("not recorded")),
    ] {
        let mut config = format!("[hooks.state.{key}]\n");
        if let Some(hash) = hash {
            config.push_str(&format!("trusted_hash = {}\n", json!(hash)));
        }
        fs::write(&files.mcp, config).unwrap();
        let report = findings(&state, None, &home).unwrap();
        let trust: Vec<_> = report
            .iter()
            .filter(|(_, line)| line.contains("hook trust"))
            .collect();
        assert_eq!(trust.len(), usize::from(issue.is_some()));
        if let Some(issue) = issue {
            let (ok, line) = trust[0];
            assert!(!ok && line.contains(issue) && line.contains("PreToolUse"));
            assert!(line.contains("open Codex at the checkout") && line.contains("/hooks"));
        }
    }
    fs::remove_dir_all(base).unwrap();
}
