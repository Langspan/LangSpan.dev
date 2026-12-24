//! Which agent hosts are on this machine and whether a LangSpan install
//! covers each (roadmap A7). Detection only: it reads a host's
//! configuration and executable metadata and LangSpan's own entries in the host's
//! hook and MCP files, bounded as `install` reads them, and never writes.
//! `langspan hosts`, `doctor` and the daemon's hourly check all use it.

use crate::{install, install::Vendor, install::user_install};
use serde::Serialize;
use std::{
    io,
    path::{Path, PathBuf},
};

/// The home a user-level install targets. An explicit `--home` ignores the
/// environment entirely (HOME, CLAUDE_CONFIG_DIR, CODEX_HOME,
/// LANGSPAN_STATE_DIR, XDG_STATE_HOME), so a run against a
/// test or a spare home can never reach the real one.
#[derive(Debug, Clone)]
pub struct UserHome {
    pub(crate) home: PathBuf,
    explicit: bool,
}

impl UserHome {
    pub fn new(option: Option<PathBuf>) -> Result<Self, crate::Error> {
        let explicit = option.is_some();
        let home = option
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .ok_or("choose --home; HOME is not set")?;
        Ok(Self {
            home: std::path::absolute(home)?,
            explicit,
        })
    }

    /// Whether it was named with `--home`.
    pub(crate) fn explicit(&self) -> bool {
        self.explicit
    }

    pub(crate) fn env_value(&self, name: &str) -> Option<std::ffi::OsString> {
        (!self.explicit).then(|| std::env::var_os(name)).flatten()
    }

    /// A path from the environment variable `name`, unless the home was
    /// named with `--home` or the variable is empty.
    pub(crate) fn env_path(&self, name: &str) -> Option<PathBuf> {
        self.env_value(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }

    fn binary_present(&self, binary: &str, mut matches: impl FnMut(&Path) -> bool) -> bool {
        let name = format!("{binary}{}", std::env::consts::EXE_SUFFIX);
        matches(&self.home.join(".local/bin").join(&name))
            || self.env_path("PATH").is_some_and(|path| {
                std::env::split_paths(&path)
                    .filter(|dir| dir.is_absolute())
                    .any(|dir| matches(&dir.join(&name)))
            })
    }

    pub(crate) fn detected_grok_home(&self) -> Option<PathBuf> {
        let usual = self.home.join(".grok");
        let named = self.env_path("GROK_HOME");
        let named = named.filter(|dir| dir.is_absolute() && (dir.is_dir() || !dir.exists()));
        let present = usual.is_dir()
            || named.as_ref().is_some_and(|dir| dir.is_dir())
            || self.binary_present("grok", |path| {
                std::fs::metadata(path).is_ok_and(|meta| crate::fs::local::is_executable(&meta))
            });
        present.then(|| named.unwrap_or(usual))
    }

    /// Where `vendor` keeps its user files in this home.
    pub fn files(&self, vendor: Vendor) -> user_install::HostFiles {
        let variable = match vendor {
            Vendor::ClaudeCode => Some("CLAUDE_CONFIG_DIR"),
            Vendor::Codex => Some("CODEX_HOME"),
            Vendor::Antigravity => None,
        };
        user_install::host_files(
            vendor,
            &self.home,
            variable.and_then(|variable| self.env_path(variable)),
        )
    }

    /// The state directory `install` uses with `option` (`--state-dir`).
    pub fn state_dir(&self, option: Option<String>) -> PathBuf {
        option
            .map(PathBuf::from)
            .or_else(|| self.env_path("LANGSPAN_STATE_DIR"))
            .or_else(|| self.env_path("XDG_STATE_HOME").map(|p| p.join("langspan")))
            .unwrap_or_else(|| self.home.join(".local/state/langspan"))
    }
}

/// What user-level LangSpan install the host has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UserInstall {
    None,
    /// Hooks for every event and the MCP server, for this state directory,
    /// with an executable that exists.
    Current,
    /// Partly installed, from an earlier version, or its executable is gone.
    Outdated,
    /// Installed for another state directory: another coordinator's.
    OtherStateDir,
    /// Its files could not be read.
    Unknown,
}

/// One host, as `langspan hosts --json` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct HostReport {
    pub(crate) name: &'static str,
    pub(crate) config_dir: PathBuf,
    /// `null` when the host's presence could not be established.
    pub(crate) present: Option<bool>,
    pub(crate) user_install: UserInstall,
    /// The command that installs it, where one is proposed.
    pub(crate) next_step: Option<String>,
    /// Why `present` or `user_install` is unknown.
    pub(crate) error: Option<String>,
}

impl HostReport {
    /// Present with no user-level install at all.
    pub(crate) fn not_installed(&self) -> bool {
        self.present == Some(true) && self.user_install == UserInstall::None
    }
}

/// Looks for host-owned directories or an executable without running the host.
/// A missing marker is normal. If none is found, preserve the first error so
/// an unreadable directory does not become a claim that the host is absent.
pub(crate) fn native_present(vendor: Vendor, home: &UserHome) -> Result<bool, crate::Error> {
    let mut error = None;
    let mut matches = |path: &Path, executable: bool| match std::fs::metadata(path) {
        Ok(metadata) if executable => crate::fs::local::is_executable(&metadata),
        Ok(metadata) => metadata.is_dir(),
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound && error.is_none() {
                error = Some(format!("{}: {e}", path.display()));
            }
            false
        }
    };
    if vendor == Vendor::Antigravity {
        // Google names one data directory for each of the App, CLI and IDE.
        // The parent .gemini and shared config directory also serve other tools.
        let gemini = home.home.join(".gemini");
        for dir in ["antigravity", "antigravity-cli", "antigravity-ide"] {
            if matches(&gemini.join(dir), false) {
                return Ok(true);
            }
        }
        #[cfg(target_os = "macos")]
        if matches(&home.home.join("Applications/Antigravity.app"), false)
            || (!home.explicit() && matches(Path::new("/Applications/Antigravity.app"), false))
        {
            return Ok(true);
        }
    } else if matches(&home.files(vendor).config_dir, false) {
        return Ok(true);
    }
    let binary = match vendor {
        Vendor::ClaudeCode => "claude",
        Vendor::Codex => "codex",
        Vendor::Antigravity => "agy",
    };
    if home.binary_present(binary, |path| matches(path, true)) {
        return Ok(true);
    }
    error.map_or(Ok(false), |reason| Err(reason.into()))
}

/// The user-level install of a present host, read from LangSpan's own
/// entries in its hook and MCP files.
fn user_install_of(
    vendor: Vendor,
    files: &user_install::HostFiles,
    state_dir: &Path,
) -> Result<UserInstall, crate::Error> {
    let (hooks, complete) = match install::read(&files.hooks)? {
        None => (Vec::new(), false),
        Some(settings) => {
            let ours = |hook: &serde_json::Value| install::is_user_managed_for(vendor, hook);
            (
                install::managed_hooks(&settings, ours)
                    .iter()
                    .filter_map(|hook| install::parse_user_hook(vendor, hook))
                    .collect(),
                install::missing_events(vendor, &settings, ours).is_empty()
                    && install::unwritten_option(&settings, ours).is_none(),
            )
        }
    };
    let server = match vendor {
        Vendor::ClaudeCode | Vendor::Antigravity => install::read_mcp(vendor, &files.mcp)?
            .and_then(|config| {
                config
                    .get("mcpServers")?
                    .get(user_install::SERVER_NAME)
                    .and_then(user_install::parse_claude_entry)
            }),
        Vendor::Codex => install::read_text(&files.mcp)?
            .as_deref()
            .map(user_install::parse_codex)
            .transpose()?
            .flatten(),
    };
    let same = install::same_directory;
    if hooks.iter().any(|hook| !same(&hook.state_dir, state_dir))
        || server
            .as_ref()
            .is_some_and(|server| !same(&server.state_dir, state_dir))
    {
        return Ok(UserInstall::OtherStateDir);
    }
    let Some(first) = hooks.first() else {
        return Ok(if server.is_some() {
            UserInstall::Outdated
        } else {
            UserInstall::None
        });
    };
    let server_current = server
        .as_ref()
        .is_some_and(|server| server.executable.is_file());
    Ok(
        if complete
            && first.executable.is_file()
            && server_current
            && !names_default_state_dir(vendor, files)
        {
            UserInstall::Current
        } else {
            UserInstall::Outdated
        },
    )
}

pub(crate) fn names_default_state_dir(vendor: Vendor, files: &user_install::HostFiles) -> bool {
    let ours = |hook: &serde_json::Value| install::is_user_managed_for(vendor, hook);
    let hooks = install::read(&files.hooks)
        .ok()
        .flatten()
        .is_some_and(|settings| {
            install::managed_hooks(&settings, ours)
                .iter()
                .any(|hook| install::user_hook_names_default(vendor, hook))
        });
    hooks || user_install::mcp_names_default(vendor, &files.mcp)
}

/// The install command for `vendor` in `home` for `state_dir`, naming
/// `--home` and `--state-dir` only where `install` would not choose them.
pub(crate) fn install_command(vendor: Vendor, home: &UserHome, state_dir: &Path) -> String {
    scoped_install_command(vendor.name(), home, state_dir)
}

pub(crate) fn scoped_install_command(host_args: &str, home: &UserHome, state_dir: &Path) -> String {
    let scope = scope(home, state_dir);
    format!("langspan install --hosts {host_args} --apply{scope}")
}

pub(crate) fn scope(home: &UserHome, state_dir: &Path) -> String {
    let mut scope = String::new();
    if home.explicit {
        scope.push_str(" --home ");
        scope.push_str(&install::quote(&home.home.to_string_lossy()));
    }
    if !install::same_directory(state_dir, &home.state_dir(None)) {
        scope.push_str(" --state-dir ");
        scope.push_str(&install::quote(&state_dir.to_string_lossy()));
    }
    scope
}

fn claude_settings(home: &UserHome) -> serde_json::Value {
    let hooks = home.files(Vendor::ClaudeCode).hooks;
    install::read(&hooks).ok().flatten().unwrap_or_default()
}

fn runs(program: &Path) -> bool {
    let found = program.metadata();
    found.is_ok_and(|found| crate::fs::local::is_executable(&found))
}

pub fn claude_hooks_installed(home: &UserHome) -> bool {
    let ours = |hook: &serde_json::Value| {
        install::parse_user_hook(Vendor::ClaudeCode, hook)
            .is_some_and(|registration| runs(&registration.executable))
    };
    !install::managed_hooks(&claude_settings(home), ours).is_empty()
}

pub fn claude_server_installed(home: &UserHome) -> bool {
    let settings = install::read(&home.files(Vendor::ClaudeCode).mcp);
    settings.ok().flatten().is_some_and(|settings| {
        let entry = settings.pointer("/mcpServers/langspan");
        entry
            .and_then(super::parse_claude_entry)
            .is_some_and(|server| runs(&server.executable))
    })
}

pub(crate) fn claude_status_line(home: &UserHome, state_dir: &Path) -> Option<serde_json::Value> {
    let command = install_command(Vendor::ClaudeCode, home, state_dir);
    claude_settings(home).get("statusLine").is_none().then(|| {
        serde_json::json!({
            "missing": "Claude Code has no status line. LangSpan's shows the swarm, held edits and landings.",
            "command": format!("{} --statusline on", program_in(&command)),
        })
    })
}

pub(crate) fn program_in(command: &str) -> String {
    let Some(words) = command.strip_prefix("langspan ") else {
        return command.to_owned();
    };
    let own = std::env::current_exe().and_then(std::fs::canonicalize).ok();
    let path = std::env::var_os("PATH");
    let found = std::env::split_paths(&path.unwrap_or_default())
        .map(|dir| dir.join("langspan"))
        .find(|file| file.is_file());
    match own {
        Some(own) if found.and_then(|file| file.canonicalize().ok()).as_ref() != Some(&own) => {
            let program = install::installed_executable(&own).unwrap_or(own);
            format!("{} {words}", install::quote(&program.to_string_lossy()))
        }
        _ => command.to_owned(),
    }
}

/// One host's report.
pub(crate) fn inspect(vendor: Vendor, home: &UserHome, state_dir: &Path) -> HostReport {
    let files = home.files(vendor);
    let native = native_present(vendor, home);
    let (present, user_install, error) = match native {
        Ok(false) if vendor != Vendor::Antigravity => (Some(false), UserInstall::None, None),
        _ => match user_install_of(vendor, &files, state_dir) {
            Ok(state) if state != UserInstall::None => (Some(true), state, None),
            Ok(state) => match native {
                Ok(found) => (Some(found), state, None),
                Err(e) => (None, UserInstall::Unknown, Some(e.to_string())),
            },
            Err(e) => (
                native.ok().filter(|found| *found),
                UserInstall::Unknown,
                Some(e.to_string()),
            ),
        },
    };
    let next_step = (present == Some(true)
        && matches!(user_install, UserInstall::None | UserInstall::Outdated))
    .then(|| install_command(vendor, home, state_dir));
    HostReport {
        name: vendor.name(),
        config_dir: files.config_dir,
        present,
        user_install,
        next_step,
        error,
    }
}

/// Every known host's report.
pub(crate) fn report(home: &UserHome, state_dir: &Path) -> Vec<HostReport> {
    Vendor::ALL
        .into_iter()
        .map(|vendor| inspect(vendor, home, state_dir))
        .collect()
}

/// The hosts to tell the owner about: proposed, present with no user-level
/// install, and with no project install in any of `roots` (the registered
/// workspaces) for this state directory.
pub(crate) fn not_installed(
    reports: &[HostReport],
    roots: &[PathBuf],
    state_dir: &Path,
) -> Vec<Vendor> {
    reports
        .iter()
        .filter(|report| report.not_installed())
        .filter_map(|report| Vendor::from_name(report.name))
        .filter(|&vendor| lacks_project_install(vendor, roots, state_dir))
        .collect()
}

pub(crate) fn lacks_project_install(vendor: Vendor, roots: &[PathBuf], state: &Path) -> bool {
    !roots
        .iter()
        .any(|root| install::install_at(vendor, state, root).is_some())
}

/// One daemon check: the hosts to hold as not installed, and why any host
/// could not be inspected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Observation {
    pub(crate) not_installed: Vec<String>,
    pub(crate) errors: Vec<String>,
}

/// What the daemon's check reports, given the hosts already `held` as not
/// installed. A held host whose inspection is unknown stays held: neither
/// an install nor a removal is established, so its notice is not cleared.
pub(crate) fn observe(
    reports: &[HostReport],
    roots: &[PathBuf],
    state_dir: &Path,
    held: &[String],
) -> Observation {
    let mut not_installed: Vec<String> = not_installed(reports, roots, state_dir)
        .into_iter()
        .map(|vendor| vendor.name().to_owned())
        .collect();
    let mut errors = Vec::new();
    for report in reports {
        if report.present.is_some() && report.user_install != UserInstall::Unknown {
            continue;
        }
        errors.push(format!(
            "{}: {}",
            report.name,
            report.error.as_deref().unwrap_or("could not be inspected")
        ));
        if held.iter().any(|host| host == report.name)
            && !not_installed.iter().any(|host| host == report.name)
        {
            not_installed.push(report.name.to_owned());
        }
    }
    Observation {
        not_installed,
        errors,
    }
}

/// The command that previews an install of `host` for the coordinator at
/// `state_dir`. The state directory is always named: the shell it is run
/// in may choose another by default, and hooks installed for another
/// coordinator do not coordinate with this one. `host` is a name the core
/// accepted: lower-case letters and hyphens, so it needs no quoting.
pub(crate) fn preview_command(host: &str, state_dir: &Path) -> String {
    let state_dir = std::path::absolute(state_dir).unwrap_or_else(|_| state_dir.to_path_buf());
    format!(
        "langspan install --hosts {host} --state-dir {}",
        install::quote(&state_dir.to_string_lossy())
    )
}

/// The line `status` shows for a host held as not installed by the
/// coordinator at `state_dir`.
pub(crate) fn status_line(host: &str, state_dir: &Path) -> String {
    format!(
        "hosts: detected {host} without LangSpan hooks; run `{}` to preview, then add --apply",
        preview_command(host, state_dir)
    )
}
