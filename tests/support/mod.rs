//! Shared by the integration tests: a remote which asks for credentials
//! (loopback only), process checks, and a home of the test's own.

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};

/// A loopback HTTP server that asks for Basic authentication on every
/// request, so Git consults its credential helpers. It records whether a
/// request carried credentials, never their value.
#[allow(dead_code)]
pub fn asks_for_credentials() -> (String, std::sync::mpsc::Receiver<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut authorised = false;
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
                authorised |= line.to_ascii_lowercase().starts_with("authorization:");
                line.clear();
            }
            let _ = sent.send(authorised);
            let mut stream = stream;
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"t\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    (format!("http://{address}/repo.git"), seen)
}

/// Points `command` at `home` as its user home, with every host location
/// LangSpan reads inside it (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`,
/// `GEMINI_CLI_HOME`) and no state-directory default from the environment.
/// Cursor's location follows `HOME`. A test that runs `doctor` or a
/// user-level command through this sees only what it put in `home`, never
/// the machine's own install (issue #108), nor its agents: `PATH` is
/// [`path_without_agents`]. `home` need not exist.
#[allow(dead_code)] // Not every test that includes this module runs `doctor`.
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
#[allow(dead_code)]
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

#[allow(dead_code)]
pub fn launch_path(bin: &std::path::Path) -> std::ffi::OsString {
    std::env::join_paths([
        bin,
        std::path::Path::new("/usr/bin"),
        std::path::Path::new("/bin"),
    ])
    .unwrap()
}

/// A child process a test started, such as a coordinator, killed and reaped
/// when this is dropped: on success, a failed assertion or any other panic
/// (issue #239). `std::process::Child` alone does neither, so a test that
/// keeps a bare `Child` past a statement that can panic leaves the process
/// running.
#[allow(dead_code)] // Not every test that includes this module starts a process.
pub struct Owned(Option<std::process::Child>);
#[allow(dead_code)]
impl Owned {
    /// Starts `command` and owns the process from the moment it exists.
    pub fn spawn(command: &mut std::process::Command) -> Self {
        Self(Some(command.spawn().expect("start the child process")))
    }
    pub fn child(&mut self) -> &mut std::process::Child {
        self.0
            .as_mut()
            .expect("the child process was already stopped")
    }
    pub fn id(&self) -> u32 {
        self.0.as_ref().map_or(0, std::process::Child::id)
    }
    /// Kills and reaps the process now. Stopping one that is already gone
    /// does nothing.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    /// Gives up ownership, for a test that waits for the process itself.
    pub fn wait_with_output(mut self) -> std::process::Output {
        self.0
            .take()
            .expect("the child process was already stopped")
            .wait_with_output()
            .expect("wait for the child process")
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
#[allow(dead_code)]
pub struct Followers(pub std::path::PathBuf);

#[cfg(unix)]
#[allow(dead_code)]
impl Followers {
    fn running(&self) -> bool {
        std::process::Command::new("pgrep")
            .args(["-f", "--", &self.pattern()])
            .output()
            .is_ok_and(|out| out.status.success())
    }

    fn pattern(&self) -> String {
        format!("--state-dir {} promote --follow", self.0.display())
    }
}

#[cfg(unix)]
impl Drop for Followers {
    fn drop(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while self.running() && std::time::Instant::now() < deadline {
            let _ = std::process::Command::new("pkill")
                .args(["-KILL", "-f", "--", &self.pattern()])
                .status();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            std::thread::panicking() || !self.running(),
            "a promotion follower for {} outlived its test",
            self.0.display()
        );
    }
}

/// Creates `path` as a directory only this user can use, as the coordinator
/// requires of its state directory: mode 0700 on Unix, an owner-only access
/// list on Windows.
#[allow(dead_code)] // Not every test that includes this module makes a state directory.
pub fn private_dir(path: &std::path::Path) {
    #[cfg(unix)]
    {
        std::fs::create_dir(path).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(path, mode).unwrap();
    }
    #[cfg(windows)]
    langspan_windows::create_private_directory(path).unwrap();
}

#[allow(dead_code)]
pub fn scratch_dir(prefix: &str) -> std::path::PathBuf {
    #[cfg(unix)]
    let parent = scratch_root(std::env::var_os(SCRATCH_ROOT).as_deref());
    #[cfg(not(unix))]
    let parent = std::env::temp_dir();
    scratch_dir_in(&parent, prefix)
}

static SHORT_ROOTS: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

pub const SCRATCH_ROOT: &str = "LANGSPAN_TEST_SCRATCH_ROOT";
pub const SCRATCH_ROOT_NAME_MAX: usize = 4;

#[cfg(unix)]
#[allow(dead_code)]
pub fn scratch_root(given: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    let tmp = std::fs::canonicalize("/tmp").unwrap();
    given
        .and_then(|root| std::fs::canonicalize(root).ok())
        .filter(|root| {
            root.is_dir()
                && root.parent() == Some(tmp.as_path())
                && root
                    .file_name()
                    .is_some_and(|name| name.len() <= SCRATCH_ROOT_NAME_MAX)
        })
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
}

#[cfg(unix)]
fn under_tmp_or_scratch_root(parent: Option<&std::path::Path>) -> bool {
    let Some(parent) = parent else { return false };
    let tmp = std::fs::canonicalize("/tmp").ok();
    tmp.as_deref() == Some(parent)
        || tmp.is_some_and(|tmp| scratch_root(Some(parent.as_os_str())) == parent && parent != tmp)
}

#[cfg(unix)]
#[allow(dead_code)]
pub fn adopt_scratch_dir(path: &std::path::Path) {
    let path = std::fs::canonicalize(path).unwrap();
    if under_tmp_or_scratch_root(path.parent()) {
        SHORT_ROOTS.lock().unwrap().push(path);
    }
}

#[allow(dead_code)]
pub fn scratch_dir_in(parent: &std::path::Path, prefix: &str) -> std::path::PathBuf {
    use std::hash::{BuildHasher, RandomState};

    const ATTEMPTS: u32 = 64;
    let parent = std::fs::canonicalize(parent).unwrap();
    for _ in 0..ATTEMPTS {
        let suffix = RandomState::new().hash_one(()) as u32;
        let path = parent.join(format!("{prefix}-{suffix:08x}"));
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&path)
        };
        #[cfg(windows)]
        let created = langspan_windows::create_private_directory(&path);
        match created {
            Ok(()) => {
                #[cfg(unix)]
                if under_tmp_or_scratch_root(Some(&parent)) {
                    SHORT_ROOTS.lock().unwrap().push(path.clone());
                }
                return path;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("create {}: {error}", path.display()),
        }
    }
    panic!(
        "could not create a fresh {prefix} directory in {} after {ATTEMPTS} attempts",
        parent.display()
    )
}

/// A path `ls-NAME-PID-N` in the system's temporary directory, canonical
/// (so it matches what the coordinator records on macOS, where `/tmp` is a
/// link) and unique to this process and call. It isn't created.
#[allow(dead_code)] // Not every test that includes this module needs one.
pub fn scratch_path(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!(
            "ls-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
}

/// Runs `langspan --state-dir STATE ARGS` with autostart off and returns
/// its exit code, stdout and stderr.
#[allow(dead_code)] // Not every test that includes this module runs the CLI.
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

#[allow(dead_code)] // Not every test that includes this module checks a process.
#[cfg(unix)]
pub fn alive(pid: i32) -> bool {
    rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid).unwrap()).is_ok()
}

/// Whether `pid` is still running: gone, or a zombie no parent has reaped
/// yet, is not. A process orphaned to an init that does not reap (some
/// Linux containers) stays a zombie, and [`alive`] still finds it. Use this
/// to wait for a process to end.
#[allow(dead_code)] // Not every test that includes this module waits for a process.
#[cfg(unix)]
pub fn running(pid: i32) -> bool {
    if !alive(pid) {
        return false;
    }
    let state = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    let state = String::from_utf8_lossy(&state.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

/// Runs a command built fresh by `make`, retrying while Linux says the
/// program is busy (ETXTBSY). A test that copies a binary and runs it can hit
/// this: a process another test thread forks while the copy is still open for
/// writing holds that descriptor until it execs, which takes moments.
#[allow(dead_code)] // Not every test that includes this module runs a copied binary.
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

/// Waits for `ready` to return `Ok`, looking every 20 ms, and returns its
/// value. After `limit` it fails, naming `what` it waited for and the last
/// `Err` it saw. Use it, not a fixed sleep, before an assertion (issue
/// #310): it ends once the condition holds, and on a loaded machine it waits
/// up to the whole limit instead of a guess.
#[allow(dead_code)] // Not every test that includes this module waits.
#[track_caller]
pub fn wait_for<T>(
    what: &str,
    limit: std::time::Duration,
    mut ready: impl FnMut() -> Result<T, String>,
) -> T {
    let deadline = std::time::Instant::now() + limit;
    loop {
        match ready() {
            Ok(value) => return value,
            Err(seen) => assert!(
                std::time::Instant::now() < deadline,
                "waited {limit:?} for {what}; last saw: {seen}"
            ),
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// As [`wait_for`], for a condition with nothing to report.
#[allow(dead_code)]
#[track_caller]
pub fn wait_until(what: &str, limit: std::time::Duration, mut done: impl FnMut() -> bool) {
    wait_for(what, limit, || {
        if done() {
            Ok(())
        } else {
            Err("not yet".into())
        }
    });
}

#[cfg(unix)]
#[allow(dead_code)]
pub fn fixture_entered(state: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = state.join(name);
    wait_until(name, std::time::Duration::from_secs(30), || path.exists());
    path
}

#[cfg(unix)]
#[allow(dead_code)]
pub fn release_fixture(path: &std::path::Path) {
    std::os::unix::net::UnixDatagram::unbound()
        .unwrap()
        .send_to(b"release", path)
        .unwrap();
}

/// Checks that `holds` stays true for the whole `period`, looking every
/// 20 ms, and fails the first time it doesn't, naming `what`. This is for a
/// test whose subject is that something does not happen within a stated
/// time, such as no second run or no fetch during a back-off: the period is
/// part of the assertion. Wait for a positive sign first where there is one.
#[allow(dead_code)]
#[track_caller]
pub fn holds_for(what: &str, period: std::time::Duration, mut holds: impl FnMut() -> bool) {
    let started = std::time::Instant::now();
    loop {
        assert!(
            holds(),
            "{what}: no longer true {:?} into the {period:?} it must hold for",
            started.elapsed()
        );
        if started.elapsed() >= period {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Waits until `sample` has returned the same value for `quiet`, and returns
/// that value: for a count a burst of activity raises, read once the burst
/// is over. Fails after `limit` if it never stays still that long.
#[allow(dead_code)]
#[track_caller]
pub fn settles<T: PartialEq + std::fmt::Debug>(
    what: &str,
    quiet: std::time::Duration,
    limit: std::time::Duration,
    mut sample: impl FnMut() -> T,
) -> T {
    let deadline = std::time::Instant::now() + limit;
    let mut value = sample();
    let mut since = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let now = sample();
        if now != value {
            assert!(
                std::time::Instant::now() < deadline,
                "{what} was still changing after {limit:?}: {now:?}"
            );
            value = now;
            since = std::time::Instant::now();
        } else if since.elapsed() >= quiet {
            return value;
        }
    }
}

/// Sets `"owner_grants"` to `on` in `state_dir/config.json`, keeping its
/// other keys, as the owner does around an owner-grant command (issue #335).
/// The coordinator reads it again for each one, so this works while it runs.
#[allow(dead_code)]
pub fn owner_grants(state_dir: &std::path::Path, on: bool) {
    let path = state_dir.join("config.json");
    let mut config = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap(),
        Err(_) => serde_json::json!({}),
    };
    config["owner_grants"] = serde_json::Value::Bool(on);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // On Windows the file inherits the state directory's owner-only access list.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&path)
        .unwrap()
        .write_all(config.to_string().as_bytes())
        .unwrap();
}

/// How long a test waits for a coordinator it started to answer, at most
/// (issue #887): a guard against a hang, not a margin. On a machine busy
/// with other builds a start can take far longer than any fixed margin, and
/// how long it takes is not what any test checks.
#[allow(dead_code)]
pub const DAEMON_START_HANG: std::time::Duration = std::time::Duration::from_secs(300);

/// Waits for the coordinator at `state_dir` to answer a status request, up
/// to `DAEMON_START_HANG`. A socket file alone isn't enough: a killed
/// coordinator leaves one behind. With the process at hand, use
/// [`daemon_started`], which also fails at once if it exits.
#[allow(dead_code)]
#[track_caller]
pub fn daemon_ready(state_dir: &std::path::Path) {
    socket_fits(state_dir);
    let status = langspan::protocol::Request::new("read", langspan_core::Command::Status);
    wait_for(
        &format!("the coordinator at {} to answer", state_dir.display()),
        DAEMON_START_HANG,
        || {
            langspan::ipc::client::call(state_dir, &status)
                .map(drop)
                .map_err(|error| error.to_string())
        },
    );
}

#[allow(dead_code)]
fn git_command(root: &std::path::Path, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    command
}

/// Runs `git -C root ARGS` as user `t`, without the machine's system or
/// global Git configuration, and returns its stdout. Fails the test, with
/// Git's output, unless it succeeds.
#[allow(dead_code)]
#[track_caller]
pub fn git(root: &std::path::Path, args: &[&str]) -> String {
    let output = git_command(root, args).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// As [`git`], with fixed author and committer dates so commit IDs stay the
/// same across runs.
#[allow(dead_code)]
#[track_caller]
pub fn git_fixed_date(root: &std::path::Path, args: &[&str]) -> String {
    let output = git_command(root, args)
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// As [`git`], returning whether Git succeeded and its trimmed stdout instead
/// of failing the test on a non-zero exit (for tests that trigger a merge
/// conflict).
#[allow(dead_code)]
pub fn try_git(root: &std::path::Path, args: &[&str]) -> (bool, String) {
    let output = git_command(root, args).output().unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    )
}

/// Starts `langspan daemon` for `state_dir` with autostart off and its
/// output discarded, and returns it once it answers a status request. It is
/// killed when dropped.
#[allow(dead_code)]
#[track_caller]
pub fn coordinator(state_dir: &std::path::Path) -> Owned {
    socket_fits(state_dir);
    let stderr = std::fs::File::create(daemon_stderr(state_dir)).unwrap();
    let mut daemon = Owned::spawn(
        std::process::Command::new(langspan_executable())
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(state_dir)
            .stdout(std::process::Stdio::null())
            .stderr(stderr),
    );
    daemon_started(state_dir, &mut daemon);
    let _ = std::fs::remove_file(daemon_stderr(state_dir));
    daemon
}

pub const SOCKET_PATH_MAX: usize = 100;
pub const MACOS_TEMP_ROOT: usize = 56;

#[allow(dead_code)]
#[track_caller]
pub fn socket_fits<P: AsRef<std::path::Path>>(state_dir: P) -> P {
    #[cfg(unix)]
    {
        let socket = resolved_socket(state_dir.as_ref());
        let in_short = SHORT_ROOTS
            .lock()
            .unwrap()
            .iter()
            .any(|dir| socket.starts_with(dir));
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        assert!(
            in_short
                || !std::fs::canonicalize("/tmp")
                    .ok()
                    .is_some_and(|tmp| tmp != temp && socket.starts_with(&tmp)),
            "{}: test state under /tmp must come from support::scratch_dir so its socket length is measured the same on Linux and macOS; use support::scratch_dir(prefix)",
            state_dir.as_ref().display()
        );
        let length = socket_length_on_macos(state_dir.as_ref());
        assert!(
            length <= SOCKET_PATH_MAX,
            "{}/daemon.sock would be {length} bytes on macOS (temporary directory {MACOS_TEMP_ROOT} bytes, /tmp 12), over the {SOCKET_PATH_MAX} the coordinator accepts, which is stricter than macOS's 104-byte sun_path.\nUse support::scratch_dir with a short prefix, or shorten the name.",
            state_dir.as_ref().display()
        );
    }
    state_dir
}

#[cfg(unix)]
#[allow(dead_code)]
fn resolved_socket(state_dir: &std::path::Path) -> std::path::PathBuf {
    let mut existing = std::path::absolute(state_dir).unwrap();
    let mut rest = Vec::new();
    let resolved = loop {
        if let Ok(resolved) = std::fs::canonicalize(&existing) {
            break resolved;
        }
        match existing.file_name() {
            Some(name) => rest.push(name.to_owned()),
            None => break existing,
        }
        existing.pop();
    };
    rest.iter()
        .rev()
        .fold(resolved, |path, name| path.join(name))
        .join("daemon.sock")
}

#[cfg(unix)]
#[allow(dead_code)]
pub fn socket_length_on_macos(state_dir: &std::path::Path) -> usize {
    let socket = resolved_socket(state_dir);
    let short = SHORT_ROOTS.lock().unwrap().clone();
    if short.iter().any(|dir| socket.starts_with(dir)) {
        let tmp = std::fs::canonicalize("/tmp").unwrap();
        let below = socket.strip_prefix(&tmp).unwrap();
        return "/private/tmp".len() + 1 + below.as_os_str().len();
    }
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    if let Ok(below) = socket.strip_prefix(&temp) {
        return temp.as_os_str().len().max(MACOS_TEMP_ROOT) + 1 + below.as_os_str().len();
    }
    socket.as_os_str().len()
}

fn daemon_stderr(state_dir: &std::path::Path) -> std::path::PathBuf {
    let mut path = state_dir.as_os_str().to_owned();
    path.push(".stderr");
    path.into()
}

/// Waits for the coordinator `daemon` started at `state_dir` to answer a
/// status request, for as long as its process runs (issue #887): on a
/// machine busy with other builds its start can take well over any fixed
/// margin, and how long it takes is not what any test checks. It fails at
/// once if the process exits, and after `DAEMON_START_HANG` if it never
/// answers.
#[allow(dead_code)]
#[track_caller]
pub fn daemon_started(state_dir: &std::path::Path, daemon: &mut Owned) {
    socket_fits(state_dir);
    let status = langspan::protocol::Request::new("read", langspan_core::Command::Status);
    wait_for(
        &format!("the coordinator at {} to answer", state_dir.display()),
        DAEMON_START_HANG,
        || {
            if let Ok(Some(exit)) = daemon.child().try_wait() {
                panic!(
                    "the coordinator at {} exited before it answered: {exit}\n{}",
                    state_dir.display(),
                    std::fs::read_to_string(daemon_stderr(state_dir)).unwrap_or_default()
                );
            }
            langspan::ipc::client::call(state_dir, &status)
                .map(drop)
                .map_err(|error| error.to_string())
        },
    );
}

/// Runs one `langspan hook VENDOR --state-dir STATE --workspace WORKSPACE
/// --root ROOT EXTRA` with autostart off, a 4 s budget unless EXTRA sets
/// one, and `event` as JSON on stdin, and returns its exit status, stdout
/// and stderr.
#[allow(dead_code)]
pub fn hook_call(
    state_dir: &std::path::Path,
    vendor: &str,
    workspace: &str,
    root: &std::path::Path,
    extra: &[&str],
    event: &serde_json::Value,
) -> std::process::Output {
    hook_output(
        &mut hook_command(state_dir, vendor, workspace, root, extra),
        event,
    )
}

const CLEAR_TEST_HOST_ANCESTOR: &str = "";

/// The command [`hook_call`] runs, for a test that changes its environment
/// before [`hook_output`] runs it.
#[allow(dead_code)]
pub fn hook_command(
    state_dir: &std::path::Path,
    vendor: &str,
    workspace: &str,
    root: &std::path::Path,
    extra: &[&str],
) -> std::process::Command {
    let max_budget_ms = langspan::hook::MAX_BUDGET.as_millis().to_string();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_HOST_PID", CLEAR_TEST_HOST_ANCESTOR)
        .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
        .args(["hook", vendor, "--state-dir"])
        .arg(state_dir)
        .args(["--workspace", workspace, "--root"])
        .arg(root)
        .args(extra);
    if !extra.contains(&"--budget-ms") {
        command.args(["--budget-ms", &max_budget_ms]);
    }
    command
}

/// Runs a hook `command` with `event` as JSON on stdin and returns its exit
/// status, stdout and stderr.
#[allow(dead_code)]
pub fn hook_output(
    command: &mut std::process::Command,
    event: &serde_json::Value,
) -> std::process::Output {
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Waits up to 30 s for the coordinator at `state_dir` to record an event
/// that `matches`, and returns it.
#[allow(dead_code)]
#[track_caller]
pub fn event_recorded(
    state_dir: &std::path::Path,
    what: &str,
    mut matches: impl FnMut(&langspan_core::Event) -> bool,
) -> langspan_core::RecordedEvent {
    let mut after = 0;
    wait_for(
        &format!("the event {what}"),
        std::time::Duration::from_secs(30),
        || {
            let page = langspan::protocol::Request::new(
                "events",
                langspan_core::Command::Events { after, limit: 1000 },
            );
            let events = match langspan::ipc::client::call(state_dir, &page)
                .map_err(|error| error.to_string())?
                .outcome
            {
                langspan_core::Outcome::Events { events } => events,
                other => return Err(format!("{other:?}")),
            };
            after = events.last().map_or(after, |event| event.seq);
            events
                .into_iter()
                .find(|recorded| matches(&recorded.event))
                .ok_or_else(|| format!("no such event up to sequence {after}"))
        },
    )
}

/// Waits up to 10 s for process `pid` to end (see [`running`]).
#[allow(dead_code)]
#[cfg(unix)]
#[track_caller]
pub fn process_gone(pid: i32) {
    wait_until(
        &format!("process {pid} to end"),
        std::time::Duration::from_secs(10),
        || !running(pid),
    );
}

/// Waits until the wall clock reaches the next whole second: for a test of
/// a window given in RFC 3339 to the second, so what happened before the
/// call falls in an earlier second than what happens after it.
#[allow(dead_code)]
pub fn next_wall_second() {
    let second = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let start = second();
    wait_until(
        "the wall clock's next second",
        std::time::Duration::from_secs(5),
        || second() > start,
    );
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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
