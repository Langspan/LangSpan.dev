//! Starting and stopping a swarm's panes ([ADR 0063](../docs/adr/0063-start-a-crew-from-langspan.md),
//! items 3 to 6 and 19).
//!
//! The owner's own `langspan` process runs tmux; the coordinator only
//! records the reservation and the panes. Each member's session ID is
//! reserved before its pane opens, so the installed SessionStart hook joins
//! it before the first turn. A swarm settings file adds only the hooks that
//! report waiting on the owner: the installed hooks admit every edit, and a
//! second copy of them would admit each edit twice.
//!
//! Stop acts only on panes whose pane-local `@langspan-swarm` option, read
//! again from tmux, names this swarm. A pane ID the coordinator recorded is
//! a claim any same-user caller could forge.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where the last start screen choice is kept.
const CHOICE_FILE: &str = "choice.json";
const CHOICE_LIMIT: u64 = 4096;

/// The lead and the other members the start screen last used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub lead: String,
    pub with: Vec<String>,
}

/// What `start` needs from the caller. The CLI resolves the workspace the
/// way the hook does, so the reservation and the hook name the same one.
#[derive(Debug, Clone)]
pub struct StartRequest<'a> {
    pub state_dir: &'a Path,
    pub workspace_id: &'a str,
    /// The workspace root; every pane starts there.
    pub root: &'a Path,
    /// This `langspan` executable: the control pane and the extra hooks run it.
    pub exe: &'a Path,
    pub lead: &'a str,
    pub with: &'a [String],
    /// Terminal columns and rows for a private server; inside the owner's
    /// tmux the window takes the owner's size.
    pub size: (u16, u16),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LaunchedMember {
    pub name: String,
    pub host: String,
    pub session_id: String,
    pub lead: bool,
    pub pane_id: String,
    pub pid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Launched {
    pub swarm_id: String,
    pub workspace_id: String,
    pub members: Vec<LaunchedMember>,
    /// The extra hooks each member's `claude --settings` reads.
    pub settings: PathBuf,
    pub window_id: String,
    pub control_pane: String,
    /// True when the swarm opened as a window of the owner's tmux.
    pub inside_tmux: bool,
    /// The private server's `-L` name, when it is not the owner's tmux.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub socket: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stopped {
    pub swarm_id: String,
    /// The panes ended: their tag named this swarm.
    pub killed: Vec<String>,
    /// Recorded panes left running because their tag did not name this swarm.
    pub left: Vec<String>,
}

fn swarm_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("swarm")
}

/// The last choice, when one was saved and still reads as one.
pub fn load_choice(state_dir: &Path) -> Option<Choice> {
    let bytes =
        crate::fs::local::read_private(&swarm_dir(state_dir).join(CHOICE_FILE), CHOICE_LIMIT)
            .ok()
            .flatten()?;
    serde_json::from_slice(&bytes).ok()
}

/// Remember `choice` for the next start screen, owner-only.
pub fn save_choice(state_dir: &Path, choice: &Choice) -> Result<(), crate::Error> {
    let bytes = serde_json::to_vec(choice)?;
    crate::fs::local::replace_private(&swarm_dir(state_dir), CHOICE_FILE, &bytes)
}

/// Native Windows has no tmux (ADR 0055): sessions are started by hand there.
#[cfg(not(unix))]
const NOT_ON_WINDOWS: &str = "Swarms run on macOS, Linux and WSL. On native Windows, start each agent by hand; tmux is not native there (ADR 0055).";

#[cfg(not(unix))]
pub fn start(_request: &StartRequest) -> Result<Launched, crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

#[cfg(not(unix))]
pub fn stop(_state_dir: &Path, _workspace_id: &str) -> Result<Stopped, crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

#[cfg(not(unix))]
pub fn attach(_launched: &Launched) -> Result<(), crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

#[cfg(unix)]
pub use unix::*;

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::{
        install::{
            self, Vendor,
            detect::{self, UserHome, UserInstall},
        },
        protocol::Request,
        tmux::{self, PaneSpec, Target, Tmux, TmuxEnv, TmuxError},
    };
    use langspan_core::{
        CLAUDE_CODE_HOST, Command, MAX_SWARM, Outcome, SWARM_HOSTS, SwarmReservation, SwarmStep,
    };
    use std::{ffi::OsString, io::Read};

    /// The variable each pane carries: its swarm's ID. The hook reads it.
    pub const SWARM_ENV: &str = "LANGSPAN_SWARM";
    const SETTINGS_FILE: &str = "claude-settings.json";
    const LAUNCH_FILE: &str = "launch.json";
    const LAUNCH_LIMIT: u64 = 8192;

    /// The parts of this process's environment a start or stop reads.
    #[derive(Debug, Clone, Default)]
    pub struct Env {
        pub tmux: TmuxEnv,
        /// `LANGSPAN_SWARM`: set when this terminal is a swarm's pane.
        pub swarm: Option<OsString>,
        /// A home to inspect instead of `HOME` and `CLAUDE_CONFIG_DIR`.
        pub home: Option<PathBuf>,
    }

    impl Env {
        pub fn current() -> Self {
            Self {
                tmux: TmuxEnv::current(),
                swarm: std::env::var_os(SWARM_ENV).filter(|v| !v.is_empty()),
                home: None,
            }
        }
    }

    /// How `stop` finds the server a swarm opened on.
    #[derive(Debug, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LaunchRecord {
        /// The owner's `TMUX` value, when the swarm opened in the owner's tmux.
        tmux: Option<String>,
        window_id: String,
        control_pane: String,
    }

    /// Open a swarm: one control pane and one interactive pane per member.
    pub fn start(request: &StartRequest) -> Result<Launched, crate::Error> {
        start_with(request, &Env::current())
    }

    /// `start` with an explicit environment.
    pub fn start_with(request: &StartRequest, env: &Env) -> Result<Launched, crate::Error> {
        // Preflight: nothing is reserved or opened until every check passes.
        if env.swarm.is_some() {
            return Err("This terminal is a swarm's pane: only the owner starts a swarm, from a terminal outside it.".into());
        }
        let hosts: Vec<&str> = std::iter::once(request.lead)
            .chain(request.with.iter().map(String::as_str))
            .collect();
        if hosts.len() > MAX_SWARM {
            return Err(
                format!("A swarm has at most {MAX_SWARM} agents, including the lead.").into(),
            );
        }
        if let Some(host) = hosts.iter().find(|h| !SWARM_HOSTS.contains(h)) {
            return Err(
                format!("{host} is not offered for swarms yet; only claude-code is.").into(),
            );
        }
        let tmux = Tmux::detect_with_env(request.state_dir, &env.tmux)?;
        hooked(request, env)?;
        let claude = tmux::resolve_program("claude", env.tmux.path.as_deref())
            .ok_or("claude is not on PATH: install Claude Code to start a swarm.")?;
        let exe = std::path::absolute(request.exe)?;
        let root = std::fs::canonicalize(request.root)?;
        let state_dir = std::path::absolute(request.state_dir)?;

        let swarm_id = format!("s{}", hex(&random::<4>()?));
        let ids = (hosts.iter().map(|_| random::<16>())).collect::<Result<Vec<_>, _>>()?;
        let roster: Vec<SwarmReservation> = hosts
            .iter()
            .zip(&ids)
            .enumerate()
            .map(|(n, (host, bytes))| SwarmReservation {
                name: format!("claude-{}", n + 1),
                host: (*host).to_owned(),
                session_id: format!("{CLAUDE_CODE_HOST}.{}", uuid_v4(bytes)),
                lead: n == 0,
            })
            .collect();

        let root_text = root.to_str().ok_or("The workspace path is not UTF-8.")?;
        call(
            &state_dir,
            Command::WorkspaceRegister {
                workspace_id: request.workspace_id.to_owned(),
                root: root_text.to_owned(),
            },
            &[request.workspace_id, root_text],
        )?;
        call(
            &state_dir,
            Command::SwarmStart {
                swarm_id: swarm_id.clone(),
                workspace_id: request.workspace_id.to_owned(),
                members: roster.clone(),
            },
            &[&swarm_id],
        )?;

        let mut opened = Vec::new();
        let launched = open(
            &tmux,
            env,
            request,
            &state_dir,
            (&exe, &claude, &root),
            (&swarm_id, &roster),
            &mut opened,
        );
        launched.inspect_err(|_| {
            // Undo what was opened, so the workspace is not left busy.
            for pane in &opened {
                let _ = tmux.kill_swarm_pane(pane, &swarm_id);
            }
            let _ = call(
                &state_dir,
                Command::SwarmStop {
                    swarm_id: swarm_id.clone(),
                },
                &[&swarm_id],
            );
        })
    }

    fn open(
        tmux: &Tmux,
        env: &Env,
        request: &StartRequest,
        state_dir: &Path,
        (exe, claude, root): (&Path, &Path, &Path),
        (swarm_id, roster): (&str, &[SwarmReservation]),
        opened: &mut Vec<String>,
    ) -> Result<Launched, crate::Error> {
        let dir = swarm_dir(state_dir).join(swarm_id);
        crate::fs::local::private_directory(&swarm_dir(state_dir))?;
        crate::fs::local::private_directory(&dir)?;
        let settings = dir.join(SETTINGS_FILE);
        let hook = hook_command(exe, state_dir, request.workspace_id, root);
        crate::fs::local::replace_private(&dir, SETTINGS_FILE, &settings_json(&hook))?;

        let control = tmux.open_swarm_window(
            swarm_id,
            state_dir,
            request.size,
            &PaneSpec {
                cwd: root.to_owned(),
                title: "LangSpan".into(),
                argv: vec![exe.into(), "swarm".into(), "view".into(), swarm_id.into()],
                env: Vec::new(),
            },
        )?;
        opened.push(control.pane_id.clone());
        let enclosing = matches!(tmux.target(), Target::Enclosing { .. });
        let record = LaunchRecord {
            tmux: enclosing
                .then(|| env.tmux.tmux.as_ref()?.to_str().map(str::to_owned))
                .flatten(),
            window_id: control.window_id.clone(),
            control_pane: control.pane_id.clone(),
        };
        crate::fs::local::replace_private(&dir, LAUNCH_FILE, &serde_json::to_vec(&record)?)?;

        let mut members = Vec::new();
        let mut last = control.pane_id.clone();
        for member in roster {
            let uuid = member
                .session_id
                .strip_prefix(&format!("{CLAUDE_CODE_HOST}."))
                .ok_or("A reserved session ID lost its host.")?;
            // `claude` runs on the owner's own settings: no permission flag.
            let pane = tmux.split_pane(
                &last,
                swarm_id,
                state_dir,
                &PaneSpec {
                    cwd: root.to_owned(),
                    title: member.name.clone(),
                    argv: vec![
                        claude.into(),
                        "--session-id".into(),
                        uuid.into(),
                        "--settings".into(),
                        settings.clone().into(),
                    ],
                    env: Vec::new(),
                },
            )?;
            opened.push(pane.pane_id.clone());
            // Lay out after each split, so the next split has room.
            tmux.apply_swarm_layout(&control.window_id)?;
            call(
                state_dir,
                Command::ObserveSwarm {
                    swarm_id: swarm_id.to_owned(),
                    step: SwarmStep::Started {
                        member: member.name.clone(),
                        pane_id: pane.pane_id.clone(),
                        pid: pane.pid,
                    },
                },
                &[swarm_id, &member.name, &pane.pane_id],
            )?;
            last = pane.pane_id.clone();
            members.push(LaunchedMember {
                name: member.name.clone(),
                host: member.host.clone(),
                session_id: member.session_id.clone(),
                lead: member.lead,
                pane_id: pane.pane_id,
                pid: pane.pid,
            });
        }
        Ok(Launched {
            swarm_id: swarm_id.to_owned(),
            workspace_id: request.workspace_id.to_owned(),
            members,
            settings,
            window_id: control.window_id,
            control_pane: control.pane_id,
            inside_tmux: enclosing,
            socket: match tmux.target() {
                Target::Private { socket_name } => Some(socket_name.clone()),
                Target::Enclosing { .. } => None,
            },
        })
    }

    /// Show the swarm: attach this terminal to the private server, or select
    /// its window in the owner's tmux.
    pub fn attach(launched: &Launched) -> Result<(), crate::Error> {
        let env = TmuxEnv::current();
        match &launched.socket {
            Some(socket) => {
                use std::os::unix::process::CommandExt;
                let program =
                    tmux::resolve_program("tmux", env.path.as_deref()).ok_or_else(|| {
                        TmuxError::Missing {
                            install_command: tmux::install_command(),
                        }
                    })?;
                let error = std::process::Command::new(program)
                    .env_remove("TMUX")
                    .env_remove("TMUX_PANE")
                    .args(["-L", socket, "attach-session", "-t"])
                    .arg(tmux::session_name(&launched.swarm_id))
                    .exec();
                Err(format!("cannot attach to the swarm's tmux: {error}").into())
            }
            None => {
                Tmux::detect_with_env(Path::new("."), &env)?.select_window(&launched.window_id)?;
                Ok(())
            }
        }
    }

    /// End the panes of the swarm running in `workspace_id`.
    pub fn stop(state_dir: &Path, workspace_id: &str) -> Result<Stopped, crate::Error> {
        stop_with(state_dir, workspace_id, &Env::current())
    }

    /// `stop` with an explicit environment.
    pub fn stop_with(
        state_dir: &Path,
        workspace_id: &str,
        env: &Env,
    ) -> Result<Stopped, crate::Error> {
        let dashboard = match call(state_dir, Command::Dashboard, &[])? {
            Outcome::Dashboard { dashboard } => dashboard,
            other => return Err(format!("unexpected reply: {other:?}").into()),
        };
        let swarm = dashboard
            .swarms
            .into_iter()
            .map(|view| view.swarm)
            .find(|swarm| swarm.workspace_id == workspace_id)
            .ok_or("No swarm is running in this workspace.")?;
        let swarm_id = swarm.swarm_id.clone();
        let record: Option<LaunchRecord> = crate::fs::local::read_private(
            &swarm_dir(state_dir).join(&swarm_id).join(LAUNCH_FILE),
            LAUNCH_LIMIT,
        )
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let tmux = server(state_dir, env, record.as_ref(), &swarm)?;

        let mut stopped = Stopped {
            swarm_id: swarm_id.clone(),
            killed: Vec::new(),
            left: Vec::new(),
        };
        let panes = swarm
            .members
            .iter()
            .filter_map(|m| m.pane.as_ref().map(|p| p.pane_id.clone()));
        for pane in panes {
            kill(&tmux, &pane, &mut stopped)?;
        }
        call(
            state_dir,
            Command::SwarmStop {
                swarm_id: swarm_id.clone(),
            },
            &[&swarm_id],
        )?;
        // Last: `stop` may be running in the control pane itself.
        if let Some(record) = record {
            kill(&tmux, &record.control_pane, &mut stopped)?;
        }
        Ok(stopped)
    }

    /// Kill `pane` when its own tag names the swarm. A pane already gone is
    /// neither killed nor left; a tmux that does not answer is an error,
    /// so the swarm is not marked stopped while its panes may run.
    fn kill(tmux: &Tmux, pane: &str, stopped: &mut Stopped) -> Result<(), crate::Error> {
        match tmux.kill_swarm_pane(pane, &stopped.swarm_id) {
            Ok(true) => stopped.killed.push(pane.to_owned()),
            Ok(false) => stopped.left.push(pane.to_owned()),
            Err(TmuxError::InvalidOutput { .. } | TmuxError::CommandFailed { .. }) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// The server the swarm opened on: the owner's tmux named in its launch
    /// record, reached through any of its panes, or else the private one.
    fn server(
        state_dir: &Path,
        env: &Env,
        record: Option<&LaunchRecord>,
        swarm: &langspan_core::Swarm,
    ) -> Result<Tmux, crate::Error> {
        let Some((record, value)) = record.and_then(|r| Some((r, r.tmux.as_ref()?))) else {
            let tmux =
                Tmux::private_with_env(tmux::private_socket_name(state_dir), env.tmux.clone());
            tmux.check_version()?;
            return Ok(tmux);
        };
        let panes = std::iter::once(record.control_pane.clone()).chain(
            swarm
                .members
                .iter()
                .filter_map(|m| m.pane.as_ref().map(|p| p.pane_id.clone())),
        );
        let mut last = None;
        for pane in panes {
            let owner = TmuxEnv {
                tmux: Some(value.into()),
                tmux_pane: Some(pane.into()),
                ..env.tmux.clone()
            };
            match Tmux::detect_with_env(state_dir, &owner) {
                Ok(tmux) => return Ok(tmux),
                Err(error) => last = Some(error),
            }
        }
        Err(last.map_or_else(|| "The swarm's tmux has no pane left.".into(), Into::into))
    }

    /// Claude Code's LangSpan hooks must cover the workspace: a user-level
    /// install for this state directory, or a project install in the root.
    fn hooked(request: &StartRequest, env: &Env) -> Result<(), crate::Error> {
        let home = UserHome::new(env.home.clone())?;
        let report = detect::inspect(Vendor::ClaudeCode, &home, request.state_dir);
        let root = std::fs::canonicalize(request.root)?;
        if report.user_install == UserInstall::Current
            || install::install_at(Vendor::ClaudeCode, request.state_dir, &root).is_some()
        {
            return Ok(());
        }
        Err(format!(
            "Claude Code's LangSpan hooks don't cover this workspace, so its agents could not join a swarm. Run `{}` first.",
            detect::install_command(Vendor::ClaudeCode, &home, request.state_dir)
        )
        .into())
    }

    /// The command the extra hooks run: the hook for this workspace.
    fn hook_command(exe: &Path, state_dir: &Path, workspace_id: &str, root: &Path) -> String {
        [
            install::quote(&exe.to_string_lossy()),
            "hook".into(),
            CLAUDE_CODE_HOST.into(),
            "--state-dir".into(),
            install::quote(&state_dir.to_string_lossy()),
            "--workspace".into(),
            install::quote(workspace_id),
            "--root".into(),
            install::quote(&root.to_string_lossy()),
        ]
        .join(" ")
    }

    /// Only the events that report waiting on the owner, none of the
    /// installed admission hooks. PermissionRequest arrives within 0.3 s of
    /// a permission dialog; the `permission_prompt` Notification lags about
    /// 6 s and fires for AskUserQuestion too, so Notification is limited to
    /// idle and elicitation (fixtures/claude-code-2.1.336-swarm).
    fn settings_json(hook: &str) -> Vec<u8> {
        let group = |matcher: Option<&str>| {
            let mut group = serde_json::json!({
                "hooks": [{
                    "type": "command",
                    "command": hook,
                    "timeout": install::HOST_TIMEOUT_SECONDS,
                }],
            });
            if let Some(matcher) = matcher {
                group["matcher"] = matcher.into();
            }
            serde_json::Value::Array(vec![group])
        };
        let settings = serde_json::json!({
            "hooks": {
                "PermissionRequest": group(None),
                "Notification": group(Some("idle_prompt|elicitation_dialog")),
                "PreToolUse": group(Some("AskUserQuestion")),
            },
        });
        serde_json::to_vec_pretty(&settings).unwrap_or_default()
    }

    /// One coordinator call; a refusal is an error carrying its message.
    fn call(state_dir: &Path, command: Command, key: &[&str]) -> Result<Outcome, crate::Error> {
        let kind = match &command {
            Command::WorkspaceRegister { .. } => "swarm-workspace",
            Command::SwarmStart { .. } => "swarm-start",
            Command::ObserveSwarm { .. } => "swarm-pane",
            Command::SwarmStop { .. } => "swarm-stop",
            _ => "swarm-read",
        };
        let request = Request::new(crate::ids::wire_id(kind, key), command);
        match crate::client::call(state_dir, &request)?.outcome {
            Outcome::Error { message, .. } => Err(message.into()),
            outcome => Ok(outcome),
        }
    }

    fn random<const N: usize>() -> Result<[u8; N], crate::Error> {
        let mut bytes = [0; N];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A version 4 UUID from 16 random bytes (RFC 9562).
    pub(super) fn uuid_v4(bytes: &[u8; 16]) -> String {
        let mut text = String::with_capacity(36);
        for (i, byte) in bytes.iter().enumerate() {
            let byte = match i {
                6 => (byte & 0x0f) | 0x40,
                8 => (byte & 0x3f) | 0x80,
                _ => *byte,
            };
            if matches!(i, 4 | 6 | 8 | 10) {
                text.push('-');
            }
            text.push_str(&format!("{byte:02x}"));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_uuid_has_version_4_and_the_rfc_variant() {
        let id = unix::uuid_v4(&[0xff; 16]);
        assert_eq!(id, "ffffffff-ffff-4fff-bfff-ffffffffffff");
        let id = unix::uuid_v4(&[0; 16]);
        assert_eq!(id, "00000000-0000-4000-8000-000000000000");
    }

    #[test]
    fn the_choice_is_remembered_owner_only() {
        let dir = std::env::temp_dir().join(format!("langspan-choice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_choice(&dir), None);
        let choice = Choice {
            lead: "claude-code".into(),
            with: vec!["claude-code".into()],
        };
        save_choice(&dir, &choice).unwrap();
        assert_eq!(load_choice(&dir), Some(choice));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir.join("swarm")), 0o700);
            assert_eq!(mode(&dir.join("swarm").join(CHOICE_FILE)), 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(unix))]
    #[test]
    fn native_windows_refuses_a_swarm() {
        let request = StartRequest {
            state_dir: Path::new("state"),
            workspace_id: "w",
            root: Path::new("."),
            exe: Path::new("langspan"),
            lead: "claude-code",
            with: &[],
            size: (80, 24),
        };
        let error = start(&request).unwrap_err().to_string();
        assert!(error.contains("ADR 0055"), "{error}");
        assert!(stop(Path::new("state"), "w").is_err());
    }
}
