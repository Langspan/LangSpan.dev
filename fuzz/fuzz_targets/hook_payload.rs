#![no_main]

use langspan::hook::{Config, claude_code, codex, cursor};
use langspan::install::Vendor;
use libfuzzer_sys::fuzz_target;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn create_private_dir() -> PathBuf {
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;
    let base = std::env::temp_dir();
    let pid = std::process::id();
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    for attempt in 0_u32..1024 {
        let nonce = RandomState::new().hash_one((pid, attempt));
        let candidate = base.join(format!("ls-fuzz-hook-{pid}-{nonce:016x}"));
        match builder.create(&candidate) {
            Ok(()) => return candidate,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("create fuzz workspace: {error}"),
        }
    }
    panic!("could not create a fresh fuzz workspace");
}

fn write_new(path: PathBuf, bytes: &[u8]) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    file.write_all(bytes).unwrap();
}

fn root() -> &'static PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = std::fs::canonicalize(create_private_dir()).unwrap();
        write_new(root.join("not-a-dir"), b"blocked");
        write_new(root.join("a.txt"), b"hello\n");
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
