#![cfg(unix)]
//! tmux pane adapter for swarm runs (ADR 0063).
//!
//! Unix only: native Windows does not provide tmux (ADR 0055). Every tmux
//! invocation passes argv directly without a shell.

mod handoff;
pub(crate) use handoff::Visit;

use crate::process::{
    bounded::{self, BoundedOutput, Capture},
    terminal,
};
use std::{
    ffi::{OsStr, OsString},
    fmt, fs,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

/// Default wall-clock limit for each tmux invocation.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(3);

#[cfg(debug_assertions)]
const CALL_TIMEOUT_OVERRIDE_ENV: &str = "LANGSPAN_TEST_SWARM_CALL_MS";
#[cfg(debug_assertions)]
const MIN_CALL_TIMEOUT_OVERRIDE: Duration = Duration::from_millis(1);
#[cfg(debug_assertions)]
const MAX_CALL_TIMEOUT_OVERRIDE: Duration = Duration::from_secs(30);

#[cfg(debug_assertions)]
fn validate_call_timeout(timeout: Duration) -> Option<Duration> {
    (MIN_CALL_TIMEOUT_OVERRIDE..=MAX_CALL_TIMEOUT_OVERRIDE)
        .contains(&timeout)
        .then_some(timeout)
}

#[cfg(debug_assertions)]
fn parse_call_timeout_override(value: Option<&str>) -> Option<Duration> {
    value
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .and_then(validate_call_timeout)
}

#[cfg(debug_assertions)]
fn call_timeout_from_env() -> Option<Duration> {
    parse_call_timeout_override(
        crate::text::test_setting::var(CALL_TIMEOUT_OVERRIDE_ENV)
            .ok()
            .as_deref(),
    )
}

/// Maximum bytes kept from stdout or stderr of one tmux invocation (4 KiB).
pub(crate) const OUTPUT_LIMIT: usize = 4096;

const PREFIX: Capture = Capture::Prefix(OUTPUT_LIMIT);
const COMPLETE: Capture = Capture::Complete(OUTPUT_LIMIT);

/// Minimum upstream tmux release version (`new-session -e` and stable `-p` options).
pub(crate) const MIN_VERSION: (u32, u32) = (3, 2);

/// Minimum OpenBSD base release carrying tmux 3.2+.
const MIN_OPENBSD_VERSION: (u32, u32) = (7, 0);

/// Maximum bytes read from `/etc/os-release`.
const OS_RELEASE_LIMIT: usize = 8192;

/// Pane-local option tagging every pane created by a LangSpan swarm.
pub const SWARM_PANE_OPTION: &str = "@langspan-swarm";

/// Session/window option carrying the terminal title in private mode.
pub(crate) const TITLE_OPTION: &str = "@langspan_title";

/// Fallback install instructions when the platform package manager is unknown.
const TMUX_INSTALL_PAGE: &str = "https://github.com/tmux/tmux/wiki/Installing";

/// Scope flag for one option in [`PRIVATE_OPTIONS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionScope {
    /// Server-wide option (`set-option -s`).
    Server,
    /// Global session option (`set-option -g`).
    GlobalSession,
    /// Global window option (`set-option -gw`).
    GlobalWindow,
}

impl OptionScope {
    fn set_flag(self) -> &'static str {
        match self {
            Self::Server => "-s",
            Self::GlobalSession => "-g",
            Self::GlobalWindow => "-gw",
        }
    }
}

/// One pinned option applied only to LangSpan's private tmux server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrivateOption {
    pub scope: OptionScope,
    pub name: &'static str,
    pub value: &'static str,
}

/// Pinned options for LangSpan's private tmux server (`-f /dev/null`).
///
/// Never applied to an enclosing owner tmux server.
pub const PRIVATE_OPTIONS: &[PrivateOption] = &[
    PrivateOption {
        scope: OptionScope::Server,
        name: "escape-time",
        value: "0",
    },
    PrivateOption {
        scope: OptionScope::Server,
        name: "extended-keys",
        value: "on",
    },
    PrivateOption {
        scope: OptionScope::GlobalSession,
        name: "set-titles",
        value: "on",
    },
    PrivateOption {
        scope: OptionScope::GlobalSession,
        name: "set-titles-string",
        value: "#{@langspan_title}",
    },
    PrivateOption {
        scope: OptionScope::GlobalWindow,
        name: "remain-on-exit",
        value: "on",
    },
    PrivateOption {
        scope: OptionScope::GlobalWindow,
        name: "pane-border-status",
        value: "top",
    },
    PrivateOption {
        scope: OptionScope::GlobalWindow,
        name: "pane-border-format",
        value: " #{pane_title} ",
    },
    PrivateOption {
        scope: OptionScope::GlobalSession,
        name: "status",
        value: "off",
    },
    PrivateOption {
        scope: OptionScope::GlobalSession,
        name: "mouse",
        value: "on",
    },
];

/// Parsed `tmux -V` version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TmuxVersion {
    /// Upstream release or snapshot such as `tmux 3.8`, `tmux 3.2a`, or `tmux next-3.4`.
    Release { major: u32, minor: u32 },
    /// OpenBSD base tmux such as `tmux openbsd-7.4`.
    OpenBsd { major: u32, minor: u32 },
}

impl TmuxVersion {
    /// Reports whether this version meets the minimum supported tmux 3.2 requirement.
    pub fn is_supported(&self) -> bool {
        match *self {
            Self::Release { major, minor } => (major, minor) >= MIN_VERSION,
            Self::OpenBsd { major, minor } => (major, minor) >= MIN_OPENBSD_VERSION,
        }
    }
}

impl fmt::Display for TmuxVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Release { major, minor } => write!(f, "{major}.{minor}"),
            Self::OpenBsd { major, minor } => write!(f, "openbsd-{major}.{minor}"),
        }
    }
}

/// Which tmux server a [`Tmux`] handle talks to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// LangSpan's own server selected via `-L <socket_name>` and started with `-f /dev/null`.
    Private { socket_name: String },
    /// The owner's existing tmux session, reached through the captured `TMUX` socket.
    Enclosing { session_id: String },
}

/// Environment snapshot used by [`Tmux`] when locating and invoking `tmux`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TmuxEnv {
    /// Value of `TMUX` (used only for detecting and talking to an enclosing server).
    pub tmux: Option<OsString>,
    /// Value of `TMUX_PANE` (used only during detection).
    pub tmux_pane: Option<OsString>,
    /// Optional `TMUX_TMPDIR` passed to every spawned `tmux` command.
    pub tmux_tmpdir: Option<PathBuf>,
    /// Optional `HOME` passed to every spawned `tmux` command.
    pub home: Option<PathBuf>,
    /// Optional `PATH` used to resolve `tmux` and forwarded to created panes.
    pub path: Option<OsString>,
    #[cfg(debug_assertions)]
    pub call_timeout: Option<Duration>,
}

impl TmuxEnv {
    /// Captures the current process environment.
    pub fn current() -> Self {
        Self {
            tmux: std::env::var_os("TMUX").filter(|v| !v.is_empty()),
            tmux_pane: std::env::var_os("TMUX_PANE").filter(|v| !v.is_empty()),
            tmux_tmpdir: std::env::var_os("TMUX_TMPDIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            home: std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            path: search_path(),
            #[cfg(debug_assertions)]
            call_timeout: call_timeout_from_env(),
        }
    }

    #[cfg(debug_assertions)]
    fn validated_call_timeout(&self) -> Option<Duration> {
        self.call_timeout.and_then(validate_call_timeout)
    }

    #[cfg(debug_assertions)]
    pub(crate) fn call_timeout(&self) -> Duration {
        self.validated_call_timeout().unwrap_or(CALL_TIMEOUT)
    }

    #[cfg(not(debug_assertions))]
    pub(crate) fn call_timeout(&self) -> Duration {
        CALL_TIMEOUT
    }
}

/// Specification for one pane created inside a swarm window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneSpec {
    /// Working directory passed to `-c`.
    pub cwd: PathBuf,
    /// Title applied via `select-pane -T`.
    pub title: String,
    /// Command and arguments executed directly without a shell after `--`.
    pub argv: Vec<OsString>,
    /// Extra `-e KEY=VALUE` environment variables passed to the pane.
    pub env: Vec<(String, OsString)>,
}

/// Identifiers returned when tmux creates a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedPane {
    pub window_id: String,
    pub pane_id: String,
    pub pid: u32,
}

/// Typed errors returned by the tmux adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TmuxError {
    /// `tmux` was not found on `PATH`.
    Missing { install_command: &'static str },
    /// `tmux` is installed but older than 3.2.
    UnsupportedVersion {
        found: String,
        install_command: &'static str,
    },
    /// A tmux command exceeded its bounded call timeout.
    TimedOut {
        command: String,
        timeout: Duration,
        stderr: String,
    },
    /// `tmux` exited with a non-zero status.
    CommandFailed {
        command: String,
        code: Option<i32>,
        stderr: String,
    },
    /// `tmux` output did not match the expected format.
    InvalidOutput { command: String, output: String },
    /// A caller supplied an invalid argument (for example, an empty command or bad env key).
    InvalidArgument(String),
    /// An operation restricted to LangSpan's private server was requested on the owner's server.
    RefusedOnEnclosing,
    /// Starting or reading from `tmux` failed with an OS error.
    Io { command: String, message: String },
}

impl fmt::Display for TmuxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing { install_command } => {
                write!(
                    f,
                    "tmux is required to start a swarm; install it with: {install_command}"
                )
            }
            Self::UnsupportedVersion {
                found,
                install_command,
            } => {
                write!(
                    f,
                    "tmux {found} is too old; LangSpan requires tmux {}.{} or later; install a newer version with: {install_command}",
                    MIN_VERSION.0, MIN_VERSION.1
                )
            }
            Self::TimedOut {
                command,
                timeout,
                stderr,
            } => {
                write!(
                    f,
                    "tmux {command} timed out after {} ms",
                    timeout.as_millis()
                )?;
                if !stderr.is_empty() {
                    write!(f, ": {stderr}")?;
                }
                Ok(())
            }
            Self::CommandFailed {
                command,
                code,
                stderr,
            } => {
                let status = code.map_or_else(|| "signal".to_owned(), |c| format!("exit {c}"));
                if stderr.is_empty() {
                    write!(f, "tmux {command} failed ({status})")
                } else {
                    write!(f, "tmux {command} failed ({status}): {stderr}")
                }
            }
            Self::InvalidOutput { command, output } => {
                write!(f, "tmux {command} returned unexpected output: {output:?}")
            }
            Self::InvalidArgument(message) => f.write_str(message),
            Self::RefusedOnEnclosing => {
                f.write_str("refusing to stop the owner's enclosing tmux server")
            }
            Self::Io { command, message } => {
                write!(f, "cannot run tmux {command}: {message}")
            }
        }
    }
}

impl std::error::Error for TmuxError {}

/// Adapter for running bounded, argv-only commands against a private or enclosing tmux server.
#[derive(Clone, Debug)]
pub struct Tmux {
    program: PathBuf,
    target: Target,
    timeout: Duration,
    env: TmuxEnv,
}

impl Tmux {
    /// Detects whether this process is inside the owner's tmux or should use a
    /// private server for `state_dir`, verifying tmux 3.2+ is available.
    pub fn detect(state_dir: &Path) -> Result<Self, TmuxError> {
        Self::detect_with_env(state_dir, &TmuxEnv::current())
    }

    /// Detects the tmux target using an explicit [`TmuxEnv`].
    pub fn detect_with_env(state_dir: &Path, env: &TmuxEnv) -> Result<Self, TmuxError> {
        let program =
            resolve_program("tmux", env.path.as_deref()).ok_or_else(|| TmuxError::Missing {
                install_command: install_command(),
            })?;

        let timeout = env.call_timeout();
        let probe = Self {
            program: program.clone(),
            target: Target::Private {
                socket_name: private_socket_name(state_dir),
            },
            timeout,
            env: env.clone(),
        };
        probe.check_version()?;

        if let (Some(tmux_var), Some(pane_var)) = (&env.tmux, &env.tmux_pane)
            && !tmux_var.is_empty()
            && !pane_var.is_empty()
        {
            let output = tmux_output(
                &program,
                "display-message",
                probe.timeout,
                PREFIX,
                |command| {
                    apply_common_env(command, env);
                    command
                        .env("TMUX", tmux_var)
                        .args(["display-message", "-p", "-t"])
                        .arg(pane_var)
                        .arg("#{session_id}");
                },
            )?;
            let session_id = output.trim();
            if !session_id.starts_with('$') || session_id.len() < 2 {
                return Err(TmuxError::InvalidOutput {
                    command: "display-message".into(),
                    output,
                });
            }
            return Ok(Self {
                program,
                target: Target::Enclosing {
                    session_id: session_id.to_owned(),
                },
                timeout,
                env: env.clone(),
            });
        }

        Ok(probe)
    }

    /// Builds a handle targeting a specific private `-L` socket with explicit environment.
    pub fn private_with_env(socket_name: impl Into<String>, env: TmuxEnv) -> Self {
        let program =
            resolve_program("tmux", env.path.as_deref()).unwrap_or_else(|| PathBuf::from("tmux"));
        let timeout = env.call_timeout();
        Self {
            program,
            target: Target::Private {
                socket_name: socket_name.into(),
            },
            timeout,
            env,
        }
    }

    /// Overrides the per-call timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub(crate) fn call_timeout(&self) -> Duration {
        self.timeout
    }

    /// Returns the server target selected for this adapter.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// Runs `tmux -V` and checks that the installed version is at least 3.2.
    pub fn check_version(&self) -> Result<TmuxVersion, TmuxError> {
        let output = match tmux_output(&self.program, "-V", self.timeout, PREFIX, |command| {
            apply_common_env(command, &self.env);
            command.arg("-V").env_remove("TMUX").env_remove("TMUX_PANE");
        }) {
            Ok(out) => out,
            Err(TmuxError::Io { .. }) => {
                return Err(TmuxError::Missing {
                    install_command: install_command(),
                });
            }
            Err(other) => return Err(other),
        };
        let version = parse_version(&output)?;
        if !version.is_supported() {
            return Err(TmuxError::UnsupportedVersion {
                found: version.to_string(),
                install_command: install_command(),
            });
        }
        Ok(version)
    }

    /// Opens the swarm's window with its initial control pane.
    ///
    /// In private mode, starts the `-L` server with `-f /dev/null`, applies
    /// [`PRIVATE_OPTIONS`], creates session `langspan-<swarm_id>`, and tags the
    /// pane with `@langspan-swarm`. In enclosing mode, opens one new window in
    /// the owner's session and sets only pane-local options on that pane.
    pub fn open_swarm_window(
        &self,
        swarm_id: &str,
        state_dir: &Path,
        size: (u16, u16),
        control: &PaneSpec,
    ) -> Result<CreatedPane, TmuxError> {
        validate_swarm_id(swarm_id)?;
        validate_pane_spec(control)?;
        let env_pairs = pane_env_pairs(swarm_id, state_dir, &self.env, &control.env)?;

        let created = match &self.target {
            Target::Private { .. } => {
                let out = self.output("new-session", self.timeout, PREFIX, |command| {
                    command
                        .args(["-f", "/dev/null", "start-server"])
                        .args(private_option_chain_args());
                    command.args([
                        ";",
                        "new-session",
                        "-d",
                        "-s",
                        &session_name(swarm_id),
                        "-x",
                        &size.0.max(1).to_string(),
                        "-y",
                        &size.1.max(1).to_string(),
                    ]);
                    push_pane_env_args(command, &env_pairs);
                    push_pane_command(command, control);
                })?;
                parse_created_pane("new-session", &out)?
            }
            Target::Enclosing { session_id } => {
                let out = self.output("new-window", self.timeout, PREFIX, |command| {
                    let target_session = format!("{session_id}:");
                    command.args(["new-window", "-d", "-t", &target_session, "-n", "LangSpan"]);
                    push_pane_env_args(command, &env_pairs);
                    push_pane_command(command, control);
                })?;
                parse_created_pane("new-window", &out)?
            }
        };

        self.configure_pane(&created.pane_id, swarm_id, &control.title)?;
        Ok(created)
    }

    /// Splits `target_pane` to start an agent pane in the same swarm window,
    /// applying pane-local `remain-on-exit`, `@langspan-swarm`, and the pane title.
    pub fn split_pane(
        &self,
        target_pane: &str,
        swarm_id: &str,
        state_dir: &Path,
        spec: &PaneSpec,
    ) -> Result<CreatedPane, TmuxError> {
        validate_swarm_id(swarm_id)?;
        validate_pane_spec(spec)?;
        let env_pairs = pane_env_pairs(swarm_id, state_dir, &self.env, &spec.env)?;

        let out = self.output("split-window", self.timeout, PREFIX, |command| {
            command.args(["split-window", "-d", "-t", target_pane]);
            push_pane_env_args(command, &env_pairs);
            push_pane_command(command, spec);
        })?;
        let created = parse_created_pane("split-window", &out)?;
        self.configure_pane(&created.pane_id, swarm_id, &spec.title)?;
        Ok(created)
    }

    /// Applies the swarm layout to `window_id`: control pane on top at 30%
    /// height (`main-pane-height 30%`) with agent panes side by side below
    /// (`main-horizontal`). Uses window-local `-w` so global options stay untouched.
    pub fn apply_swarm_layout(&self, window_id: &str) -> Result<(), TmuxError> {
        let width = self.run(
            "display-message",
            &["display-message", "-p", "-t", window_id, "#{window_width}"],
        )?;
        let width: u32 = width.trim().parse().map_err(|_| TmuxError::InvalidOutput {
            command: "display-message".into(),
            output: width,
        })?;
        let layout = if width < 120 {
            "tiled"
        } else {
            "main-horizontal"
        };
        self.run(
            "select-layout",
            &[
                "set-option",
                "-w",
                "-t",
                window_id,
                "main-pane-height",
                "30%",
                ";",
                "select-layout",
                "-t",
                window_id,
                layout,
            ],
        )?;
        Ok(())
    }

    pub(crate) fn closed_member_panes(
        &self,
        terminal: &langspan_core::SwarmTerminal,
        swarm: &langspan_core::Swarm,
    ) -> Result<Vec<String>, TmuxError> {
        validate_swarm_id(&swarm.swarm_id)?;
        let row_with_tag_match = format!(
            "#{{pane_id}} #{{pane_dead}} #{{pane_pid}} #{{window_id}} #{{==:#{{@langspan-swarm}},{}}}",
            swarm.swarm_id
        );
        let output = self.output("list-panes", self.timeout, COMPLETE, |command| {
            command.args([
                "list-panes",
                "-s",
                "-t",
                &terminal.control_pane,
                "-F",
                &row_with_tag_match,
            ]);
        })?;
        let mut panes = std::collections::BTreeMap::new();
        let mut own_control = false;
        for row in output.lines() {
            let fields_preserving_empty_dead_pane_pid: Vec<_> = row.split(' ').collect();
            let [pane, dead @ ("0" | "1"), pid, window, tagged @ ("0" | "1")] =
                fields_preserving_empty_dead_pane_pid.as_slice()
            else {
                return Err(TmuxError::InvalidOutput {
                    command: "list-panes".into(),
                    output,
                });
            };
            if *pane == terminal.control_pane
                && *window == terminal.window_id
                && *dead == "0"
                && *tagged == "1"
                && pid.parse().ok() == Some(std::process::id())
            {
                own_control = true;
            }
            panes.insert(*pane, *dead == "1" && *tagged == "1");
        }
        let locally_tagged = |pane: &str| match self.pane_swarm_tag(pane) {
            Ok(tag) => Ok(tag.as_deref() == Some(swarm.swarm_id.as_str())),
            Err(TmuxError::InvalidOutput { output, .. }) if output == "\n" => Ok(false),
            Err(err) => Err(err),
        };
        if !own_control || !locally_tagged(&terminal.control_pane)? {
            return Ok(Vec::new());
        }
        let mut closed = Vec::new();
        for member in &swarm.members {
            if member.exit_reason == Some(langspan_core::SwarmExitReason::PaneClosed) {
                continue;
            }
            if let Some(pane) = &member.pane {
                let is_closed = match panes.get(pane.pane_id.as_str()) {
                    None => true,
                    Some(true) => locally_tagged(&pane.pane_id)?,
                    Some(false) => false,
                };
                if is_closed {
                    closed.push(member.reservation.name.clone());
                }
            }
        }
        Ok(closed)
    }

    pub(crate) fn pane_output_times(
        &self,
        terminal: &langspan_core::SwarmTerminal,
    ) -> Result<std::collections::BTreeMap<String, u64>, TmuxError> {
        let rows = self.output("list-panes", self.timeout, COMPLETE, |cmd| {
            cmd.args([
                "list-panes",
                "-t",
                &terminal.window_id,
                "-F",
                "#{pane_id} #{pane_last_output_time}",
            ]);
        })?;
        Ok(rows
            .lines()
            .filter_map(|row| {
                let (pane, output) = row.split_once(' ')?;
                Some((pane.to_owned(), output.parse().ok()?))
            })
            .collect())
    }

    pub(crate) fn control_pid(
        &self,
        terminal: &langspan_core::SwarmTerminal,
        swarm_id: &str,
    ) -> Result<Option<u32>, TmuxError> {
        let pane = &terminal.control_pane;
        let found = self.run(
            "display-message",
            &[
                "display-message",
                "-p",
                "-t",
                pane,
                "#{pane_id} #{window_id} #{pane_dead} #{pane_pid}",
            ],
        )?;
        let mut fields = found.split_whitespace();
        if fields.next() != Some(pane)
            || fields.next() != Some(&terminal.window_id)
            || fields.next() != Some("0")
        {
            return Ok(None);
        }
        let pid = fields
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .ok_or_else(|| TmuxError::InvalidOutput {
                command: "display-message".into(),
                output: found.clone(),
            })?;
        Ok((self.pane_swarm_tag(pane)?.as_deref() == Some(swarm_id)).then_some(pid))
    }

    pub(crate) fn member_process(&self, pane: &str) -> Result<(bool, Option<u32>), TmuxError> {
        let row = self.run(
            "display-message",
            &[
                "display-message",
                "-p",
                "-t",
                pane,
                "#{pane_id} #{pane_dead} #{pane_pid}",
            ],
        )?;
        let mut fields = row.split_whitespace();
        if fields.next() == Some(pane) {
            match fields.next() {
                Some("1") => return Ok((true, None)),
                Some("0") => {
                    if let Some(pid) = fields.next().and_then(|v| v.parse().ok()) {
                        return Ok((false, Some(pid)));
                    }
                }
                _ => {}
            }
        }
        Err(TmuxError::InvalidOutput {
            command: "display-message".into(),
            output: row,
        })
    }

    /// Reads the pane-local `@langspan-swarm` option on `pane_id`.
    ///
    /// Never inherits a session or global `@langspan-swarm` value. Returns
    /// `Ok(None)` when the pane exists without a pane-local tag, and `Err`
    /// when the pane does not exist or tmux fails.
    pub fn pane_swarm_tag(&self, pane_id: &str) -> Result<Option<String>, TmuxError> {
        let output = self.run(
            "show-options",
            &[
                "display-message",
                "-p",
                "-t",
                pane_id,
                "#{pane_id}",
                ";",
                "show-options",
                "-pqv",
                "-t",
                pane_id,
                SWARM_PANE_OPTION,
            ],
        )?;
        // -q hides missing targets as well as absent options.
        if let Some((found, value)) = output.split_once('\n')
            && found == pane_id
            && found.starts_with('%')
            && output.len() < OUTPUT_LIMIT
        {
            return Ok(value.strip_suffix('\n').map(str::to_owned));
        }
        Err(TmuxError::InvalidOutput {
            command: "show-options".into(),
            output,
        })
    }

    /// Kills `pane_id` only after re-reading its pane-local `@langspan-swarm`
    /// tag and confirming it equals `swarm_id`. Returns `Ok(false)` without
    /// acting if the tag is missing or differs.
    pub fn kill_swarm_pane(&self, pane_id: &str, swarm_id: &str) -> Result<bool, TmuxError> {
        validate_swarm_id(swarm_id)?;
        if self.pane_swarm_tag(pane_id)?.as_deref() != Some(swarm_id) {
            return Ok(false);
        }
        self.run("kill-pane", &["kill-pane", "-t", pane_id])?;
        Ok(true)
    }

    /// Focuses `pane_id` only after re-reading its pane-local `@langspan-swarm`
    /// tag and confirming it equals `swarm_id`. Returns `Ok(false)` without
    /// acting if the tag is missing or differs.
    pub fn focus_swarm_pane(&self, pane_id: &str, swarm_id: &str) -> Result<bool, TmuxError> {
        validate_swarm_id(swarm_id)?;
        if self.pane_swarm_tag(pane_id)?.as_deref() != Some(swarm_id) {
            return Ok(false);
        }
        self.run("select-pane", &["select-pane", "-t", pane_id])?;
        Ok(true)
    }

    /// Renames `window_id` to `name` to surface waiting status in the owner's
    /// tmux window list.
    ///
    /// Note: tmux's `rename-window` also turns `automatic-rename` off for that
    /// window only, leaving global and other windows' options unchanged.
    pub fn rename_window(&self, window_id: &str, name: &str) -> Result<(), TmuxError> {
        self.output("rename-window", self.timeout, PREFIX, |command| {
            command
                .args(["rename-window", "-t", window_id, "--"])
                .arg(escape_tmux_arg(OsStr::new(name)));
        })?;
        Ok(())
    }

    /// Sets [`TITLE_OPTION`] on `target` in private mode so `set-titles-string`
    /// updates the outer terminal's title. Refuses on an enclosing server.
    pub fn set_private_title(&self, target: &str, title: &str) -> Result<(), TmuxError> {
        if matches!(self.target, Target::Enclosing { .. }) {
            return Err(TmuxError::RefusedOnEnclosing);
        }
        self.output("set-option", self.timeout, PREFIX, |command| {
            command
                .args(["set-option", "-t", target, TITLE_OPTION])
                .arg(escape_tmux_arg(OsStr::new(title)));
        })?;
        Ok(())
    }

    /// Selects `window_id` in the target tmux server.
    pub(crate) fn select_window(&self, window_id: &str) -> Result<(), TmuxError> {
        self.run("select-window", &["select-window", "-t", window_id])?;
        Ok(())
    }

    /// Stops LangSpan's private tmux server. Always returns
    /// [`TmuxError::RefusedOnEnclosing`] for an enclosing owner server.
    pub fn kill_server(&self) -> Result<(), TmuxError> {
        if matches!(self.target, Target::Enclosing { .. }) {
            return Err(TmuxError::RefusedOnEnclosing);
        }
        self.run("kill-server", &["kill-server"])?;
        Ok(())
    }

    /// Sets pane-local `remain-on-exit`, `@langspan-swarm`, and pane title on `pane_id`.
    fn configure_pane(&self, pane_id: &str, swarm_id: &str, title: &str) -> Result<(), TmuxError> {
        self.output("set-option", self.timeout, PREFIX, |command| {
            command
                .args([
                    "set-option",
                    "-p",
                    "-t",
                    pane_id,
                    "remain-on-exit",
                    "on",
                    ";",
                    "set-option",
                    "-p",
                    "-t",
                    pane_id,
                    SWARM_PANE_OPTION,
                    swarm_id,
                    ";",
                    "select-pane",
                    "-t",
                    pane_id,
                    "-T",
                ])
                .arg(escape_tmux_arg(OsStr::new(title)));
        })?;
        Ok(())
    }

    fn run(&self, name: &str, args: &[&str]) -> Result<String, TmuxError> {
        self.output(name, self.timeout, PREFIX, |command| {
            command.args(args);
        })
    }

    fn output(
        &self,
        name: &str,
        timeout: Duration,
        limit: Capture,
        configure: impl FnOnce(&mut Command),
    ) -> Result<String, TmuxError> {
        tmux_output(&self.program, name, timeout, limit, |command| {
            self.configure_target(command);
            configure(command);
        })
    }

    fn configure_target(&self, command: &mut Command) {
        apply_common_env(command, &self.env);
        match &self.target {
            Target::Private { socket_name } => {
                command.env_remove("TMUX").env_remove("TMUX_PANE");
                command.args(["-L", socket_name]);
            }
            Target::Enclosing { .. } => {
                if let Some(tmux_var) = &self.env.tmux {
                    command.env("TMUX", tmux_var);
                }
            }
        }
    }
}

const START_TIMEOUT: Duration = Duration::from_secs(15);
const START_OPTION: &str = "@langspan-start";

/// [`START_TIMEOUT`], or for tests a shorter `LANGSPAN_TEST_PANE_START_MS`.
fn start_timeout() -> Duration {
    crate::text::test_setting::at_most("LANGSPAN_TEST_PANE_START_MS", START_TIMEOUT)
}

pub(crate) struct HeldPane {
    pub(crate) pane: CreatedPane,
    permit: String,
    deadline: Instant,
}

fn start_permit(attempt: &str, pane: &str, pid: u32) -> String {
    format!("langspan-start-{attempt}-{pane}-{pid}")
}

impl Tmux {
    pub(crate) fn hold_pane(
        &self,
        target: &str,
        swarm: &str,
        state: &Path,
        exe: &Path,
        attempt: &str,
        mut spec: PaneSpec,
    ) -> Result<HeldPane, TmuxError> {
        validate_pane_spec(&spec)?;
        spec.argv.splice(
            ..0,
            [
                exe.into(),
                "__swarm-pane".into(),
                self.program.clone().into(),
                attempt.into(),
            ],
        );
        let deadline = Instant::now() + start_timeout();
        let pane = self.split_pane(target, swarm, state, &spec)?;
        let permit = start_permit(attempt, &pane.pane_id, pane.pid);
        Ok(HeldPane {
            pane,
            permit,
            deadline,
        })
    }

    pub(crate) fn release(&self, held: HeldPane) -> Result<CreatedPane, TmuxError> {
        let left = held.deadline.saturating_duration_since(Instant::now());
        self.output("release pane", self.timeout.min(left), PREFIX, |command| {
            command.args([
                "set-option",
                "-p",
                "-t",
                &held.pane.pane_id,
                START_OPTION,
                &held.permit,
            ]);
        })?;
        Ok(held.pane)
    }
}

pub fn wait_for_start(mut args: impl Iterator<Item = OsString>) -> crate::Error {
    let (Some(tmux), Some(attempt), Some(host), Some(pane)) = (
        args.next(),
        args.next().and_then(|s| s.into_string().ok()),
        args.next(),
        std::env::var("TMUX_PANE").ok(),
    ) else {
        return io::Error::other("missing swarm pane startup arguments or TMUX_PANE").into();
    };
    let permit = start_permit(&attempt, &pane, std::process::id());
    let deadline = Instant::now() + start_timeout();
    eprintln!("Waiting for LangSpan to record this pane.");
    #[cfg(debug_assertions)]
    let call_timeout = call_timeout_from_env().unwrap_or(CALL_TIMEOUT);
    #[cfg(not(debug_assertions))]
    let call_timeout = CALL_TIMEOUT;
    let ready = bounded::poll_until(deadline, Duration::from_millis(50), || {
        let left = deadline.saturating_duration_since(Instant::now());
        let value = tmux_output(
            &tmux,
            "read pane release",
            call_timeout.min(left),
            PREFIX,
            |command| {
                command.args(["show-options", "-pqv", "-t", &pane, START_OPTION]);
            },
        )
        .map_err(io::Error::other)?;
        Ok((value.trim_end() == permit).then_some(()))
    });
    match ready {
        Ok(Some(())) => terminal::replace(host, |command| {
            command.args(args);
        })
        .into(),
        Ok(None) => {
            io::Error::other("the launcher did not release this attempt within 15 seconds").into()
        }
        Err(error) => error.into(),
    }
}

/// Returns the deterministic private tmux `-L` socket name for `state_dir`:
/// `"langspan-"` followed by the first 8 hex digits of SHA-256 of the path.
pub fn private_socket_name(state_dir: &Path) -> String {
    let resolved = fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf());
    let digest =
        crate::ids::sha256::hex(&crate::ids::sha256::digest(resolved.as_os_str().as_bytes()));
    let prefix = digest.get(..8).unwrap_or(&digest);
    format!("langspan-{prefix}")
}

/// Returns the private tmux session name for `swarm_id`.
pub fn session_name(swarm_id: &str) -> String {
    format!("langspan-{swarm_id}")
}

/// Parses `tmux -V` output (such as `tmux 3.8`, `3.2a`, `next-3.4`, or
/// `openbsd-7.4`).
pub fn parse_version(text: &str) -> Result<TmuxVersion, TmuxError> {
    let trimmed = text.trim();
    let token = trimmed
        .strip_prefix("tmux")
        .map_or(trimmed, |rest| rest.trim_start());
    if let Some(rest) = token.strip_prefix("openbsd-") {
        let (major, minor) = parse_major_minor(rest, trimmed)?;
        return Ok(TmuxVersion::OpenBsd { major, minor });
    }
    let version_part = token.strip_prefix("next-").unwrap_or(token);
    let (major, minor) = parse_major_minor(version_part, trimmed)?;
    Ok(TmuxVersion::Release { major, minor })
}

/// Returns the tmux install command for the current platform, reading
/// `/etc/os-release` with a bounded read on non-macOS systems.
pub fn install_command() -> &'static str {
    if cfg!(target_os = "macos") {
        return "brew install tmux";
    }
    let os_release = read_os_release_bounded(Path::new("/etc/os-release"));
    install_command_for_os_release(os_release.as_deref())
}

/// Pure install-command lookup for a target OS (`"macos"`, `"linux"`, etc.)
/// and optional `/etc/os-release` contents.
pub fn install_command_for(target_os: &str, os_release: Option<&str>) -> &'static str {
    if target_os == "macos" {
        return "brew install tmux";
    }
    install_command_for_os_release(os_release)
}

/// Pure install-command lookup from `/etc/os-release` `ID` and `ID_LIKE` fields.
pub fn install_command_for_os_release(os_release: Option<&str>) -> &'static str {
    let Some(text) = os_release else {
        return TMUX_INSTALL_PAGE;
    };
    let mut id: Option<String> = None;
    let mut id_like: Option<String> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let value = strip_os_release_quotes(raw_value.trim()).to_ascii_lowercase();
        match key.trim() {
            "ID" => id = Some(value),
            "ID_LIKE" => id_like = Some(value),
            _ => {}
        }
    }
    for candidate in id
        .iter()
        .flat_map(|s| s.split_whitespace())
        .chain(id_like.iter().flat_map(|s| s.split_whitespace()))
    {
        match candidate {
            "debian" | "ubuntu" => return "sudo apt install tmux",
            "fedora" => return "sudo dnf install tmux",
            "arch" => return "sudo pacman -S tmux",
            _ => {}
        }
    }
    TMUX_INSTALL_PAGE
}

/// Where a Mac's package installers put programs. A tool that was open when
/// one was installed still has the `PATH` of before.
const TOOL_DIRS: &str = "/opt/homebrew/bin:/usr/local/bin";

/// This process's `PATH`, then [`TOOL_DIRS`].
pub(crate) fn search_path() -> Option<OsString> {
    let dirs = TOOL_DIRS.to_owned();
    #[cfg(debug_assertions)]
    let dirs = crate::text::test_setting::var("LANGSPAN_TEST_TOOL_DIRS").unwrap_or(dirs);
    with_dirs(std::env::var_os("PATH").as_deref(), &dirs)
}

fn with_dirs(path: Option<&OsStr>, dirs: &str) -> Option<OsString> {
    let mut all: Vec<PathBuf> = path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .collect();
    for dir in std::env::split_paths(dirs).filter(|dir| dir.is_dir()) {
        if !all.contains(&dir) {
            all.push(dir);
        }
    }
    all.retain(|dir| !dir.as_os_str().is_empty());
    (!all.is_empty())
        .then(|| std::env::join_paths(all).ok())
        .flatten()
}

/// Resolves `name` to an executable file on `path`, or checks it directly if
/// `name` already contains a path separator.
pub fn resolve_program(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return is_executable_file(candidate)
            .then(|| std::path::absolute(candidate).ok())
            .flatten();
    }
    let search = path?;
    for dir in std::env::split_paths(search) {
        let full = dir.join(name);
        if is_executable_file(&full) {
            return std::path::absolute(full).ok();
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
}

fn read_os_release_bounded(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(OS_RELEASE_LIMIT as u64)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

fn strip_os_release_quotes(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

fn parse_major_minor(input: &str, raw: &str) -> Result<(u32, u32), TmuxError> {
    let invalid = || TmuxError::InvalidOutput {
        command: "-V".into(),
        output: raw.to_owned(),
    };
    let (major_str, rest) = input.split_once('.').ok_or_else(invalid)?;
    if major_str.is_empty() || !major_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let minor_digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    let minor_str = rest.get(..minor_digits_len).ok_or_else(invalid)?;
    if minor_str.is_empty() {
        return Err(invalid());
    }
    let major = major_str.parse::<u32>().map_err(|_| invalid())?;
    let minor = minor_str.parse::<u32>().map_err(|_| invalid())?;
    Ok((major, minor))
}

fn apply_common_env(command: &mut Command, env: &TmuxEnv) {
    if let Some(tmpdir) = &env.tmux_tmpdir {
        command.env("TMUX_TMPDIR", tmpdir);
    }
    if let Some(home) = &env.home {
        command.env("HOME", home);
    }
    if let Some(path) = &env.path {
        command.env("PATH", path);
    }
}

fn private_option_chain_args() -> Vec<&'static str> {
    let mut args = Vec::with_capacity(PRIVATE_OPTIONS.len() * 5);
    for opt in PRIVATE_OPTIONS {
        args.push(";");
        args.push("set-option");
        args.push(opt.scope.set_flag());
        args.push(opt.name);
        args.push(opt.value);
    }
    args
}

fn validate_swarm_id(swarm_id: &str) -> Result<(), TmuxError> {
    if swarm_id.is_empty()
        || !swarm_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(TmuxError::InvalidArgument(format!(
            "invalid swarm ID {swarm_id:?}: expected ASCII alphanumeric, '-' or '_'"
        )));
    }
    Ok(())
}

fn validate_pane_spec(spec: &PaneSpec) -> Result<(), TmuxError> {
    if spec.argv.is_empty() {
        return Err(TmuxError::InvalidArgument(
            "pane command argv must not be empty".into(),
        ));
    }
    for (key, _) in &spec.env {
        if key.is_empty() || key.contains(['=', '\0']) {
            return Err(TmuxError::InvalidArgument(format!(
                "invalid environment variable name {key:?}"
            )));
        }
    }
    Ok(())
}

fn pane_env_pairs(
    swarm_id: &str,
    state_dir: &Path,
    env: &TmuxEnv,
    extra: &[(String, OsString)],
) -> Result<Vec<(String, OsString)>, TmuxError> {
    let abs_state = std::path::absolute(state_dir).map_err(|error| TmuxError::Io {
        command: "state-dir".into(),
        message: error.to_string(),
    })?;
    let mut pairs: Vec<_> = extra
        .iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "LANGSPAN_SWARM" | "LANGSPAN_STATE_DIR" | "PATH"
            )
        })
        .cloned()
        .collect();
    pairs.push(("LANGSPAN_SWARM".into(), OsString::from(swarm_id)));
    pairs.push((
        "LANGSPAN_STATE_DIR".into(),
        abs_state.as_os_str().to_owned(),
    ));
    let path_val = env.path.clone().or_else(|| std::env::var_os("PATH"));
    if let Some(path) = path_val {
        pairs.push(("PATH".into(), path));
    }
    #[cfg(debug_assertions)]
    if let Some(timeout) = env.validated_call_timeout() {
        pairs.retain(|(key, _)| key != CALL_TIMEOUT_OVERRIDE_ENV);
        pairs.push((
            CALL_TIMEOUT_OVERRIDE_ENV.into(),
            OsString::from(timeout.as_millis().to_string()),
        ));
    }
    Ok(pairs)
}

fn push_pane_env_args(command: &mut Command, pairs: &[(String, OsString)]) {
    for (key, value) in pairs {
        let mut entry = OsString::with_capacity(key.len() + 1 + value.len());
        entry.push(key);
        entry.push("=");
        entry.push(value);
        command.arg("-e").arg(escape_tmux_arg(&entry));
    }
}

/// Escapes any argv token ending in `;` by inserting a single `\` before the
/// trailing `;`.
///
/// tmux's client argument parser splits command sequences on any token ending
/// with `;` (even after `--`), and strips one backslash before a trailing `;`.
fn escape_tmux_arg(arg: &OsStr) -> OsString {
    let bytes = arg.as_bytes();
    if let Some(prefix) = bytes.strip_suffix(b";") {
        let mut escaped = Vec::with_capacity(bytes.len() + 1);
        escaped.extend_from_slice(prefix);
        escaped.extend_from_slice(b"\\;");
        return OsStr::from_bytes(&escaped).to_owned();
    }
    arg.to_owned()
}

fn push_pane_command(command: &mut Command, pane: &PaneSpec) {
    // tmux expands -c as a format string, where ## means a literal #.
    let mut cwd = Vec::new();
    for &byte in pane.cwd.as_os_str().as_bytes() {
        cwd.push(byte);
        if byte == b'#' {
            cwd.push(byte);
        }
    }
    command
        .arg("-c")
        .arg(escape_tmux_arg(OsStr::from_bytes(&cwd)));
    command.args(["-P", "-F", "#{window_id} #{pane_id} #{pane_pid}", "--"]);
    // tmux passes a lone argument to the default shell. A zero niceness
    // adjustment execs the literal program without changing its arguments.
    if pane.argv.len() == 1 {
        command.args(["/usr/bin/nice", "-n", "0", "--"]);
    }
    for arg in &pane.argv {
        command.arg(escape_tmux_arg(arg));
    }
}

fn parse_created_pane(cmd_name: &str, output: &str) -> Result<CreatedPane, TmuxError> {
    let invalid = || TmuxError::InvalidOutput {
        command: cmd_name.into(),
        output: output.to_owned(),
    };
    let line = output.trim();
    let mut parts = line.split_whitespace();
    let window_id = parts.next().ok_or_else(invalid)?;
    let pane_id = parts.next().ok_or_else(invalid)?;
    let pid_str = parts.next().ok_or_else(invalid)?;
    if parts.next().is_some() || !window_id.starts_with('@') || !pane_id.starts_with('%') {
        return Err(invalid());
    }
    let pid = pid_str.parse::<u32>().map_err(|_| invalid())?;
    Ok(CreatedPane {
        window_id: window_id.to_owned(),
        pane_id: pane_id.to_owned(),
        pid,
    })
}

fn tmux_output(
    program: impl AsRef<OsStr>,
    name: &str,
    timeout: Duration,
    limit: Capture,
    configure: impl FnOnce(&mut Command),
) -> Result<String, TmuxError> {
    let decode = |bytes: Vec<u8>| match limit {
        Capture::Complete(_) => String::from_utf8(bytes).map_err(|_| TmuxError::InvalidOutput {
            command: name.into(),
            output: "non-UTF-8 response".into(),
        }),
        _ => Ok(String::from_utf8_lossy(&bytes).into_owned()),
    };
    match bounded::run_configured(program, Instant::now() + timeout, limit, limit, configure)
        .map_err(io::Error::from)
    {
        Ok(BoundedOutput::Exited {
            status,
            stdout,
            stderr,
        }) => {
            if name == "has-session"
                && (!stdout.is_empty() || status.success() && !stderr.is_empty())
            {
                return Err(TmuxError::InvalidOutput {
                    command: name.into(),
                    output: format!("stdout {:?}, stderr {:?}", decode(stdout)?, decode(stderr)?),
                });
            }
            if status.success() {
                decode(stdout)
            } else {
                Err(TmuxError::CommandFailed {
                    command: name.into(),
                    code: status.code(),
                    stderr: decode(stderr)?.trim().to_owned(),
                })
            }
        }
        Ok(BoundedOutput::TimedOut { stderr }) => Err(TmuxError::TimedOut {
            command: name.into(),
            timeout,
            stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(TmuxError::Io {
            command: name.into(),
            message: format!("not found: {error}"),
        }),
        Err(error) => Err(TmuxError::Io {
            command: name.into(),
            message: error.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_tmux_arg_protects_trailing_semicolons_and_leaves_others_alone() {
        assert_eq!(escape_tmux_arg(OsStr::new("plain")), OsStr::new("plain"));
        assert_eq!(escape_tmux_arg(OsStr::new("a;b")), OsStr::new("a;b"));
        assert_eq!(escape_tmux_arg(OsStr::new(";a")), OsStr::new(";a"));
        assert_eq!(escape_tmux_arg(OsStr::new("a;")), OsStr::new("a\\;"));
        assert_eq!(escape_tmux_arg(OsStr::new(";")), OsStr::new("\\;"));
        assert_eq!(escape_tmux_arg(OsStr::new("a\\;")), OsStr::new("a\\\\;"));
    }

    #[test]
    fn private_options_list_matches_the_pinned_nine_entries() {
        let pairs: Vec<(&str, &str)> = PRIVATE_OPTIONS
            .iter()
            .map(|opt| (opt.name, opt.value))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("escape-time", "0"),
                ("extended-keys", "on"),
                ("set-titles", "on"),
                ("set-titles-string", "#{@langspan_title}"),
                ("remain-on-exit", "on"),
                ("pane-border-status", "top"),
                ("pane-border-format", " #{pane_title} "),
                ("status", "off"),
                ("mouse", "on"),
            ]
        );
    }

    #[test]
    fn socket_name_is_stable_and_bounded_to_17_ascii_bytes() {
        let dir = Path::new("/tmp/langspan-test-state-dir");
        let name = private_socket_name(dir);
        assert!(name.starts_with("langspan-"));
        assert_eq!(name.len(), 17);
        assert_eq!(name, private_socket_name(dir));
    }

    #[test]
    fn call_timeout_default_and_debug_override_are_pinned_and_bounded() {
        assert_eq!(CALL_TIMEOUT, Duration::from_secs(3));
        assert_eq!(start_timeout(), Duration::from_secs(15));
        #[cfg(debug_assertions)]
        {
            for invalid in [None, Some(""), Some("0"), Some("30001"), Some("abc")] {
                assert_eq!(parse_call_timeout_override(invalid), None);
            }
            assert_eq!(
                parse_call_timeout_override(Some("1")),
                Some(Duration::from_millis(1))
            );
            assert_eq!(
                parse_call_timeout_override(Some(" 15000 ")),
                Some(Duration::from_secs(15))
            );
            assert_eq!(
                parse_call_timeout_override(Some("30000")),
                Some(Duration::from_secs(30))
            );
            assert_eq!(TmuxEnv::default().call_timeout(), CALL_TIMEOUT);
            for out_of_range in [
                Duration::ZERO,
                Duration::from_micros(500),
                Duration::from_millis(30_001),
                Duration::from_secs(60),
            ] {
                let env = TmuxEnv {
                    call_timeout: Some(out_of_range),
                    ..TmuxEnv::default()
                };
                assert_eq!(env.call_timeout(), CALL_TIMEOUT);
                let pairs = pane_env_pairs("s1", Path::new("/tmp"), &env, &[]).unwrap();
                assert!(
                    !pairs
                        .iter()
                        .any(|(key, _)| key == CALL_TIMEOUT_OVERRIDE_ENV),
                    "out-of-range timeout {out_of_range:?} must not be forwarded"
                );
            }
            let default_pairs =
                pane_env_pairs("s1", Path::new("/tmp"), &TmuxEnv::default(), &[]).unwrap();
            assert!(
                !default_pairs
                    .iter()
                    .any(|(key, _)| key == CALL_TIMEOUT_OVERRIDE_ENV)
            );
            let explicit = TmuxEnv {
                call_timeout: Some(Duration::from_secs(15)),
                ..TmuxEnv::default()
            };
            assert_eq!(explicit.call_timeout(), Duration::from_secs(15));
            let pairs = pane_env_pairs(
                "s1",
                Path::new("/tmp"),
                &explicit,
                &[(CALL_TIMEOUT_OVERRIDE_ENV.into(), OsString::from("999"))],
            )
            .unwrap();
            let forwarded: Vec<_> = pairs
                .iter()
                .filter(|(key, _)| key == CALL_TIMEOUT_OVERRIDE_ENV)
                .collect();
            assert_eq!(
                forwarded,
                vec![&(CALL_TIMEOUT_OVERRIDE_ENV.into(), OsString::from("15000"))]
            );
        }
    }
}
