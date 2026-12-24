#![allow(dead_code)]

use std::io::Write;

#[cfg(unix)]
#[path = "linked_exec.rs"]
mod linked_exec;
#[cfg(unix)]
#[path = "stand_in.rs"]
pub mod stand_in;
#[cfg(unix)]
#[path = "terminal.rs"]
pub mod terminal;

/// Cuts `command` off from the tool the tests may run in: without this a hook
/// binds the session of a test to the real `claude` above it, and then takes
/// what the test does as the person for that session.
pub const WHAT_AN_AGENT_SETS: [&str; 5] = [
    "CLAUDECODE",
    "CODEX_THREAD_ID",
    "GROK_AGENT",
    "AI_AGENT",
    "LANGSPAN_SWARM_MEMBER",
];

pub fn no_real_host(command: &mut std::process::Command) -> &mut std::process::Command {
    for name in WHAT_AN_AGENT_SETS {
        command.env_remove(name);
    }
    command.env("LANGSPAN_TEST_HOST_PID", "")
}

/// Points `command` at `home` for every host location LangSpan reads, so a
/// test never sees the machine's own install or agents (issue #108).
pub fn in_home<'a>(
    command: &'a mut std::process::Command,
    home: &std::path::Path,
) -> &'a mut std::process::Command {
    no_real_host(command)
        .env("PATH", path_without_agents())
        .env("HOME", home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("CODEX_HOME", home.join(".codex"))
        .env("GEMINI_CLI_HOME", home)
        .env_remove("HERMES_HOME")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("LANGSPAN_STATE_DIR")
        .env_remove("XDG_STATE_HOME")
        .env_remove("CLAUDE_PROJECT_DIR")
}

/// Without the directories that hold an agent, which would be detected.
pub fn path_without_agents() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kept = std::env::split_paths(&path).filter(|dir| {
        !["claude", "codex", "grok", "agy"].iter().any(|agent| {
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

#[cfg(unix)]
pub fn fake_services(bin: &std::path::Path) {
    std::fs::create_dir_all(bin).unwrap();
    for tool in ["launchctl", "systemctl"] {
        write_executable(
            bin.join(tool),
            "#!/bin/sh\ncase \"$1 $2\" in 'print '*|'--user is-active') exit 1;; esac\nexit 0\n",
        );
    }
}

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

/// Retries while Linux says the program is busy (ETXTBSY): a process another
/// thread forked while a copy was open for writing holds it until it execs.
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
    command.env_remove("LANGSPAN_SWARM_MEMBER");
    command.env("LANGSPAN_STATE_FLOOR_BYTES", "0");
    command
}

pub fn langspan_executable() -> std::path::PathBuf {
    std::env::var_os("NEXTEST_BIN_EXE_langspan")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_langspan").into())
        .into()
}

#[track_caller]
pub fn write_executable(path: impl AsRef<std::path::Path>, body: impl AsRef<str>) {
    let (path, body) = (path.as_ref(), body.as_ref());
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        panic!("refusing to overwrite directory {}", path.display());
    }
    #[cfg(unix)]
    if linked_exec::link_script(path, body) {
        return;
    }
    write_new_executable(path, body);
}

/// For a program tracked in a repository, moved without its text, or whose
/// text LangSpan reads.
#[track_caller]
pub fn write_new_executable(path: impl AsRef<std::path::Path>, body: impl AsRef<[u8]>) {
    let path = path.as_ref();
    let _ = std::fs::remove_file(path);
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
    #[cfg(unix)]
    if linked_exec::link_script(path, body) {
        return;
    }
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
    write_new_executable(path, body);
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

#[cfg(unix)]
fn examined(program: &std::path::Path) {
    let ran = output_once_not_busy(|| {
        let mut command = std::process::Command::new(program);
        command.arg("--version");
        command
    });
    assert!(
        ran.status.code().is_some(),
        "{}: {ran:?}",
        program.display()
    );
}

const STARTED: &str = "the stand-in has started";

pub fn say_started() {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{STARTED}")
        .and_then(|()| out.flush())
        .unwrap();
}

#[track_caller]
pub fn spawn_started(command: &mut std::process::Command) -> std::process::Child {
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let out = std::io::BufReader::new(child.stdout.as_mut().unwrap());
    let said = std::io::BufRead::lines(out).any(|line| line.unwrap().contains(STARTED));
    assert!(
        said,
        "{} ended before it said that it had started: {:?}",
        std::path::Path::new(command.get_program()).display(),
        child.wait()
    );
    child
}

/// A hard link to a read-only copy that every test shares.
#[cfg(unix)]
#[track_caller]
pub fn link_program(from: &std::path::Path, to: &std::path::Path) {
    use std::os::unix::fs::MetadataExt;
    let name = from.file_name().unwrap().to_str().unwrap();
    let built = std::fs::metadata(from).unwrap();
    let version = format!("{name}@{}.{}", built.mtime(), built.mtime_nsec());
    let shared = linked_exec::prepared(&version, |fresh| {
        for old in std::fs::read_dir(linked_exec::shared_dir()).unwrap() {
            let old = old.unwrap();
            let age = old.metadata().unwrap().modified().unwrap().elapsed();
            if old.file_name().to_str().unwrap().contains('@')
                && age.is_ok_and(|age| age.as_secs() > 24 * 60 * 60)
            {
                std::fs::remove_file(old.path()).unwrap();
            }
        }
        std::fs::copy(from, fresh).unwrap();
        let copied = std::fs::File::open(fresh).unwrap();
        copied.set_modified(std::time::SystemTime::now()).unwrap();
        drop(copied);
        examined(fresh);
        let first_link = fresh.with_extension("link");
        if linked_exec::link(fresh, &first_link) {
            examined(&first_link);
            std::fs::remove_file(first_link).unwrap();
        }
    });
    if !linked_exec::link(&shared, to) {
        std::fs::copy(from, to).unwrap();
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

pub fn gate_checks_cache() -> std::ffi::OsString {
    std::env::var_os("LANGSPAN_GATE_CHECKS_CACHE").unwrap_or_default()
}

#[cfg(unix)]
struct StepChild {
    child: Option<std::process::Child>,
    stdout: Option<std::thread::JoinHandle<Vec<u8>>>,
    stderr: Option<std::thread::JoinHandle<Vec<u8>>>,
}

#[cfg(unix)]
fn read_pipe(mut pipe: impl std::io::Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = std::io::Read::read_to_end(&mut pipe, &mut bytes);
    bytes
}

#[cfg(unix)]
fn take_pipe(handle: &mut Option<std::thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    handle
        .take()
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default()
}

#[cfg(unix)]
fn output_closed(running: &StepChild) -> bool {
    closed(&running.stdout) && closed(&running.stderr)
}

#[cfg(unix)]
fn closed(handle: &Option<std::thread::JoinHandle<Vec<u8>>>) -> bool {
    handle.as_ref().is_none_or(|reader| reader.is_finished())
}

#[cfg(unix)]
fn reap_group(child: &mut std::process::Child) {
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
impl Drop for StepChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            reap_group(&mut child);
        }
    }
}

#[cfg(unix)]
#[track_caller]
pub fn run_step(
    step: &str,
    limit: std::time::Duration,
    mut command: std::process::Command,
) -> std::process::Output {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("{step}: {error}"));
    let mut running = StepChild {
        stdout: None,
        stderr: None,
        child: Some(child),
    };
    running.stdout = running
        .child
        .as_mut()
        .unwrap()
        .stdout
        .take()
        .map(|pipe| std::thread::spawn(move || read_pipe(pipe)));
    running.stderr = running
        .child
        .as_mut()
        .unwrap()
        .stderr
        .take()
        .map(|pipe| std::thread::spawn(move || read_pipe(pipe)));
    let started = std::time::Instant::now();
    let status = super::wait_for(
        &format!("{step} stalled past {limit:?}"),
        limit,
        || match running.child.as_mut().unwrap().try_wait() {
            Ok(Some(status)) => Ok(status),
            Ok(None) => Err("running".to_owned()),
            Err(error) => panic!("{step}: {error}"),
        },
    );
    super::wait_until(
        &format!("{step} stalled past {limit:?}"),
        limit.saturating_sub(started.elapsed()),
        || output_closed(&running),
    );
    running.child.take();
    std::process::Output {
        status,
        stdout: take_pipe(&mut running.stdout),
        stderr: take_pipe(&mut running.stderr),
    }
}

pub fn gate_checks_command(subcommand: &str) -> std::process::Command {
    let mut command = std::process::Command::new(gate_checks());
    command
        .arg(subcommand)
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    command
}
