#![no_main]

use langspan::hook::{Config, claude_code, codex, cursor};
use langspan::install::Vendor;
use libfuzzer_sys::fuzz_target;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn root() -> &'static PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("ls-fuzz-hook-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(&root).unwrap();
        std::fs::write(root.join("not-a-dir"), b"blocked").unwrap();
        std::fs::write(root.join("a.txt"), b"hello\n").unwrap();
        root
    })
}

fn config(vendor: Vendor, native_grok: bool) -> Config {
    let root = root();
    Config {
        state_dir: root.join("not-a-dir"),
        workspace_id: "fuzz-work".into(),
        root: root.clone(),
        ttl_ms: 30_000,
        budget: Duration::from_millis(50),
        share_prompt: false,
        code_briefing: false,
        presence: false,
        presence_window_ms: 0,
        outline_reads: false,
        usage: false,
        vendor,
        user_level: false,
        native_grok,
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&host, payload)) = data.split_first() else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let reply = match host % 4 {
        0 => claude_code::run_until(payload, &config(Vendor::ClaudeCode, false), deadline),
        1 => claude_code::run_until(payload, &config(Vendor::ClaudeCode, true), deadline),
        2 => codex::run_until(payload, &config(Vendor::Codex, false), deadline),
        _ => cursor::run_until(payload, &config(Vendor::Cursor, false), deadline),
    };
    if !reply.stdout.is_empty() {
        let parsed: serde_json::Value = serde_json::from_str(&reply.stdout).unwrap();
        assert!(parsed.is_object());
    }
});
