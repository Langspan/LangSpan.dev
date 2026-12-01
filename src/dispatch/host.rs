//! Fixed command lines for the host selected for the whole queue.

use super::{Models, Pick, Setup};
use crate::Error;
use serde::{Deserialize, Serialize};
use std::{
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
}

impl Models {
    pub(super) fn select(&self, label: Option<&str>, strong: bool) -> (String, &'static str) {
        let label = label.filter(|name| {
            self.host == Host::ClaudeCode || *name == self.model || *name == self.strong
        });
        let model = label.unwrap_or(if strong { &self.strong } else { &self.model });
        // Codex can use one model at two effort levels.
        let high = if self.host == Host::Codex && self.model == self.strong {
            strong
        } else {
            model == self.strong
        };
        (model.to_owned(), if high { "high" } else { "medium" })
    }
}

impl Host {
    pub fn program(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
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
        };
        Ok(Models {
            host: self,
            model,
            strong,
        })
    }

    /// Resolve the directory itself. A link or `..` must not select the owner's sign-in.
    pub fn check_home(self) -> Result<(), Error> {
        let (variable, personal) = match self {
            Self::ClaudeCode => ("CLAUDE_CONFIG_DIR", ".claude"),
            Self::Codex => ("CODEX_HOME", ".codex"),
        };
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
        }
        Ok(command)
    }

    pub(super) fn ready(self, setup: &Setup) -> Result<(), Error> {
        if self == Self::ClaudeCode {
            return Ok(());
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
