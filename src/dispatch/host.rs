//! Fixed command lines for the host selected for the whole queue.

use super::{Models, Pick, Setup};
use crate::Error;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Host {
    #[default]
    ClaudeCode,
    Codex,
    Cursor,
}

impl Models {
    pub(super) fn select(&self, label: Option<&str>, strong: bool) -> (String, &'static str) {
        let label = label.filter(|name| {
            self.host == Host::ClaudeCode || *name == self.model || *name == self.strong
        });
        let model = label.unwrap_or(if strong { &self.strong } else { &self.model });
        // Codex and Cursor can use one model at two effort levels.
        let paired = matches!(self.host, Host::Codex | Host::Cursor) && self.model == self.strong;
        let high = if paired { strong } else { model == self.strong };
        (model.to_owned(), if high { "high" } else { "medium" })
    }
}

impl Host {
    pub fn program(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor-agent",
        }
    }

    pub fn models(self, model: Option<String>, strong: Option<String>) -> Result<Models, Error> {
        let (model, strong) = match self {
            Self::ClaudeCode => (
                model.unwrap_or_else(|| "sonnet".into()),
                strong.unwrap_or_else(|| "opus".into()),
            ),
            Self::Codex => {
                let model = model.filter(|m| !m.is_empty()).ok_or("--host codex needs --model with the OpenAI model available to the agents' sign-in")?;
                let strong = strong.unwrap_or_else(|| model.clone());
                (model, strong)
            }
            Self::Cursor => {
                let model = model.filter(|m| !m.is_empty()).ok_or(
                    "--host cursor needs --model with the model available to the agents' sign-in",
                )?;
                let strong = strong.unwrap_or_else(|| model.clone());
                (model, strong)
            }
        };
        Ok(Models {
            host: self,
            model,
            strong,
        })
    }

    /// Resolve the directory itself. A link or `..` must not select the owner's sign-in.
    pub fn check_home(self) -> Result<(), Error> {
        match self {
            Self::ClaudeCode => check_config_dir("CLAUDE_CONFIG_DIR", ".claude"),
            Self::Codex => check_config_dir("CODEX_HOME", ".codex"),
            Self::Cursor => {
                cursor_home()?;
                Ok(())
            }
        }
    }

    pub(super) fn worker(self, setup: &Setup, pick: &Pick) -> Result<Command, Error> {
        let mut command = Command::new(&setup.host);
        match self {
            Self::ClaudeCode => {
                command.args([
                    "-p",
                    "--model",
                    &pick.model,
                    "--effort",
                    pick.effort,
                    "--setting-sources",
                    "project,local",
                ]);
                if let Some(settings) = &setup.host_settings {
                    command.arg("--settings").arg(settings);
                }
            }
            Self::Codex => {
                command.arg("exec");
                codex(&mut command, setup)?;
                command
                    .args(["--strict-config", "--model", &pick.model, "-c"])
                    .arg(format!("model_reasoning_effort={:?}", pick.effort))
                    .arg("-");
            }
            // Print mode requires the prompt as an argument. `start` appends
            // it. These flags are the whole command: no trust, force, yolo,
            // or MCP auto-approval.
            Self::Cursor => {
                command.args(["-p", "--output-format", "text", "--model", &pick.model]);
                cursor_env(&mut command, setup)?;
            }
        }
        Ok(command)
    }

    pub(super) fn ready(self, setup: &Setup) -> Result<(), Error> {
        match self {
            Self::ClaudeCode => return Ok(()),
            Self::Cursor => return cursor_ready(setup),
            Self::Codex => {}
        }
        self.check_home()?;
        let mut login = Command::new(&setup.host);
        login.args(["login", "status"]);
        clean_env(&mut login);
        if !succeeds(&mut login, setup)? {
            return Err("Codex needs a sign-in in CODEX_HOME. Sign in there and retry.".into());
        }
        let mut probe = Command::new(&setup.host);
        probe.arg("sandbox");
        codex(&mut probe, setup)?;
        // mktemp creates only our file. The probe runs inside the same permissions
        // profile as the worker, at the actual linked checkout's Git directory.
        probe.args(["-P", "langspan-dispatch", "--include-managed-config", "--", "/bin/sh", "-c",
            "set -eu; dir=$(git rev-parse --absolute-git-dir); file=$(mktemp \"$dir/langspan-dispatch.XXXXXXXX\"); rm -- \"$file\""]);
        if !succeeds(&mut probe, setup)? {
            return Err("The Codex sandbox could not create a private file in this checkout's Git directory. The issue is pending. Check the workspace permissions for langspan commit --mine.".into());
        }
        Ok(())
    }
}

/// `cursor-agent status` names the account when one is present. Read a
/// short prefix, decide, and drop the bytes.
fn cursor_ready(setup: &Setup) -> Result<(), Error> {
    let _ = cursor_home()?;
    if cursor_signed_in(setup)? {
        return Ok(());
    }
    Err("Cursor needs a sign-in in CURSOR_HOME. Sign in there and retry.".into())
}

fn check_config_dir(variable: &str, personal: &str) -> Result<(), Error> {
    let refused = || {
        format!(
            "Set {variable} to the agents' own absolute sign-in directory outside ~/{personal}."
        )
    };
    let dir = std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(refused)?;
    let dir = dir.canonicalize().map_err(|_| refused())?;
    let home = std::env::home_dir().ok_or_else(refused)?.join(personal);
    if !dir.is_dir() || dir.starts_with(home.canonicalize().unwrap_or(home)) {
        return Err(refused().into());
    }
    Ok(())
}

/// The worker's process home. `cursor-agent status` in a fresh
/// `CURSOR_CONFIG_DIR` still answers with the owner's account, so the
/// sign-in is the home directory itself, and it must not be the owner's.
fn cursor_home() -> Result<PathBuf, Error> {
    let refused = || {
        "Set CURSOR_HOME to the agents' own absolute directory. It must not be the home directory or ~/.cursor."
            .to_string()
    };
    let dir = std::env::var_os("CURSOR_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(refused)?;
    let dir = dir.canonicalize().map_err(|_| refused())?;
    let home = std::env::home_dir().ok_or_else(refused)?;
    let home = home.canonicalize().unwrap_or(home);
    let personal = home.join(".cursor");
    let personal = personal.canonicalize().unwrap_or(personal);
    if !dir.is_dir() || dir == home || dir == personal || dir.starts_with(&personal) {
        return Err(refused().into());
    }
    Ok(dir)
}

fn cursor_signed_in(setup: &Setup) -> Result<bool, Error> {
    let mut command = Command::new(&setup.host);
    command.arg("status");
    cursor_env(&mut command, setup)?;
    command
        .current_dir(&setup.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, group) = crate::process::group::spawn(&mut command)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if Instant::now() >= deadline {
            group.kill()?;
            child.wait()?;
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut text = String::new();
    if let Some(pipe) = child.stdout.take() {
        text.push_str(&prefix(pipe));
    }
    if let Some(pipe) = child.stderr.take() {
        text.push_str(&prefix(pipe));
    }
    Ok(!text.contains("Not logged in") && text.contains("Logged in"))
}

fn prefix(mut pipe: impl Read) -> String {
    let mut bytes = [0u8; 512];
    let n = pipe.read(&mut bytes).unwrap_or(0);
    String::from_utf8_lossy(&bytes[..n]).into_owned()
}

fn cursor_env(command: &mut Command, setup: &Setup) -> Result<(), Error> {
    let home = cursor_home()?;
    clean_env(command);
    for key in ["CURSOR_API_KEY", "CURSOR_AUTH_TOKEN", "CURSOR_CONFIG_DIR"] {
        command.env_remove(key);
    }
    command.env("HOME", &home);
    command.env("CURSOR_HOME", &home);
    if let Some(real) = std::env::home_dir() {
        let gitconfig = real.join(".gitconfig");
        if gitconfig.is_file() {
            command.env("GIT_CONFIG_GLOBAL", gitconfig);
        }
    }
    command.env("LANGSPAN_STATE_DIR", &setup.state_dir);
    Ok(())
}

/// The worker authenticates through its selected sign-in. Shell commands
/// inside it do not need the dispatcher's GitHub or provider credentials.
fn clean_env(command: &mut Command) {
    for key in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "ANTHROPIC_API_KEY",
        "CLAUDE_CONFIG_DIR",
    ] {
        command.env_remove(key);
    }
}

fn codex(command: &mut Command, setup: &Setup) -> Result<(), Error> {
    clean_env(command);
    let mut sockets = Vec::new();
    for dir in [&setup.state_dir, &std::env::temp_dir()] {
        let path = dir.canonicalize()?;
        let path = path
            .to_str()
            .ok_or("Codex needs a UTF-8 socket directory")?;
        sockets.push(format!("{}=\"allow\"", serde_json::to_string(path)?));
    }
    sockets.sort();
    sockets.dedup();
    let network = format!(
        "enabled=true,domains={{}},unix_sockets={{{}}}",
        sockets.join(",")
    );
    command
        .args([
            "-c",
            "model_provider=\"openai\"",
            "-c",
            "approval_policy=\"never\"",
            "-c",
            "features.network_proxy=true",
            "-c",
            "features.hooks=true",
            "-c",
            "default_permissions=\"langspan-dispatch\"",
            "-c",
        ])
        .arg(format!(
            "permissions={{langspan-dispatch={{extends=\":workspace\",network={{{network}}}}}}}"
        ));
    command.env("LANGSPAN_STATE_DIR", &setup.state_dir);
    Ok(())
}

/// The host can contact its sign-in service or stop responding. Bound both
/// preflights and discard their output, including any account details.
fn succeeds(command: &mut Command, setup: &Setup) -> Result<bool, Error> {
    command
        .current_dir(&setup.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (mut child, group) = crate::process::group::spawn(command)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if Instant::now() >= deadline {
            group.kill()?;
            child.wait()?;
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}
