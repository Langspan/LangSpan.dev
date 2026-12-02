//! Fixed command lines for the host selected for the whole queue.

use super::{Models, Pick, Setup};
use crate::Error;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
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
                let strong = match strong {
                    Some(m) if m.is_empty() => {
                        return Err("--strong-model must name a model, not an empty string".into());
                    }
                    Some(m) => m,
                    None => model.clone(),
                };
                (model, strong)
            }
            Self::Cursor => {
                let model = model.filter(|m| !m.is_empty()).ok_or(
                    "--host cursor needs --model with the model available to the agents' sign-in",
                )?;
                let strong = match strong {
                    Some(m) if m.is_empty() => {
                        return Err("--strong-model must name a model, not an empty string".into());
                    }
                    Some(m) => m,
                    None => model.clone(),
                };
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
        let mut probe = codex_probe(setup)?;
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

fn codex_probe(setup: &Setup) -> Result<Command, Error> {
    let mut probe = Command::new(&setup.host);
    probe.arg("sandbox");
    codex(&mut probe, setup)?;
    // mktemp creates only our file. The probe runs inside the same permissions
    // profile as the worker, checking both the worktree Git directory (for
    // commit --mine's private index) and the common Git directory (for objects
    // and refs in a linked shared checkout).
    probe.args([
        "-P",
        "langspan-dispatch",
        "--include-managed-config",
        "--",
        "/bin/sh",
        "-c",
        "set -eu; dir=$(git rev-parse --path-format=absolute --git-dir); file=$(mktemp \"$dir/langspan-dispatch.XXXXXXXX\"); rm -- \"$file\"; common=$(git rev-parse --path-format=absolute --git-common-dir); if [ \"$common\" != \"$dir\" ]; then file=$(mktemp \"$common/langspan-dispatch.XXXXXXXX\"); rm -- \"$file\"; fi",
    ]);
    Ok(probe)
}

/// The checkout's canonical Git directory and common Git directory (identical
/// in a standalone clone; two directories in a linked worktree).
fn git_metadata_dirs(root: &Path) -> Result<Vec<String>, Error> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let out = crate::git::output(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
        deadline,
        8192,
    )
    .map_err(|e| format!("cannot locate the checkout's Git directory: {e}"))?;
    let text = String::from_utf8(out).map_err(|_| "Git returned a non-UTF-8 Git directory path")?;
    let mut dirs = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let path = PathBuf::from(line).canonicalize()?;
        let path = path
            .to_str()
            .ok_or("Codex needs a UTF-8 Git directory path")?;
        dirs.push(path.to_owned());
    }
    if dirs.is_empty() {
        return Err("Git did not report a Git directory for this checkout".into());
    }
    dirs.sort();
    dirs.dedup();
    Ok(dirs)
}

fn codex(command: &mut Command, setup: &Setup) -> Result<(), Error> {
    clean_env(command);
    let root = setup.root.canonicalize()?;
    let root_str = root
        .to_str()
        .ok_or("Codex needs a UTF-8 checkout directory")?;
    let mut git_writes = Vec::new();
    for path in git_metadata_dirs(&root)? {
        git_writes.push(format!("{}=\"write\"", serde_json::to_string(&path)?));
    }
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
            "-C",
            root_str,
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
            "permissions={{langspan-dispatch={{extends=\":workspace\",filesystem={{{}}},network={{{network}}}}}}}",
            git_writes.join(",")
        ));
    command.env("LANGSPAN_STATE_DIR", &setup.state_dir);
    Ok(())
}

/// The host can contact its sign-in service or stop responding. Bound both
/// preflights and discard their output, including any account details.
fn succeeds(command: &mut Command, setup: &Setup) -> Result<bool, Error> {
    let root = setup
        .root
        .canonicalize()
        .unwrap_or_else(|_| setup.root.clone());
    command
        .current_dir(&root)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    const FORBIDDEN_FLAGS: [&str; 8] = [
        "--dangerously-bypass-approvals-and-sandbox",
        "--dangerously-bypass-hook-trust",
        "--approve-for-me",
        "--add-dir",
        "--trust",
        "--full-auto",
        "--yolo",
        "--force",
    ];

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    fn setup_for(root: PathBuf, state_dir: PathBuf, models: Models) -> Setup {
        Setup {
            root,
            state_dir,
            host: PathBuf::from("/usr/local/bin/codex"),
            queue: PathBuf::from("queue.tsv"),
            parked: None,
            prompts: Vec::new(),
            host_settings: None,
            models,
            max: 2,
            refill: 0,
        }
    }

    fn args(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn codex_worker_and_probe_command_lines_match_security_profile_on_regular_and_linked_checkouts()
    {
        let base = std::env::temp_dir().join(format!("ls-codex-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let main = base.join("main");
        let linked = base.join("linked");
        let state = base.join("state");
        std::fs::create_dir_all(&main).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        git(&main, &["init", "-q", "-b", "trunk"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "shared",
                linked.to_str().unwrap(),
            ],
        );
        #[cfg(unix)]
        let linked_alias = {
            let alias = base.join("linked-alias");
            std::os::unix::fs::symlink(&linked, &alias).unwrap();
            alias
        };
        #[cfg(not(unix))]
        let linked_alias = linked.clone();

        let models = Host::Codex
            .models(Some("test-openai-model".into()), None)
            .unwrap();
        let pick = Pick {
            host: Host::Codex,
            issue: 977,
            attempt: 2,
            model: "test-openai-model".into(),
            effort: "high",
        };

        // Regular checkout: only its .git directory is added to :workspace.
        let regular_setup = setup_for(main.clone(), state.clone(), models.clone());
        let regular_worker = Host::Codex.worker(&regular_setup, &pick).unwrap();
        let regular_args = args(&regular_worker);
        let regular_git = main.join(".git").canonicalize().unwrap();
        let regular_perms = regular_args
            .iter()
            .find(|arg| arg.starts_with("permissions={langspan-dispatch={"))
            .expect("permissions profile");
        assert!(
            regular_perms.contains(&format!(
                "filesystem={{{}=\"write\"}}",
                serde_json::to_string(regular_git.to_str().unwrap()).unwrap()
            )),
            "{regular_perms}"
        );

        // Linked worktree passed through a symlink: canonical -C, both worktree
        // git-dir and git-common-dir writable, empty domain allowlist, state and
        // temp unix sockets allowed, trusted hooks enabled, zero forbidden flags.
        let linked_setup = setup_for(linked_alias, state.clone(), models);
        let worker = Host::Codex.worker(&linked_setup, &pick).unwrap();
        let probe = codex_probe(&linked_setup).unwrap();
        let canonical_linked = linked.canonicalize().unwrap();
        let common_git = main.join(".git").canonicalize().unwrap();
        let worktree_git = common_git.join("worktrees/linked").canonicalize().unwrap();
        let canonical_state = state.canonicalize().unwrap();
        let canonical_tmp = std::env::temp_dir().canonicalize().unwrap();

        for (label, command) in [("worker", &worker), ("probe", &probe)] {
            let argv = args(command);
            for forbidden in FORBIDDEN_FLAGS {
                assert!(
                    !argv.iter().any(|arg| arg == forbidden),
                    "{label} passed forbidden flag {forbidden}: {argv:?}"
                );
            }
            assert!(
                argv.windows(2)
                    .any(|w| w[0] == "-C" && w[1] == canonical_linked.to_str().unwrap()),
                "{label} missing canonical -C: {argv:?}"
            );
            for setting in [
                "model_provider=\"openai\"",
                "approval_policy=\"never\"",
                "features.network_proxy=true",
                "features.hooks=true",
                "default_permissions=\"langspan-dispatch\"",
            ] {
                assert!(
                    argv.windows(2).any(|w| w[0] == "-c" && w[1] == setting),
                    "{label} missing -c {setting}: {argv:?}"
                );
            }
            let perms = argv
                .iter()
                .find(|arg| arg.starts_with("permissions={langspan-dispatch={"))
                .expect("permissions profile");
            assert!(perms.contains("extends=\":workspace\""), "{label}: {perms}");
            assert!(
                perms.contains(&format!(
                    "{}=\"write\"",
                    serde_json::to_string(common_git.to_str().unwrap()).unwrap()
                )),
                "{label} missing git-common-dir: {perms}"
            );
            assert!(
                perms.contains(&format!(
                    "{}=\"write\"",
                    serde_json::to_string(worktree_git.to_str().unwrap()).unwrap()
                )),
                "{label} missing worktree git-dir: {perms}"
            );
            assert!(
                perms.contains("network={enabled=true,domains={}"),
                "{label}: {perms}"
            );
            for sock_dir in [&canonical_state, &canonical_tmp] {
                assert!(
                    perms.contains(&format!(
                        "{}=\"allow\"",
                        serde_json::to_string(sock_dir.to_str().unwrap()).unwrap()
                    )),
                    "{label} missing unix socket dir {}: {perms}",
                    sock_dir.display()
                );
            }
            let envs: Vec<(&OsStr, Option<&OsStr>)> = command.get_envs().collect();
            for stripped in [
                "GH_TOKEN",
                "GITHUB_TOKEN",
                "GH_ENTERPRISE_TOKEN",
                "GITHUB_ENTERPRISE_TOKEN",
                "OPENAI_API_KEY",
                "CODEX_API_KEY",
                "ANTHROPIC_API_KEY",
                "CLAUDE_CONFIG_DIR",
            ] {
                assert!(
                    envs.contains(&(OsStr::new(stripped), None)),
                    "{label} did not strip {stripped}: {envs:?}"
                );
            }
            assert!(
                envs.contains(&(OsStr::new("LANGSPAN_STATE_DIR"), Some(state.as_os_str()))),
                "{label} missing LANGSPAN_STATE_DIR: {envs:?}"
            );
        }

        let worker_args = args(&worker);
        assert_eq!(worker_args.first().map(String::as_str), Some("exec"));
        assert!(worker_args.contains(&"--strict-config".to_owned()));
        assert!(
            worker_args
                .windows(2)
                .any(|w| w[0] == "--model" && w[1] == "test-openai-model")
        );
        assert!(
            worker_args
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == "model_reasoning_effort=\"high\"")
        );
        assert_eq!(worker_args.last().map(String::as_str), Some("-"));

        let probe_args = args(&probe);
        assert_eq!(probe_args.first().map(String::as_str), Some("sandbox"));
        assert!(
            probe_args
                .windows(2)
                .any(|w| w[0] == "-P" && w[1] == "langspan-dispatch")
        );
        assert!(probe_args.contains(&"--include-managed-config".to_owned()));
        let script = probe_args.last().expect("probe script");
        assert!(
            script.contains("--git-dir") && script.contains("--git-common-dir"),
            "{script}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn codex_models_and_selection_enforce_explicit_model_and_retry_effort() {
        assert!(Host::Codex.models(None, None).is_err());
        assert!(Host::Codex.models(Some(String::new()), None).is_err());
        assert!(
            Host::Codex
                .models(Some("m1".into()), Some(String::new()))
                .is_err()
        );

        let single = Host::Codex.models(Some("m1".into()), None).unwrap();
        assert_eq!(single.select(None, false), ("m1".into(), "medium"));
        assert_eq!(single.select(None, true), ("m1".into(), "high"));
        assert_eq!(
            single.select(Some("opus"), false),
            ("m1".into(), "medium"),
            "Claude model label is ignored for Codex"
        );

        let paired = Host::Codex
            .models(Some("m1".into()), Some("m2".into()))
            .unwrap();
        assert_eq!(paired.select(None, false), ("m1".into(), "medium"));
        assert_eq!(paired.select(None, true), ("m2".into(), "high"));
        assert_eq!(paired.select(Some("m2"), false), ("m2".into(), "high"));
        assert_eq!(paired.select(Some("haiku"), false), ("m1".into(), "medium"));
    }

    #[test]
    fn codex_check_settings_refuses_host_settings_and_ignores_claude_bypass() {
        let base = std::env::temp_dir().join(format!("ls-codex-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(".claude")).unwrap();
        std::fs::write(
            base.join(".claude/settings.local.json"),
            r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
        )
        .unwrap();
        let models = Host::Codex.models(Some("m1".into()), None).unwrap();
        let mut setup = setup_for(base.clone(), base.join("state"), models);
        assert!(
            super::super::check_settings(&setup).is_ok(),
            "Claude Code local settings do not block Codex"
        );
        setup.host_settings = Some(base.join("agents.json"));
        let err = super::super::check_settings(&setup)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("--host-settings") && err.contains("Codex"),
            "{err}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
