#![allow(dead_code)]

use std::io::Write;

#[cfg(unix)]
#[path = "stand_in.rs"]
pub mod stand_in;
#[cfg(unix)]
#[path = "terminal.rs"]
pub mod terminal;

/// Points `command` at `home` as its user home, with every host location
/// LangSpan reads inside it (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`,
/// `GEMINI_CLI_HOME`) and no state-directory default from the environment.
/// Cursor's location follows `HOME`. A test that runs `doctor` or a
/// user-level command through this sees only what it put in `home`, never
/// the machine's own install (issue #108), nor its agents: `PATH` is
/// [`path_without_agents`]. `home` need not exist.
pub fn in_home<'a>(
    command: &'a mut std::process::Command,
    home: &std::path::Path,
) -> &'a mut std::process::Command {
    command
        .env("PATH", path_without_agents())
        .env("HOME", home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("CODEX_HOME", home.join(".codex"))
        .env("GEMINI_CLI_HOME", home)
        .env_remove("LANGSPAN_STATE_DIR")
        .env_remove("XDG_STATE_HOME")
        .env_remove("CLAUDE_PROJECT_DIR")
}

/// This process's `PATH` without the directories that hold an agent
/// executable, which detection would report as an installed host.
pub fn path_without_agents() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kept = std::env::split_paths(&path).filter(|dir| {
        !["claude", "codex", "cursor-agent", "agy"]
            .iter()
            .any(|agent| {
                dir.join(format!("{agent}{}", std::env::consts::EXE_SUFFIX))
                    .exists()
            })
    });
    std::env::join_paths(kept.collect::<Vec<_>>()).unwrap()
}

pub fn launch_path(bin: &std::path::Path) -> std::ffi::OsString {
    std::env::join_paths([
        bin,
        std::path::Path::new("/usr/bin"),
        std::path::Path::new("/bin"),
    ])
    .unwrap()
}

/// Runs `langspan --state-dir STATE ARGS` with autostart off and returns
/// its exit code, stdout and stderr.
#[track_caller]
pub fn cli(state_dir: &std::path::Path, args: &[&str]) -> (i32, String, String) {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(state_dir)
        .args(args)
        .output()
        .unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

/// Runs a command built fresh by `make`, retrying while Linux says the
/// program is busy (ETXTBSY). A test that copies a binary and runs it can hit
/// this: a process another test thread forks while the copy is still open for
/// writing holds that descriptor until it execs, which takes moments.
pub fn output_once_not_busy(
    mut make: impl FnMut() -> std::process::Command,
) -> std::process::Output {
    for _ in 0..50 {
        match make().output() {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            result => return result.unwrap(),
        }
    }
    make().output().unwrap()
}

pub fn gate_command() -> std::process::Command {
    let mut command = std::process::Command::new(langspan_executable());
    command.env("LANGSPAN_STATE_FLOOR_BYTES", "0");
    command
}

pub fn langspan_executable() -> std::path::PathBuf {
    std::env::var_os("NEXTEST_BIN_EXE_langspan")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_langspan").into())
        .into()
}

#[track_caller]
pub fn write_executable(path: impl AsRef<std::path::Path>, body: impl AsRef<[u8]>) {
    let path = path.as_ref();
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_dir() => std::fs::remove_file(path).unwrap(),
        Ok(_) => panic!("refusing to overwrite directory {}", path.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("stat {}: {error}", path.display()),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o755)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let mut file = options
        .open(path)
        .unwrap_or_else(|error| panic!("create {}: {error}", path.display()));
    file.write_all(body.as_ref()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
}

#[track_caller]
pub fn write_prewarmed_executable(path: impl AsRef<std::path::Path>, body: impl AsRef<str>) {
    let (path, body) = (path.as_ref(), body.as_ref());
    let body = match body.strip_prefix("#!/bin/sh\n") {
        Some(rest) if !body.contains("--prewarm") => {
            format!("#!/bin/sh\nif [ \"${{1:-}}\" = \"--prewarm\" ]; then exit 0; fi\n{rest}")
        }
        _ => {
            assert!(
                body.contains("--prewarm"),
                "{} ignores --prewarm",
                path.display()
            );
            body.to_owned()
        }
    };
    write_executable(path, body);
    #[cfg(unix)]
    {
        let warmed = std::process::Command::new(path)
            .arg("--prewarm")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap_or_else(|error| panic!("pre-warm {}: {error}", path.display()));
        assert!(warmed.success(), "pre-warm {}: {warmed}", path.display());
    }
}
pub fn gate_checks() -> &'static std::path::Path {
    static BINARY: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BINARY.get_or_init(|| {
        if let Some(built) = std::env::var_os("LANGSPAN_GATE_CHECKS_BINARY") {
            return std::path::PathBuf::from(built);
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let output = std::process::Command::new("bash")
            .arg(root.join("scripts/gate-checks.sh"))
            .arg("--binary")
            .env("LANGSPAN_GATE_CHECKS_CACHE", gate_checks_cache())
            .current_dir(root)
            .output()
            .expect("run scripts/gate-checks.sh");
        assert!(
            output.status.success(),
            "build gate-checks: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
    })
}

pub fn gate_checks_cache() -> std::path::PathBuf {
    std::env::var_os("LANGSPAN_GATE_CHECKS_CACHE")
        .filter(|cache| !cache.is_empty())
        .map_or_else(
            || std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("gate-checks"),
            std::path::PathBuf::from,
        )
}

pub fn gate_checks_command(subcommand: &str) -> std::process::Command {
    let mut command = std::process::Command::new(gate_checks());
    command
        .arg(subcommand)
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    command
}
