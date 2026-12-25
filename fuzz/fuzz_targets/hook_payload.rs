#![no_main]

use langspan::hook::{Config, claude_code, codex};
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
        let made = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status();
        assert!(made.unwrap().success());
        root
    })
}

fn with_root_for_the_seeds_folder(payload: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(payload) {
        Ok(text) => text
            .replace("/work/demo", root().to_str().unwrap())
            .into_bytes(),
        Err(_) => payload.to_vec(),
    }
}

fn config(vendor: Vendor, native_grok: bool) -> Config {
    Config {
        budget: Duration::from_millis(50),
        share_prompt: false,
        native_grok,
        ..Config::new(root().join("not-a-dir"), vendor)
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&host, payload)) = data.split_first() else {
        return;
    };
    let payload = with_root_for_the_seeds_folder(payload);
    let payload = payload.as_slice();
    let deadline = Instant::now() + Duration::from_secs(5);
    let reply = match host % 3 {
        0 => claude_code::run_until(payload, &config(Vendor::ClaudeCode, false), deadline),
        1 => claude_code::run_until(payload, &config(Vendor::ClaudeCode, true), deadline),
        _ => codex::run_until(payload, &config(Vendor::Codex, false), deadline),
    };
    if !reply.stdout.is_empty() {
        let parsed: serde_json::Value = serde_json::from_str(&reply.stdout).unwrap();
        assert!(parsed.is_object());
    }
});
