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
pub const WHAT_AN_AGENT_SETS: [&str; 4] =
    ["CLAUDECODE", "CODEX_THREAD_ID", "GROK_AGENT", "AI_AGENT"];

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

#[cfg(unix)]
#[track_caller]
fn link(from: &std::path::Path, to: &std::path::Path) -> bool {
    linked_exec::clear(to);
    std::fs::hard_link(from, to).is_ok()
}

/// A hard link to a copy that every test shares, so that `from` keeps one name.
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
        if link(fresh, &first_link) {
            examined(&first_link);
            std::fs::remove_file(first_link).unwrap();
        }
    });
    if !link(&shared, to) {
        std::fs::copy(from, to).unwrap();
    }
}

#[cfg(unix)]
#[track_caller]
pub fn copy_of_folder(
    name: &str,
    recipe: &str,
    to: &std::path::Path,
    make: impl FnOnce(&std::path::Path),
) {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let version = BuildHasherDefault::<DefaultHasher>::default().hash_one(recipe);
    let once = linked_exec::made_once(&format!("{name}-{version:x}"), |fresh| {
        std::fs::create_dir(fresh).unwrap();
        make(fresh);
    });
    let how = match cfg!(target_os = "macos") {
        true => "-cRp",
        false => "-Rp",
    };
    let all = std::fs::read_dir(&once).unwrap();
    let copied = std::process::Command::new("cp")
        .arg(how)
        .args(all.map(|one| one.unwrap().path()))
        .arg(to)
        .output()
        .unwrap();
    assert!(
        copied.status.success(),
        "copy {}: {copied:?}",
        once.display()
    );
}

pub fn gate_checks() -> &'static std::path::Path {
    static BINARY: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    BINARY.get_or_init(|| {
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
struct StepChild(std::process::Child);

#[cfg(unix)]
impl Drop for StepChild {
    fn drop(&mut self) {
        if let Some(pid) = i32::try_from(self.0.id())
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What a pipe has given so far, and whether it is closed.
#[cfg(unix)]
type Heard = std::sync::Arc<std::sync::Mutex<(Vec<u8>, bool)>>;

#[cfg(unix)]
fn hear(pipe: Option<impl std::io::Read + Send + 'static>) -> Heard {
    let heard = Heard::default();
    let (mut pipe, into) = (pipe.unwrap(), heard.clone());
    std::thread::spawn(move || {
        let mut part = [0; 4096];
        while let Ok(read @ 1..) = pipe.read(&mut part) {
            into.lock().unwrap().0.extend(&part[..read]);
        }
        into.lock().unwrap().1 = true;
    });
    heard
}

/// Runs `command`; one that stalls fails with what it said until then.
#[cfg(unix)]
#[track_caller]
pub fn run_step(
    step: &str,
    limit: std::time::Duration,
    mut command: std::process::Command,
) -> std::process::Output {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let mut settings = command.get_envs();
    let home = settings.find_map(|(name, value)| value.filter(|_| name == "HOME"));
    let home = std::path::PathBuf::from(home.unwrap_or_default());
    let child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("{step}: {error}"));
    let mut running = StepChild(child);
    let stdout = hear(running.0.stdout.take());
    let stderr = hear(running.0.stderr.take());
    let deadline = std::time::Instant::now() + limit;
    let status = super::wait_for(&format!("{step} to end"), limit, || {
        let status = running.0.try_wait().unwrap();
        let is_late = std::time::Instant::now() >= deadline;
        let stuck = is_late.then(|| super::stuck::report(running.0.id(), &home));
        let (out, err) = (stdout.lock().unwrap(), stderr.lock().unwrap());
        status.filter(|_| out.1 && err.1).ok_or_else(|| {
            let [out, err] = [&out.0, &err.0].map(|said| String::from_utf8_lossy(said));
            let stuck = stuck.unwrap_or_default();
            format!("exit {status:?}, stdout:\n{out}\nstderr:\n{err}\n{stuck}")
        })
    });
    let [stdout, stderr] =
        [stdout, stderr].map(|heard| std::mem::take(&mut heard.lock().unwrap().0));
    std::process::Output {
        status,
        stdout,
        stderr,
    }
}

pub fn gate_checks_command(subcommand: &str) -> std::process::Command {
    let mut command = std::process::Command::new(gate_checks());
    command
        .arg(subcommand)
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    command
}
