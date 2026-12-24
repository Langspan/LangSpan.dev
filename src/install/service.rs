//! The coordinator as a per-user login service (issue #159): a LaunchAgent
//! on macOS and a `systemd --user` unit on Linux. `langspan setup` writes
//! and starts it; `langspan uninstall --apply` stops and removes it.
//!
//! The service runs one installed binary as `langspan daemon --state-dir
//! DIR`, restarts it when it fails, and appends its output to `daemon.log`
//! in that state directory. LangSpan recognizes its own file by the marker
//! line it writes and leaves any other file at the same path alone.

use crate::install::user_install::detect::UserHome;
use crate::process::bounded::{self, BoundedOutput, Capture, Environment, RunError};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The LaunchAgent label, also its file name without `.plist`.
pub(crate) const LABEL: &str = "dev.langspan.coordinator";
/// The systemd unit name.
pub(crate) const UNIT: &str = "langspan.service";
/// The marker line in every file this module writes.
pub(crate) const MARKER: &str =
    "Written by `langspan setup`; `langspan uninstall --apply` removes it.";
/// The bound on one service-manager command.
pub(crate) const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
use crate::hosts::HOST_DIRS;
/// The largest service file read.
const MAX_FILE_BYTES: u64 = 64 << 10;

/// Which service manager this platform uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Manager {
    Launchd,
    Systemd,
}

impl Manager {
    /// The one for the platform this binary was built for.
    pub(crate) fn current() -> Option<Self> {
        if cfg!(target_os = "macos") {
            Some(Manager::Launchd)
        } else if cfg!(target_os = "linux") {
            Some(Manager::Systemd)
        } else {
            None
        }
    }

    /// Where the service file lives in `home`.
    pub(crate) fn file(self, home: &UserHome) -> PathBuf {
        match self {
            Manager::Launchd => home
                .home
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist")),
            Manager::Systemd => home
                .env_path("XDG_CONFIG_HOME")
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.home.join(".config"))
                .join("systemd/user")
                .join(UNIT),
        }
    }

    /// The service file's text for `executable` and `state_dir`, both
    /// absolute. `env` reads the environment setup runs with. The service
    /// keeps the usable directories of its `PATH` (see `service_path`), so a
    /// check the coordinator runs finds the same tools as one run from that
    /// shell, and each host directory override in `HOST_DIRS`, so the
    /// coordinator's host checks read the directories setup installed into.
    pub(crate) fn render(
        self,
        executable: &Path,
        state_dir: &Path,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<String, crate::Error> {
        let mut environment = Vec::new();
        if let Some(path) = env("PATH").as_deref().and_then(service_path) {
            environment.push(("PATH", path));
        }
        for name in HOST_DIRS {
            let Some(value) = env(name).filter(|value| !value.is_empty()) else {
                continue;
            };
            // `UserHome` takes a relative override as setup's working
            // directory resolves it; the service runs in `/`.
            let absolute = std::path::absolute(&value)?;
            let value = absolute
                .to_str()
                .ok_or_else(|| format!("{name}={} is not valid UTF-8", absolute.display()))?;
            if self == Manager::Systemd && !unit_value(value) {
                return Err(format!(
                    "cannot write a systemd unit with {name}={value}: it holds a control character, a quote, `\\`, `%` or `$`, which systemd would expand; choose another directory, then run setup again"
                )
                .into());
            }
            environment.push((name, value.to_owned()));
        }
        match self {
            Manager::Launchd => launch_agent(executable, state_dir, &environment),
            Manager::Systemd => systemd_unit(executable, state_dir, &environment),
        }
    }

    /// The state directory a service file this module wrote names, or
    /// `None` for a file it did not write.
    pub(crate) fn state_dir_of(self, text: &str) -> Option<PathBuf> {
        if !text.contains(MARKER) {
            return None;
        }
        match self {
            Manager::Launchd => {
                let rest = text.split_once("<string>--state-dir</string>")?.1;
                let value = rest.split_once("<string>")?.1.split_once("</string>")?.0;
                Some(PathBuf::from(xml_unescape(value)))
            }
            Manager::Systemd => {
                let line = text.lines().find(|line| line.starts_with("ExecStart="))?;
                let value = line.split_once("--state-dir \"")?.1.split_once('"')?.0;
                Some(PathBuf::from(value))
            }
        }
    }
}

/// A LaunchAgent: started at login (`RunAtLoad`), started again when it
/// exits with a failure (`KeepAlive` / `SuccessfulExit` false).
fn launch_agent(
    executable: &Path,
    state_dir: &Path,
    environment: &[(&str, String)],
) -> Result<String, crate::Error> {
    let exe = xml_escape(text_of(executable)?);
    let dir = xml_escape(text_of(state_dir)?);
    let log = xml_escape(text_of(&crate::ipc::client::log_path(state_dir))?);
    let environment = if environment.is_empty() {
        String::new()
    } else {
        let entries: String = environment
            .iter()
            .map(|(name, value)| {
                format!(
                    "\t\t<key>{name}</key>\n\t\t<string>{}</string>\n",
                    xml_escape(value)
                )
            })
            .collect();
        format!("\t<key>EnvironmentVariables</key>\n\t<dict>\n{entries}\t</dict>\n")
    };
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- {MARKER} -->
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		<string>daemon</string>
		<string>--state-dir</string>
		<string>{dir}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ProcessType</key>
	<string>Background</string>
{environment}	<key>StandardOutPath</key>
	<string>{log}</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#
    ))
}

/// A `systemd --user` unit, wanted by `default.target` so it starts at
/// login, restarted five seconds after a failure.
fn systemd_unit(
    executable: &Path,
    state_dir: &Path,
    environment: &[(&str, String)],
) -> Result<String, crate::Error> {
    let exe = unit_word(executable)?;
    let dir = unit_word(state_dir)?;
    let log_path = crate::ipc::client::log_path(state_dir);
    let log = unit_word(&log_path)?;
    let environment: String = environment
        .iter()
        .map(|(name, value)| format!("Environment=\"{name}={value}\"\n"))
        .collect();
    Ok(format!(
        "# {MARKER}
[Unit]
Description=LangSpan coordinator
Documentation=https://langspan.dev

[Service]
Type=simple
ExecStart=\"{exe}\" daemon --state-dir \"{dir}\"
{environment}Restart=on-failure
RestartSec=5
StandardOutput=append:{log}
StandardError=append:{log}

[Install]
WantedBy=default.target
"
    ))
}

/// The directories of `search_path` a service can name unchanged, joined
/// with `:`, or `None` when none is left. A relative directory, which the
/// manager would resolve against `/`, is left out, as is one holding a
/// control character, a quote, `\`, `%` or `$`, which systemd would expand.
fn service_path(search_path: &str) -> Option<String> {
    let kept: Vec<&str> = search_path
        .split(':')
        .filter(|dir| dir.starts_with('/') && unit_value(dir))
        .collect();
    (!kept.is_empty()).then(|| kept.join(":"))
}

/// Whether systemd reads `value` unchanged inside a quoted
/// `Environment="NAME=value"`: no control character, quote, `\`, `%` or `$`.
fn unit_value(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\' | '%' | '$'))
}

fn text_of(path: &Path) -> Result<&str, crate::Error> {
    if !path.is_absolute() {
        return Err(format!("{} is not an absolute path", path.display()).into());
    }
    path.to_str()
        .ok_or_else(|| format!("{} is not valid UTF-8", path.display()).into())
}

/// A path as systemd reads it unchanged in `ExecStart=` and `append:`: no
/// whitespace, quote, backslash, `%` or `$`, which systemd would expand or
/// split.
fn unit_word(path: &Path) -> Result<&str, crate::Error> {
    let text = text_of(path)?;
    if let Some(bad) = text
        .chars()
        .find(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '\\' | '%' | '$'))
    {
        return Err(format!(
            "cannot write a systemd unit for {:?}: it contains {bad:?}. Choose a state directory and install location without spaces, quotes, `\\`, `%` or `$`",
            text
        )
        .into());
    }
    Ok(text)
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The service file's text, if there is one, read with the bounds `install`
/// uses.
pub(crate) fn read(path: &Path) -> Result<Option<String>, crate::Error> {
    crate::install::read_text(path)
}

/// Replaces a service file with `text` at once; a new file is owner-only.
/// `planned` is what the file held when setup showed its plan (`None`:
/// absent). If the file differs from that just before the rename, nothing
/// is written and the error says to run setup again, so an edit made while
/// setup waited is never overwritten.
pub(crate) fn write(path: &Path, planned: Option<&str>, text: &str) -> Result<(), crate::Error> {
    let refuse_changed = |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
        if now != planned.map(str::as_bytes) {
            return Err(format!(
                "{} changed after setup showed its plan; nothing was written. Run setup again to see the new plan",
                path.display()
            )
            .into());
        }
        Ok(text.as_bytes().to_vec())
    };
    crate::install::write_planned(path, planned.map(str::as_bytes), &refuse_changed)?;
    Ok(())
}

/// Whether a login service this module wrote is installed in `home` for
/// `state_dir`. Any failure to read it counts as not installed.
pub(crate) fn installed_for(home: &UserHome, state_dir: &Path) -> bool {
    let Some(manager) = Manager::current() else {
        return false;
    };
    let path = manager.file(home);
    let Ok(Some(text)) = read_bounded(&path) else {
        return false;
    };
    manager
        .state_dir_of(&text)
        .is_some_and(|named| crate::install::same_directory(&named, state_dir))
}

/// As `read`, for the hook's hot path: one bounded read, no other checks.
pub(crate) fn restart_command(home: &UserHome, state_dir: &Path) -> Option<String> {
    if !installed_for(home, state_dir) {
        return None;
    }
    Some(match Manager::current()? {
        Manager::Launchd => format!("`launchctl kickstart -k {}/{LABEL}`", launchd_domain()),
        Manager::Systemd => format!("`systemctl --user restart {UNIT}`"),
    })
}

fn read_bounded(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::File::open(path) {
        Ok(file) => {
            let mut text = String::new();
            file.take(MAX_FILE_BYTES).read_to_string(&mut text)?;
            Ok(Some(text))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// What a service-manager command did.
#[derive(Debug)]
pub(crate) struct Ran {
    pub success: bool,
    /// The start of its output, trimmed, for a message.
    pub said: String,
}

/// Runs `program` with `args`, bounded by `COMMAND_TIMEOUT`, with no
/// standard input. A program that cannot be started is an error.
pub(crate) fn run(program: &str, args: &[&str]) -> Result<Ran, crate::Error> {
    run_with_limit(program, args, 400)
}

fn run_with_limit(program: &str, args: &[&str], limit: usize) -> Result<Ran, crate::Error> {
    let output = bounded::run_program(
        program,
        args,
        Environment::default(),
        Instant::now() + COMMAND_TIMEOUT,
        Capture::Prefix(4096),
        Capture::Prefix(4096),
    )
    .map_err(|error| -> crate::Error {
        match error {
            RunError::Spawn(error) => format!("cannot run {program}: {error}").into(),
            other => std::io::Error::from(other).into(),
        }
    })?;
    let BoundedOutput::Exited {
        status,
        stdout,
        stderr,
    } = output
    else {
        return Err(format!(
            "{program} {} did not finish within {} seconds",
            args.join(" "),
            COMMAND_TIMEOUT.as_secs()
        )
        .into());
    };
    let mut said = String::new();
    for bytes in [&stdout, &stderr] {
        if let Ok(text) = std::str::from_utf8(bytes) {
            said.push_str(text);
        }
    }
    Ok(Ran {
        success: status.success(),
        said: said.trim().chars().take(limit).collect(),
    })
}

/// launchd's domain for this user's login session, `gui/UID`. Only macOS
/// has launchd: no other platform chooses [`Manager::Launchd`].
pub(crate) fn launchd_domain() -> String {
    #[cfg(unix)]
    let uid = rustix::process::getuid().as_raw().to_string();
    #[cfg(not(unix))]
    let uid = String::from("unknown");
    format!("gui/{uid}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartStep {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) ignore_failure: bool,
}

/// The steps that start an installed service file.
pub(crate) fn start_commands(manager: Manager, path: &Path, reload: bool) -> Vec<StartStep> {
    match manager {
        Manager::Launchd => {
            let domain = launchd_domain();
            let mut steps = Vec::new();
            if reload {
                steps.push(StartStep {
                    program: "launchctl".into(),
                    args: vec!["bootout".into(), format!("{domain}/{LABEL}")],
                    ignore_failure: true,
                });
            }
            steps.push(StartStep {
                program: "launchctl".into(),
                args: vec!["bootstrap".into(), domain, path.display().to_string()],
                ignore_failure: false,
            });
            steps
        }
        Manager::Systemd => vec![
            StartStep {
                program: "systemctl".into(),
                args: vec!["--user".into(), "daemon-reload".into()],
                ignore_failure: false,
            },
            StartStep {
                program: "systemctl".into(),
                args: vec!["--user".into(), "enable".into(), UNIT.into()],
                ignore_failure: false,
            },
            StartStep {
                program: "systemctl".into(),
                args: vec!["--user".into(), "restart".into(), UNIT.into()],
                ignore_failure: false,
            },
        ],
    }
}

/// The steps that stop a service and keep it from starting at login.
pub(crate) fn stop_commands(manager: Manager) -> Vec<(String, Vec<String>)> {
    match manager {
        Manager::Launchd => vec![(
            "launchctl".into(),
            vec!["bootout".into(), format!("{}/{LABEL}", launchd_domain())],
        )],
        Manager::Systemd => vec![(
            "systemctl".into(),
            vec![
                "--user".into(),
                "disable".into(),
                "--now".into(),
                UNIT.into(),
            ],
        )],
    }
}

/// Whether the service manager for this user can be reached at all: for
/// systemd, a user manager is running; launchd always is on macOS.
pub(crate) fn manager_available(manager: Manager) -> Result<(), String> {
    match manager {
        Manager::Launchd => Ok(()),
        Manager::Systemd => match run("systemctl", &["--user", "show", "--property=Version"]) {
            Ok(ran) if ran.success => Ok(()),
            Ok(ran) => Err(format!(
                "`systemctl --user` cannot reach a user manager: {}",
                ran.said
            )),
            Err(error) => Err(error.to_string()),
        },
    }
}

pub(crate) fn launch_agent_running_for(state_dir: &Path) -> Result<Option<bool>, crate::Error> {
    let target = format!("{}/{LABEL}", launchd_domain());
    let job = run_with_limit("launchctl", &["print", &target], 4096)?;
    if !job.success {
        if job
            .said
            .contains(&format!("Could not find service \"{LABEL}\" in domain"))
        {
            return Ok(None);
        }
        return Err(format!("Cannot check the loaded LaunchAgent {target}: {}", job.said).into());
    }
    let named = loaded_state_dir(&job.said).ok_or_else(|| {
        format!("Cannot verify the state directory of loaded LaunchAgent {target}")
    })?;
    if !crate::install::same_directory(named, state_dir) {
        return Err(format!("LaunchAgent {target} uses another state directory ({}). Run setup with that directory or use --home for a separate installation.", named.display()).into());
    }
    Ok(Some(
        job.said
            .lines()
            .any(|line| line.trim() == "state = running"),
    ))
}

fn loaded_state_dir(job: &str) -> Option<&Path> {
    let mut lines = job.lines();
    lines.find(|line| line.trim() == "arguments = {")?;
    let indent = lines.nth(1)?.strip_suffix("daemon")?;
    if !indent.trim().is_empty() || lines.next()?.strip_prefix(indent)? != "--state-dir" {
        return None;
    }
    let path = Path::new(lines.next()?.strip_prefix(indent)?);
    (path.is_absolute() && lines.next()?.trim() == "}").then_some(path)
}

pub(crate) fn systemd_running() -> bool {
    run("systemctl", &["--user", "is-active", "--quiet", UNIT]).is_ok_and(|ran| ran.success)
        && run("systemctl", &["--user", "is-enabled", "--quiet", UNIT]).is_ok_and(|ran| ran.success)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_service_outlives_its_manager_and_a_failed_manager_reports_its_output() {
        use rustix::process::{Pid, Signal, kill_process};

        let manager = run("/bin/sh", &["-c", "sleep 30 >/dev/null 2>&1 & echo $!"]).unwrap();
        assert!(manager.success);
        let service = Pid::from_raw(manager.said.parse().unwrap()).unwrap();
        kill_process(service, Signal::TERM).expect("service outlived the manager");

        let failed = run(
            "/bin/sh",
            &["-c", "printf ' out'; printf 'err ' >&2; exit 3"],
        )
        .unwrap();
        assert!(!failed.success);
        assert_eq!(failed.said, "outerr");
    }

    #[cfg(unix)]
    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[cfg(unix)]
    #[test]
    fn write_refuses_a_service_file_that_changed_after_the_plan() {
        let base = std::env::temp_dir().join(format!("ls-service-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let path = base.join("langspan.service");
        std::fs::write(&path, "edited\n").unwrap();
        let error = write(&path, Some("planned\n"), "new\n").unwrap_err();
        assert!(error.to_string().contains("changed"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited\n");
        let appeared = base.join("appeared.service");
        std::fs::write(&appeared, "not ours\n").unwrap();
        assert!(write(&appeared, None, "new\n").is_err());
        assert_eq!(std::fs::read_to_string(&appeared).unwrap(), "not ours\n");
        write(&path, Some("edited\n"), "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        let absent = base.join("absent.service");
        write(&absent, None, "new\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&absent).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn launch_agent_runs_the_daemon_at_login_and_after_a_failure() {
        let text = Manager::Launchd
            .render(
                Path::new("/opt/bin/langspan"),
                Path::new("/srv/a & b/.local/state/langspan"),
                &no_env,
            )
            .unwrap();
        let expected = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Written by `langspan setup`; `langspan uninstall --apply` removes it. -->
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>dev.langspan.coordinator</string>
	<key>ProgramArguments</key>
	<array>
		<string>/opt/bin/langspan</string>
		<string>daemon</string>
		<string>--state-dir</string>
		<string>/srv/a &amp; b/.local/state/langspan</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ProcessType</key>
	<string>Background</string>
	<key>StandardOutPath</key>
	<string>/srv/a &amp; b/.local/state/langspan/daemon.log</string>
	<key>StandardErrorPath</key>
	<string>/srv/a &amp; b/.local/state/langspan/daemon.log</string>
</dict>
</plist>
"#;
        assert_eq!(text, expected);
        assert_eq!(
            Manager::Launchd.state_dir_of(&text),
            Some(PathBuf::from("/srv/a & b/.local/state/langspan"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn launch_agent_escapes_markup_in_paths() {
        let text = Manager::Launchd
            .render(Path::new("/x/<y>/langspan"), Path::new("/s/'q\""), &no_env)
            .unwrap();
        assert!(text.contains("<string>/x/&lt;y&gt;/langspan</string>"));
        assert!(text.contains("<string>/s/&apos;q&quot;</string>"));
        assert_eq!(
            Manager::Launchd.state_dir_of(&text),
            Some(PathBuf::from("/s/'q\""))
        );
    }

    #[cfg(unix)]
    #[test]
    fn systemd_unit_names_the_binary_state_directory_and_log() {
        let text = Manager::Systemd
            .render(
                Path::new("/opt/bin/langspan"),
                Path::new("/home/u/.local/state/langspan"),
                &no_env,
            )
            .unwrap();
        assert!(text.starts_with("# Written by `langspan setup`"));
        assert!(text.contains(
            "ExecStart=\"/opt/bin/langspan\" daemon --state-dir \"/home/u/.local/state/langspan\"\n"
        ));
        assert!(text.contains("Restart=on-failure\n"));
        assert!(text.contains("StandardError=append:/home/u/.local/state/langspan/daemon.log\n"));
        assert!(text.contains("WantedBy=default.target\n"));
        assert_eq!(
            Manager::Systemd.state_dir_of(&text),
            Some(PathBuf::from("/home/u/.local/state/langspan"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn systemd_unit_refuses_paths_systemd_would_change() {
        for dir in ["/a b", "/a%h", "/a$HOME", "/a\"b", "/a\\b", "/a\nb"] {
            let error = Manager::Systemd
                .render(Path::new("/opt/langspan"), Path::new(dir), &no_env)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("cannot write a systemd unit"),
                "{dir:?}: {error}"
            );
        }
        assert!(
            Manager::Systemd
                .render(Path::new("relative/langspan"), Path::new("/s"), &no_env)
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn both_services_keep_the_tool_search_path_setup_ran_with() {
        let search = "/home/u/.cargo/bin:relative/bin:/opt/a b/bin:/x/%h:/y/$HOME:/usr/bin";
        let env = |name: &str| (name == "PATH").then(|| search.to_owned());
        let launchd = Manager::Launchd
            .render(Path::new("/opt/langspan"), Path::new("/s"), &env)
            .unwrap();
        assert!(
            launchd.contains(
                "\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>PATH</key>\n\t\t<string>/home/u/.cargo/bin:/opt/a b/bin:/usr/bin</string>\n\t</dict>\n"
            ),
            "{launchd}"
        );
        let systemd = Manager::Systemd
            .render(Path::new("/opt/langspan"), Path::new("/s"), &env)
            .unwrap();
        assert!(
            systemd.contains("Environment=\"PATH=/home/u/.cargo/bin:/opt/a b/bin:/usr/bin\"\n"),
            "{systemd}"
        );
        assert_eq!(
            Manager::Systemd.state_dir_of(&systemd),
            Some(PathBuf::from("/s"))
        );
        for manager in [Manager::Launchd, Manager::Systemd] {
            for search in [None, Some(""), Some("relative:/a\"b")] {
                let text = manager
                    .render(
                        Path::new("/opt/langspan"),
                        Path::new("/s"),
                        &|name: &str| search.filter(|_| name == "PATH").map(str::to_owned),
                    )
                    .unwrap();
                assert!(!text.contains("PATH"), "{search:?}: {text}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn both_services_keep_the_host_directories_setup_installed_into() {
        let env = |name: &str| match name {
            "PATH" => Some("/usr/bin".to_owned()),
            "CLAUDE_CONFIG_DIR" => Some("/cfg/claude & co".to_owned()),
            "CODEX_HOME" => Some("/cfg/codex".to_owned()),
            "ANTHROPIC_API_KEY" => Some("secret".to_owned()),
            _ => None,
        };
        let launchd = Manager::Launchd
            .render(Path::new("/opt/langspan"), Path::new("/s"), &env)
            .unwrap();
        assert!(
            launchd.contains(
                "\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>PATH</key>\n\t\t<string>/usr/bin</string>\n\t\t<key>CLAUDE_CONFIG_DIR</key>\n\t\t<string>/cfg/claude &amp; co</string>\n\t\t<key>CODEX_HOME</key>\n\t\t<string>/cfg/codex</string>\n\t</dict>\n"
            ),
            "{launchd}"
        );
        let systemd_env = |name: &str| match name {
            "CLAUDE_CONFIG_DIR" => Some("/cfg/claude co".to_owned()),
            "CODEX_HOME" => Some("/cfg/codex".to_owned()),
            _ => None,
        };
        let systemd = Manager::Systemd
            .render(Path::new("/opt/langspan"), Path::new("/s"), &systemd_env)
            .unwrap();
        assert!(
            systemd.contains(
                "Environment=\"CLAUDE_CONFIG_DIR=/cfg/claude co\"\nEnvironment=\"CODEX_HOME=/cfg/codex\"\n"
            ),
            "{systemd}"
        );
        for text in [&launchd, &systemd] {
            assert!(!text.contains("secret"), "{text}");
        }
        let error = Manager::Systemd
            .render(
                Path::new("/opt/langspan"),
                Path::new("/s"),
                &|name: &str| (name == "CODEX_HOME").then(|| "/cfg/$HOME".to_owned()),
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("CODEX_HOME"), "{error}");
        let relative = Manager::Launchd
            .render(
                Path::new("/opt/langspan"),
                Path::new("/s"),
                &|name: &str| (name == "CODEX_HOME").then(|| "rel/codex".to_owned()),
            )
            .unwrap();
        let absolute = std::path::absolute("rel/codex").unwrap();
        assert!(
            relative.contains(&format!("<string>{}</string>", absolute.display())),
            "{relative}"
        );
    }

    #[test]
    fn a_file_without_the_marker_is_not_ours() {
        let text = "[Service]\nExecStart=\"/x\" daemon --state-dir \"/s\"\n";
        assert_eq!(Manager::Systemd.state_dir_of(text), None);
        assert_eq!(Manager::Launchd.state_dir_of("<plist/>"), None);
    }

    #[test]
    fn start_commands_mark_only_launchd_bootout_as_ignore_failure() {
        let launchd = start_commands(Manager::Launchd, Path::new("/tmp/test.plist"), true);
        assert_eq!(launchd.len(), 2);
        assert!(launchd[0].ignore_failure);
        assert_eq!(launchd[0].args[0], "bootout");
        assert!(!launchd[1].ignore_failure);
        assert_eq!(launchd[1].args[0], "bootstrap");

        let systemd = start_commands(Manager::Systemd, Path::new("/tmp/test.service"), false);
        assert_eq!(systemd.len(), 3);
        assert!(systemd.iter().all(|step| !step.ignore_failure));
    }
}
