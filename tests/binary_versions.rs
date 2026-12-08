#![cfg(unix)]
//! `doctor` compares the version of the running coordinator with the version
//! recorded in the binary each installed hook names (roadmap I5, ADR 0025).
//! Two binaries of different versions and a real daemon: the hook binary is
//! a copy of this build, then a small file holding another version's
//! marker at the same path. Doctor never runs the binary it inspects, only
//! reads the file for its marker, so the stand-in does not need to run.

mod support;

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

const PREFIX: &[u8] = b"langspan-binary-version=";
const VERSION: &str = env!("CARGO_PKG_VERSION");
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    base: PathBuf,
    daemon: Option<Child>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ls-ver-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home")).unwrap();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
        let base = fs::canonicalize(base).unwrap();
        Self { base, daemon: None }
    }
    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }
    fn repo(&self) -> PathBuf {
        let root = self.base.join("app");
        fs::create_dir_all(&root).unwrap();
        assert!(
            Process::new("git")
                .args(["init", "--quiet"])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
        root
    }
    /// A copy of this build at `keg/bin/langspan`, as a package manager
    /// would lay it out.
    fn keg(&self) -> PathBuf {
        let bin = self.base.join("keg/bin");
        fs::create_dir_all(&bin).unwrap();
        let copy = bin.join("langspan");
        fs::copy(env!("CARGO_BIN_EXE_langspan"), &copy).unwrap();
        copy
    }
    fn start(&mut self) {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.base.join("home"));
        self.daemon = Some(
            command
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while !self.state_dir().join("daemon.sock").exists()
            || langspan::ipc::client::status_from(&self.state_dir(), &[]).is_err()
        {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    /// `doctor --json` for `root`: its exit code and findings.
    fn doctor(&self, root: &Path) -> (Option<i32>, Vec<(bool, String)>) {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.base.join("home"));
        let output = command
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["doctor", "--json", "--root"])
            .arg(root)
            .arg("--home")
            .arg(self.base.join("home"))
            .arg("--state-dir")
            .arg(self.state_dir())
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("doctor --json: {output:?}"));
        let findings = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|finding| {
                (
                    finding["ok"].as_bool().unwrap(),
                    finding["detail"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        (output.status.code(), findings)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// Replace `binary` with a small file that records version `to` as a build
/// does: the marker between NULs, among other bytes. Doctor only reads the
/// file for its marker, so this stands in for a whole rewritten build; each
/// test's doctor also reads the real copy of this build.
fn rewrite_version(binary: &Path, to: &str) {
    let mut bytes = b"\x7fELF stand-in\0".to_vec();
    bytes.extend_from_slice(PREFIX);
    bytes.extend_from_slice(to.as_bytes());
    bytes.extend_from_slice(b"\0trailing bytes\0");
    // A new file, as an upgrade writes one: never the inode a process maps.
    let temporary = binary.with_extension("new");
    fs::write(&temporary, bytes).unwrap();
    fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(temporary, binary).unwrap();
}

/// A version of the same length that orders after this one.
fn newer() -> String {
    let (major, rest) = VERSION.split_once('.').unwrap();
    let major: u32 = major.parse().unwrap();
    let newer = format!("{}.{rest}", major + 1);
    assert_eq!(newer.len(), VERSION.len(), "pick another rewrite");
    newer
}

/// The same length, every digit zero: older unless this is 0.0.0.
fn older() -> String {
    let older: String = VERSION
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    assert_ne!(older, VERSION);
    older
}

fn version_line<'a>(findings: &'a [(bool, String)], binary: &Path) -> &'a (bool, String) {
    let named = format!("{}, version", binary.display());
    findings
        .iter()
        .find(|(_, text)| text.starts_with("Hooks (claude-code)") && text.contains(&named))
        .unwrap_or_else(|| panic!("no version finding for {}: {findings:#?}", binary.display()))
}

#[test]
fn doctor_names_the_coordinator_and_hook_versions_and_fails_when_they_differ() {
    let mut fixture = Fixture::new("d");
    let root = fixture.repo();
    let keg = fixture.keg();
    let installed = support::output_once_not_busy(|| {
        let mut command = Process::new(&keg);
        support::in_home(&mut command, &fixture.base.join("home"));
        command
            .args([
                "hooks",
                "install",
                "claude-code",
                "--workspace",
                "app",
                "--root",
            ])
            .arg(&root)
            .arg("--apply")
            .arg("--state-dir")
            .arg(fixture.state_dir());
        command
    });
    assert!(installed.status.success(), "{installed:?}");
    fixture.start();

    // The same version: reported, nothing to fix about it.
    let (_, findings) = fixture.doctor(&root);
    assert!(
        findings.iter().any(|(ok, text)| *ok
            && text.starts_with(&format!("Coordinator version {VERSION}, process "))),
        "{findings:#?}"
    );
    let (ok, text) = version_line(&findings, &keg);
    assert!(ok, "{text}");
    assert!(text.contains(&format!("version {VERSION}")), "{text}");

    // The hooks' binary is upgraded; the coordinator still runs the old one.
    let newer = newer();
    rewrite_version(&keg, &newer);
    let (code, findings) = fixture.doctor(&root);
    assert_eq!(code, Some(1), "{findings:#?}");
    let (ok, text) = version_line(&findings, &keg);
    assert!(!ok, "{text}");
    assert!(text.contains(&format!("version {newer}")), "{text}");
    assert!(
        text.contains(&format!(
            "the coordinator, version {VERSION}, is older than this binary; restart it"
        )),
        "{text}"
    );

    // The reverse: the hooks name a binary older than the coordinator.
    let older = older();
    rewrite_version(&keg, &older);
    let (code, findings) = fixture.doctor(&root);
    assert_eq!(code, Some(1), "{findings:#?}");
    let (ok, text) = version_line(&findings, &keg);
    assert!(!ok, "{text}");
    assert!(
        text.contains(&format!(
            "version {older}; the coordinator, version {VERSION}, is newer than this binary"
        )),
        "{text}"
    );
}

/// Point `event`'s hooks in the settings at `path` to `to` instead of
/// `from`, leaving every other event's as installed.
fn repoint_event(path: &Path, event: &str, from: &Path, to: &Path) {
    let mut settings: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let (from, to) = (from.to_str().unwrap(), to.to_str().unwrap());
    let mut changed = 0;
    for group in settings["hooks"][event].as_array_mut().unwrap() {
        for hook in group["hooks"].as_array_mut().unwrap() {
            let command = hook["command"].as_str().unwrap();
            assert!(command.contains(from), "{command}");
            hook["command"] = Value::String(command.replace(from, to));
            changed += 1;
        }
    }
    assert!(changed > 0, "no {event} hook in {}", path.display());
    fs::write(path, serde_json::to_string_pretty(&settings).unwrap()).unwrap();
}

#[test]
fn doctor_compares_the_binary_of_every_hook_event_not_only_the_first() {
    let mut fixture = Fixture::new("e");
    let root = fixture.repo();
    let keg = fixture.keg();
    let home = fixture.base.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    for args in [
        vec![
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "app",
            "--root",
            root.to_str().unwrap(),
            "--apply",
        ],
        vec![
            "install",
            "--hosts",
            "claude-code",
            "--home",
            home.to_str().unwrap(),
            "--apply",
        ],
    ] {
        let installed = support::output_once_not_busy(|| {
            let mut command = Process::new(&keg);
            support::in_home(&mut command, &home);
            command
                .env("LANGSPAN_AUTOSTART", "off")
                .args(&args)
                .arg("--state-dir")
                .arg(fixture.state_dir());
            command
        });
        assert!(installed.status.success(), "{args:?}: {installed:?}");
    }
    // An older binary, which only the admission hook still names: the
    // first event, SessionStart, names the coordinator's version.
    let old_bin = fixture.base.join("old/bin");
    fs::create_dir_all(&old_bin).unwrap();
    let old = old_bin.join("langspan");
    let older = older();
    rewrite_version(&old, &older);
    repoint_event(
        &root.join(".claude/settings.local.json"),
        "PreToolUse",
        &keg,
        &old,
    );
    repoint_event(
        &home.join(".claude/settings.json"),
        "PreToolUse",
        &keg,
        &old,
    );
    fixture.start();

    let (code, findings) = fixture.doctor(&root);
    assert_eq!(code, Some(1), "{findings:#?}");
    let named = format!("{}, version {older}", old.display());
    let stale = findings
        .iter()
        .find(|(_, text)| text.contains(&named))
        .unwrap_or_else(|| panic!("no finding for {}: {findings:#?}", old.display()));
    assert!(!stale.0, "{}", stale.1);
    for label in ["Hooks (claude-code)", "User-level hooks (claude-code)"] {
        assert!(stale.1.contains(label), "{label}: {}", stale.1);
    }
    assert!(stale.1.contains("is newer than this binary"), "{}", stale.1);
    // The binary the other events name still matches, once.
    let current = format!("{}, version {VERSION}, as the coordinator's", keg.display());
    assert_eq!(
        findings
            .iter()
            .filter(|(ok, text)| *ok && text.contains(&current))
            .count(),
        1,
        "{findings:#?}"
    );
}

#[test]
fn doctor_finishes_when_a_later_hook_event_names_a_fifo_or_a_missing_file() {
    let mut fixture = Fixture::new("f");
    let root = fixture.repo();
    let keg = fixture.keg();
    let home = fixture.base.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    for args in [
        vec![
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "app",
            "--root",
            root.to_str().unwrap(),
            "--apply",
        ],
        vec![
            "install",
            "--hosts",
            "claude-code",
            "--home",
            home.to_str().unwrap(),
            "--apply",
        ],
    ] {
        let installed = support::output_once_not_busy(|| {
            let mut command = Process::new(&keg);
            support::in_home(&mut command, &home);
            command
                .env("LANGSPAN_AUTOSTART", "off")
                .args(&args)
                .arg("--state-dir")
                .arg(fixture.state_dir());
            command
        });
        assert!(installed.status.success(), "{args:?}: {installed:?}");
    }
    // A FIFO with no writer, which a blocking open would wait on forever.
    let fifo = fixture.base.join("fifo-langspan");
    assert!(
        Process::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let missing = fixture.base.join("gone/langspan");
    repoint_event(
        &root.join(".claude/settings.local.json"),
        "PostToolUse",
        &keg,
        &fifo,
    );
    repoint_event(
        &home.join(".claude/settings.json"),
        "PostToolUse",
        &keg,
        &missing,
    );
    fixture.start();

    let (code, findings) = fixture.doctor(&root);
    assert_eq!(code, Some(1), "{findings:#?}");
    let unread = findings
        .iter()
        .find(|(_, text)| text.contains(&format!("{} could not be read", fifo.display())))
        .unwrap_or_else(|| panic!("no finding for the FIFO: {findings:#?}"));
    assert!(!unread.0, "{}", unread.1);
    assert!(unread.1.contains("not a regular file"), "{}", unread.1);
    // Neither install's summary passes while one event's executable is
    // not a file.
    let project = findings
        .iter()
        .find(|(_, text)| text.starts_with("claude-code hooks installed for"))
        .unwrap_or_else(|| panic!("{findings:#?}"));
    assert!(!project.0, "{}", project.1);
    assert!(project.1.contains("no longer exists"), "{}", project.1);
    let user = findings
        .iter()
        .find(|(_, text)| text.starts_with("claude-code: user-level hooks installed"))
        .unwrap_or_else(|| panic!("{findings:#?}"));
    assert!(!user.0, "{}", user.1);
    assert!(user.1.contains("no longer exists"), "{}", user.1);
}

#[test]
fn doctor_says_when_a_hook_binary_records_no_version() {
    let mut fixture = Fixture::new("u");
    let root = fixture.repo();
    let keg = fixture.keg();
    let installed = support::output_once_not_busy(|| {
        let mut command = Process::new(&keg);
        support::in_home(&mut command, &fixture.base.join("home"));
        command
            .args([
                "hooks",
                "install",
                "claude-code",
                "--workspace",
                "app",
                "--root",
            ])
            .arg(&root)
            .arg("--apply")
            .arg("--state-dir")
            .arg(fixture.state_dir());
        command
    });
    assert!(installed.status.success(), "{installed:?}");
    fixture.start();
    // A build from before the marker: the same file without it.
    let mut bytes = fs::read(&keg).unwrap();
    let at = bytes
        .windows(PREFIX.len())
        .position(|window| window == PREFIX)
        .unwrap();
    bytes[at] = b'L';
    fs::write(&keg, bytes).unwrap();
    let (code, findings) = fixture.doctor(&root);
    assert_eq!(code, Some(1), "{findings:#?}");
    let text = findings
        .iter()
        .find(|(_, text)| text.starts_with("Hooks (claude-code)"))
        .unwrap_or_else(|| panic!("{findings:#?}"));
    assert!(!text.0, "{}", text.1);
    assert!(text.1.contains("does not record its version"), "{}", text.1);
}

/// Run the installed `event` hook command from `settings` as the host does
/// (`sh -c`, the event on stdin) and return its output.
fn run_installed_hook(
    settings: &Path,
    event: &str,
    root: &Path,
    home: &Path,
) -> std::process::Output {
    use std::io::Write;
    let parsed: Value = serde_json::from_str(&fs::read_to_string(settings).unwrap()).unwrap();
    let raw = parsed["hooks"][event][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    // Insert the test budget before the trailing `# langspan-hook` comment so
    // `sh -c` passes it to the installed binary instead of commenting it out.
    let command = match raw.split_once(" #") {
        Some((body, comment)) => format!("{body} --budget-ms 4000 #{comment}"),
        None => format!("{raw} --budget-ms 4000"),
    };
    let mut shell = Process::new("sh");
    support::in_home(&mut shell, home);
    let mut child = shell
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
        .args(["-c", &command])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let body = serde_json::json!({
        "hook_event_name": event,
        "session_id": "upgrade-1",
        "cwd": root,
        "source": "startup",
    });
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Roadmap I5: hooks installed before an upgrade name the package manager's
/// stable path, so after the binary there is replaced and the coordinator
/// restarted they still reach it. The process and files are what is under
/// test: a new file at the same path, a new coordinator process.
#[test]
fn hooks_installed_before_an_upgrade_keep_working_after_the_binary_is_replaced_and_the_coordinator_restarted()
 {
    let mut fixture = Fixture::new("u");
    let root = fixture.repo();
    let keg = fixture.keg();
    let home = fixture.base.join("home");
    let installed = support::output_once_not_busy(|| {
        let mut command = Process::new(&keg);
        support::in_home(&mut command, &home);
        command
            .args([
                "hooks",
                "install",
                "claude-code",
                "--workspace",
                "app",
                "--root",
            ])
            .arg(&root)
            .arg("--apply")
            .arg("--state-dir")
            .arg(fixture.state_dir());
        command
    });
    assert!(installed.status.success(), "{installed:?}");
    let settings = root.join(".claude/settings.local.json");
    fixture.start();
    let before = run_installed_hook(&settings, "SessionStart", &root, &home);
    assert!(before.status.success(), "before the upgrade: {before:?}");

    // The upgrade: a new file at the same path, then a restarted coordinator.
    let upgraded = fixture.base.join("keg/bin/langspan.upgraded");
    fs::copy(env!("CARGO_BIN_EXE_langspan"), &upgraded).unwrap();
    fs::rename(&upgraded, &keg).unwrap();
    // Warm the replaced binary once so first-execution OS verification does
    // not run inside the hook's budget (and handle transient ETXTBSY).
    let warmed = support::output_once_not_busy(|| {
        let mut command = Process::new(&keg);
        command.arg("--version");
        command
    });
    assert!(warmed.status.success(), "warm upgraded binary: {warmed:?}");
    if let Some(mut daemon) = fixture.daemon.take() {
        let _ = daemon.kill();
        let _ = daemon.wait();
    }
    let _ = fs::remove_file(fixture.state_dir().join("daemon.sock"));
    fixture.start();

    let after = run_installed_hook(&settings, "SessionStart", &root, &home);
    assert!(after.status.success(), "after the upgrade: {after:?}");
    assert_eq!(
        before.stdout.is_empty(),
        after.stdout.is_empty(),
        "{before:?} / {after:?}"
    );
    let (code, findings) = fixture.doctor(&root);
    assert!(
        findings
            .iter()
            .all(|(ok, text)| *ok || !text.contains("version")),
        "{code:?} {findings:#?}"
    );
}
