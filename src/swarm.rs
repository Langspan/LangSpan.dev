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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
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

fn session_uuid(bytes: &[u8], version: u8) -> String {
    let mut text = String::with_capacity(36);
    for (i, byte) in bytes.iter().take(16).enumerate() {
        let byte = match i {
            6 => (byte & 0x0f) | version,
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

pub(crate) fn prepare_added_session(
    state: &Path,
    workspace: &str,
    swarm_id: &str,
    host: &str,
    request_id: &str,
) -> Result<String, crate::Error> {
    check_add_control(state, workspace, swarm_id)?;
    let key = crate::ids::wire_id("swarm-add-session", &[host, swarm_id, request_id]);
    let digest = crate::ids::sha256::digest(key.as_bytes());
    Ok(format!("{host}.{}", session_uuid(&digest, 0x80)))
}

#[cfg(not(unix))]
fn check_add_control(_state: &Path, _workspace: &str, _swarm_id: &str) -> Result<(), crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

/// Native Windows has no tmux (ADR 0055): sessions are started by hand there.
#[cfg(not(unix))]
const NOT_ON_WINDOWS: &str = "Swarms run on macOS, Linux and WSL. On native Windows, start each agent by hand; tmux is not native there (ADR 0055).";

#[cfg(not(unix))]
pub fn start(_request: &StartRequest) -> Result<Launched, crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

#[cfg(not(unix))]
pub(crate) fn review_runs(_state: &Path, _workspace: &str) -> Result<Vec<String>, crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

pub(crate) const OWN_TERMINAL: &str = "Use your own terminal.";

/// The processes above this one, or a refusal when a session's host is among them.
pub(crate) fn check_owner(
    state: &Path,
    (action, target): (&str, &str),
    instead: &str,
) -> Result<Vec<langspan_core::ProcessIdentity>, crate::Error> {
    if std::env::var_os("LANGSPAN_SWARM_MEMBER").is_some() {
        return Err(format!("Only the owner can {action} {target}. {instead}").into());
    }
    #[cfg(unix)]
    {
        use crate::process::{STOP_LISTING_TIMEOUT, ancestors};
        let caller = ancestors(64, STOP_LISTING_TIMEOUT).ok_or_else(|| {
            format!("Cannot verify whether the owner asks to {action} {target}. {instead}")
        })?;
        let deadline = std::time::Instant::now() + STOP_LISTING_TIMEOUT;
        let hosts = crate::ipc::client::session_processes(state, deadline)?;
        if let Some(host) = hosts.iter().find(|host| caller.contains(&host.process)) {
            let session = &host.session_id;
            return Err(format!(
                "Only the owner can {action} {target}. Session {session} cannot {action} it. {instead}"
            )
            .into());
        }
        Ok(caller)
    }
    #[cfg(not(unix))]
    {
        let _ = state;
        Ok(Vec::new())
    }
}

pub fn stop(state: &Path, workspace: &str) -> Result<Stopped, crate::Error> {
    stop_selected(state, workspace, None)
}

pub(crate) fn stop_selected(
    state: &Path,
    workspace: &str,
    id: Option<&str>,
) -> Result<Stopped, crate::Error> {
    #[cfg(unix)]
    {
        unix::stop_run(state, workspace, id, &Env::current())
    }
    #[cfg(not(unix))]
    {
        let _ = (state, workspace, id);
        Err(NOT_ON_WINDOWS.into())
    }
}

pub mod launch;

#[cfg(unix)]
pub(crate) mod inferred;
#[cfg(unix)]
mod stop;

#[cfg(not(unix))]
pub(crate) fn return_to_swarm(
    _state: &Path,
    _workspace: &str,
    _id: Option<&str>,
    _owner: Result<(), crate::Error>,
) -> Result<Option<String>, crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

/// What the control pane does to its own swarm's tmux.
#[cfg(not(unix))]
pub(crate) struct Control;

#[cfg(not(unix))]
pub(crate) fn control(_state_dir: &Path, _swarm_id: &str) -> Result<Control, crate::Error> {
    Err(NOT_ON_WINDOWS.into())
}

#[cfg(not(unix))]
impl Control {
    pub(crate) fn focus(&self, _pane_id: &str) -> Result<bool, crate::Error> {
        Err(NOT_ON_WINDOWS.into())
    }

    pub(crate) fn flag(&self, _name: &str, _title: &str) -> Result<(), crate::Error> {
        Err(NOT_ON_WINDOWS.into())
    }
}

#[cfg(unix)]
mod codex_sandbox;
#[cfg(unix)]
mod hosts;
pub(crate) mod requirements;
#[cfg(unix)]
pub(crate) fn supports_host(id: &str) -> bool {
    hosts::get(id).is_ok()
}

#[cfg(not(unix))]
pub(crate) fn supports_host(id: &str) -> bool {
    langspan_core::SWARM_HOSTS.contains(&id) || id == crate::hosts::vendor::GROK_BUILD
}

#[cfg(unix)]
pub use unix::*;

#[cfg(unix)]
mod unix {
    use super::{
        requirements::{Fix, Requirement, Unmet},
        *,
    };
    use crate::{
        install::user_install::detect::{self, UserHome},
        install::{self, Vendor},
        protocol::Request,
        tmux::{self, PaneSpec, Target, Tmux, TmuxEnv, TmuxError},
    };
    use langspan_core::{
        CLAUDE_CODE_HOST, Command, MAX_SWARM, Outcome, SwarmReservation, SwarmStep,
    };
    use std::{ffi::OsString, io::Read};

    /// The variable each pane carries: its swarm's ID. The hook reads it.
    const SWARM_ENV: &str = "LANGSPAN_SWARM";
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
        /// Only read files, and ask each tool whether it is signed in: a tool
        /// that starts for more writes files of its own.
        pub look: bool,
        /// Tools that said a moment ago that they are signed in.
        pub signed_in: Vec<String>,
        pub version_answers: std::time::Duration,
    }

    impl Env {
        pub fn current() -> Self {
            Self {
                tmux: TmuxEnv::current(),
                swarm: std::env::var_os(SWARM_ENV),
                home: None,
                look: false,
                signed_in: Vec::new(),
                version_answers: std::time::Duration::from_secs(15),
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

    /// The launch record at `path`, when one was kept.
    fn read_launch(path: &Path) -> Result<Option<LaunchRecord>, crate::Error> {
        crate::fs::local::read_private(path, LAUNCH_LIMIT)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| {
                    crate::text::newer_record(path, &error)
                        .map_or_else(|| crate::Error::from(error), crate::Error::from)
                })
            })
            .transpose()
    }

    #[cfg(test)]
    #[test]
    fn a_launch_record_from_a_newer_build_is_refused_naming_the_file() {
        let state = std::env::temp_dir().join(format!("ls-launch-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        crate::fs::local::replace_private(
            &state,
            LAUNCH_FILE,
            br#"{"tmux":null,"window_id":"@1","control_pane":"%1","from_the_future":1}"#,
        )
        .unwrap();
        let (shown, unknown) = (
            state.join(LAUNCH_FILE).display().to_string(),
            "from_the_future",
        );
        assert_eq!(
            read_launch(&state.join(LAUNCH_FILE))
                .unwrap_err()
                .to_string(),
            format!(
                "{shown} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {shown} aside"
            )
        );
        std::fs::remove_dir_all(state).unwrap();
    }

    /// Open a swarm: one control pane and one interactive pane per member.
    pub fn start(request: &StartRequest) -> Result<Launched, crate::Error> {
        start_with(request, &Env::current())
    }

    /// `start` with an explicit environment.
    pub fn start_with(request: &StartRequest, env: &Env) -> Result<Launched, crate::Error> {
        start_with_goal(request, env, "")
    }

    /// What every member needs, found before anything is started.
    pub(crate) struct Ready {
        tmux: Tmux,
        hosts: Vec<&'static hosts::Host>,
        programs: std::collections::BTreeMap<&'static str, hosts::Program>,
        notices: Vec<String>,
    }

    /// Checks everything a swarm needs; what is missing is an `Unmet`.
    pub(crate) fn ready(request: &StartRequest, env: &Env) -> Result<Ready, crate::Error> {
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
        let hosts = hosts
            .into_iter()
            .map(hosts::get)
            .collect::<Result<Vec<_>, _>>()?;
        let mut notices = Vec::new();
        let mut programs = std::collections::BTreeMap::new();
        let mut unmet = Vec::new();
        let signed_out = signed_out(&hosts, request.root, env);
        let tmux = Tmux::detect_with_env(request.state_dir, &env.tmux)
            .map_err(|error| unmet.push(("tmux", tmux_missing(error, env.tmux.path.as_deref()))));
        for &host in &hosts {
            if programs.contains_key(host.id) || unmet.iter().any(|(id, _)| *id == host.id) {
                continue;
            }
            let found = host.program(
                request.state_dir,
                request.root,
                request.workspace_id,
                env,
                &mut notices,
            );
            let sign_in = signed_out.get(host.id).cloned().flatten();
            match sign_in {
                Some(need) if env.look => unmet.push((host.id, need)),
                need => notices.extend(need.map(|need| need.to_string())),
            }
            let program = match found.and_then(|program| {
                program.ok_or_else(|| {
                    format!(
                        "{} is not on PATH: install {} to start a swarm.",
                        host.binary, host.id
                    )
                    .into()
                })
            }) {
                Ok(program) => program,
                Err(error) => {
                    unmet.push((host.id, Requirement::of(error)));
                    continue;
                }
            };
            if !env.look {
                notices.extend(host.notices(Some(&program.path), env));
            }
            programs.insert(host.id, program);
        }
        match tmux {
            Ok(tmux) if unmet.is_empty() => Ok(Ready {
                tmux,
                hosts,
                programs,
                notices,
            }),
            _ => Err(Unmet(unmet).into()),
        }
    }

    /// Asks every tool at once: one that asks its own server is slow.
    fn signed_out(
        hosts: &[&'static hosts::Host],
        root: &Path,
        env: &Env,
    ) -> std::collections::BTreeMap<&'static str, Option<Requirement>> {
        let hosts: std::collections::BTreeMap<_, _> = hosts
            .iter()
            .filter(|h| !env.signed_in.iter().any(|id| id == h.id))
            .map(|h| (h.id, *h))
            .collect();
        std::thread::scope(|scope| {
            let asked: Vec<_> = (hosts.into_iter())
                .map(|(id, host)| (id, scope.spawn(move || host.signed_out(root, env))))
                .collect();
            (asked.into_iter())
                .map(|(id, answer)| (id, answer.join().ok().flatten()))
                .collect()
        })
    }

    /// Starts a coordinator where none runs, as a hook does; false when it
    /// started none.
    fn started_coordinator(state_dir: &Path, exe: &Path, env: &Env) -> Result<bool, crate::Error> {
        use crate::ipc::autostart::{Outcome::Started, ensure};
        let home = UserHome::new(env.home.clone())?;
        let service = install::service::installed_for(&home, state_dir);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let exe = install::installed_executable(exe)?;
        Ok(matches!(
            ensure(state_dir, &exe, None, service, until),
            Started { .. }
        ))
    }

    fn tmux_missing(error: crate::tmux::TmuxError, path: Option<&std::ffi::OsStr>) -> Requirement {
        use crate::tmux::TmuxError::{Missing, UnsupportedVersion};
        let why = match &error {
            Missing { .. } => "tmux is required to start a swarm.".to_owned(),
            UnsupportedVersion { found, .. } => {
                format!("tmux {found} is too old for a swarm.")
            }
            _ => return Requirement::of(error.into()),
        };
        match crate::tmux::install_command() {
            page if page.starts_with("http") => Requirement {
                why,
                fix: Fix::Page(page),
            },
            command
                if command.starts_with("brew ")
                    && crate::tmux::resolve_program("brew", path).is_none() =>
            {
                Requirement {
                    why: format!("{why} Homebrew installs it, and is not on PATH either."),
                    fix: Fix::Page("https://brew.sh"),
                }
            }
            command => Requirement {
                why,
                fix: Fix::Run(command.to_owned()),
            },
        }
    }

    pub(crate) fn start_with_goal(
        request: &StartRequest,
        env: &Env,
        goal: &str,
    ) -> Result<Launched, crate::Error> {
        let Ready {
            tmux,
            hosts,
            programs,
            mut notices,
        } = ready(request, env)?;
        if goal.trim().is_empty() {
            notices.extend(hosts.first().map(|lead| lead.lead.notice.to_owned()));
        }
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
                name: format!("{}{}", host.member_prefix, n + 1),
                host: host.records_as.to_owned(),
                session_id: format!("{}{}", host.session_prefix, session_uuid(bytes, 0x40)),
                lead: n == 0,
            })
            .collect();

        let root_text = root.to_str().ok_or("The workspace path is not UTF-8.")?;
        let register = || {
            call(
                &state_dir,
                Command::WorkspaceRegister {
                    workspace_id: request.workspace_id.to_owned(),
                    root: root_text.to_owned(),
                },
                &[request.workspace_id, root_text],
            )
        };
        if let Err(error) = register() {
            if !started_coordinator(&state_dir, &exe, env)? {
                return Err(error);
            }
            register()?;
        }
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
            (request, goal),
            &state_dir,
            (&exe, &programs, &root),
            (&swarm_id, &roster, &hosts, env),
            &mut opened,
            notices,
        );
        launched.inspect_err(|_| {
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
        (request, goal): (&StartRequest, &str),
        state_dir: &Path,
        (exe, programs, root): (
            &Path,
            &std::collections::BTreeMap<&str, hosts::Program>,
            &Path,
        ),
        (swarm_id, roster, hosts, env): (&str, &[SwarmReservation], &[&hosts::Host], &Env),
        opened: &mut Vec<String>,
        notices: Vec<String>,
    ) -> Result<Launched, crate::Error> {
        let dir = swarm_dir(state_dir).join(swarm_id);
        crate::fs::local::private_directory(&swarm_dir(state_dir))?;
        crate::fs::local::private_directory(&dir)?;
        let _panes =
            super::stop::lock_panes(state_dir, swarm_id, "start", std::time::Duration::ZERO)?;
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
                argv: vec![
                    exe.into(),
                    "swarm".into(),
                    "view".into(),
                    swarm_id.into(),
                    "--follow".into(),
                ],
                env: Vec::new(),
            },
        )?;
        opened.push(control.pane_id.clone());
        super::stop::record(state_dir, swarm_id, &control, "control")?;
        let enclosing = matches!(tmux.target(), Target::Enclosing { .. });
        let terminal = tmux.opened(swarm_id, &control)?;
        call(
            state_dir,
            Command::ObserveSwarm {
                swarm_id: swarm_id.into(),
                step: SwarmStep::Opened { terminal },
            },
            &[swarm_id, "opened"],
        )?;

        let launcher = MemberLauncher {
            tmux,
            state_dir,
            swarm_id,
            exe,
            root,
            settings: &settings,
            window: &control.window_id,
            home: env.home.as_deref(),
        };
        let mut members = Vec::new();
        let mut last = control.pane_id.clone();
        for (member, host) in roster.iter().zip(hosts) {
            let program = programs.get(host.id).ok_or("Missing swarm executable.")?;
            let pane = launcher.open(&last, host, program, member, goal)?;
            opened.push(pane.pane_id.clone());
            last = pane.pane_id.clone();
            members.push(LaunchedMember {
                name: member.name.clone(),
                host: host.id.to_owned(),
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
            notices,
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

    struct MemberLauncher<'a> {
        tmux: &'a Tmux,
        state_dir: &'a Path,
        swarm_id: &'a str,
        exe: &'a Path,
        root: &'a Path,
        settings: &'a Path,
        window: &'a str,
        home: Option<&'a Path>,
    }

    impl MemberLauncher<'_> {
        fn open(
            &self,
            target: &str,
            host: &hosts::Host,
            program: &hosts::Program,
            member: &SwarmReservation,
            goal: &str,
        ) -> Result<tmux::CreatedPane, crate::Error> {
            let (uuid, mut pane) = host.pane(
                &program.path,
                member,
                self.root,
                self.settings,
                self.home,
                goal,
            )?;
            if let Some(dir) = &program.codex_home {
                pane.env.push(("CODEX_HOME".into(), dir.into()));
            }
            if member.lead && !goal.trim().is_empty() {
                pane.env
                    .push(("LANGSPAN_SWARM_WORKING_LEAD".into(), self.swarm_id.into()));
            }
            pane.env
                .push(("LANGSPAN_SWARM_CLI".into(), self.exe.into()));
            let held =
                self.tmux
                    .hold_pane(target, self.swarm_id, self.state_dir, self.exe, uuid, pane)?;
            let pane_id = held.pane.pane_id.clone();
            (|| -> Result<tmux::CreatedPane, crate::Error> {
                self.tmux.apply_swarm_layout(self.window)?;
                record_started(
                    self.state_dir,
                    self.swarm_id,
                    member,
                    &held.pane,
                    self.tmux.call_timeout(),
                )?;
                Ok(self.tmux.release(held)?)
            })()
            .inspect_err(|_| {
                let _ = self.tmux.kill_swarm_pane(&pane_id, self.swarm_id);
            })
        }
    }

    fn record_started(
        state_dir: &Path,
        swarm_id: &str,
        member: &SwarmReservation,
        pane: &tmux::CreatedPane,
        timeout: std::time::Duration,
    ) -> Result<(), crate::Error> {
        if !super::stop::leads_group(pane.pid, timeout) {
            return Err("The agent pane does not lead its own process group.".into());
        }
        super::stop::record(state_dir, swarm_id, pane, &member.name)?;
        let acknowledgement = call(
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
        if let Outcome::Swarm { swarm } = acknowledgement
            && swarm.swarm_id == swarm_id
            && swarm.members.iter().any(|record| {
                record.reservation == *member
                    && record.state == langspan_core::SwarmMemberState::Started
                    && record
                        .pane
                        .as_ref()
                        .is_some_and(|p| p.pane_id == pane.pane_id && p.pid == pane.pid)
            })
        {
            return Ok(());
        }
        Err("The coordinator did not acknowledge this member's pane and PID.".into())
    }

    pub(crate) fn current_swarm(
        state_dir: &Path,
        workspace_id: &str,
    ) -> Result<langspan_core::Swarm, crate::Error> {
        get_swarm(state_dir, workspace_id, None)
    }

    fn get_swarm(
        state_dir: &Path,
        workspace_id: &str,
        id: Option<&str>,
    ) -> Result<langspan_core::Swarm, crate::Error> {
        match call(
            state_dir,
            Command::SwarmGet {
                swarm_id: id.map(str::to_owned),
                workspace_id: workspace_id.into(),
            },
            &[workspace_id, id.unwrap_or("")],
        )? {
            Outcome::Swarm { swarm } => Ok(*swarm),
            other => Err(format!("unexpected reply: {other:?}").into()),
        }
    }

    pub(crate) fn review_runs(state: &Path, workspace: &str) -> Result<Vec<String>, crate::Error> {
        let Outcome::Dashboard { dashboard } = call(state, Command::Dashboard, &[])? else {
            return Err("Expected the workspace dashboard.".into());
        };
        let mut runs = Vec::new();
        let mut ended = 0;
        for view in dashboard.swarms {
            let s = view.swarm;
            if s.workspace_id != workspace {
                continue;
            }
            if s.ended.is_some() {
                let Some(t) = &s.terminal else { continue };
                if ended == 3 {
                    continue;
                }
                let tmux = Tmux::recorded(t, &TmuxEnv::current());
                if !tmux.present(t)? {
                    continue;
                }
                let mut open = false;
                for pane in std::iter::once(t.control_pane.as_str()).chain(
                    s.members
                        .iter()
                        .filter_map(|m| m.pane.as_ref().map(|p| p.pane_id.as_str())),
                ) {
                    match tmux.pane_swarm_tag(pane) {
                        Ok(tag) if tag.as_deref() == Some(&s.swarm_id) => {
                            open = true;
                            break;
                        }
                        Ok(_) => {}
                        Err(e) if target_gone(&e) => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                if !open {
                    continue;
                }
                ended += 1;
            }
            runs.push(s.swarm_id);
        }
        if dashboard.more_swarms > 0
            && runs.len() == ended
            && let Ok(swarm) = current_swarm(state, workspace)
        {
            runs.insert(0, swarm.swarm_id);
        }
        Ok(runs)
    }

    pub(super) fn check_add_control(
        state: &Path,
        workspace: &str,
        swarm_id: &str,
    ) -> Result<(), crate::Error> {
        const CLOSED: &str =
            "The control pane is closed; reattach with `langspan swarm attach` to add agents.";
        let swarm = current_swarm(state, workspace)?;
        if swarm.swarm_id != swarm_id {
            return Err(format!("This workspace is running swarm {}.", swarm.swarm_id).into());
        }
        let terminal = swarm.terminal.as_ref().ok_or(CLOSED)?;
        let tmux = Tmux::recorded(terminal, &TmuxEnv::current());
        match tmux.control_pid(terminal, swarm_id) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(CLOSED.into()),
            Err(e) if target_gone(&e) => Err(CLOSED.into()),
            Err(e) => Err(e.into()),
        }
    }

    pub(crate) fn refresh_panes(
        state: &Path,
        workspace_id: &str,
        swarm_id: &str,
        watchers: &mut std::collections::BTreeMap<String, super::inferred::Watcher>,
    ) -> Result<(), crate::Error> {
        let swarm = get_swarm(state, workspace_id, Some(swarm_id))?;
        let Some(terminal) = &swarm.terminal else {
            return Ok(());
        };
        let env = Env::current();
        if swarm.swarm_id != swarm_id
            || env.swarm.as_deref() != Some(swarm_id.as_ref())
            || env.tmux.tmux_pane.as_deref() != Some(terminal.control_pane.as_ref())
        {
            return Ok(());
        }
        let tmux = Tmux::recorded(terminal, &env.tmux);
        super::inferred::refresh(state, &swarm, terminal, &tmux, watchers)?;
        if swarm.ended.is_none()
            && swarm
                .members
                .iter()
                .any(|m| m.state == langspan_core::SwarmMemberState::Requested)
        {
            open_requested(state, &swarm, terminal, &tmux, &env)?;
        }
        for name in tmux.closed_member_panes(terminal, &swarm)? {
            call(
                state,
                Command::ObserveSwarm {
                    swarm_id: swarm_id.into(),
                    step: SwarmStep::PaneClosed {
                        member: name.clone(),
                    },
                },
                &[swarm_id, &name, "pane-closed"],
            )?;
        }
        Ok(())
    }

    fn open_requested(
        state: &Path,
        swarm: &langspan_core::Swarm,
        terminal: &langspan_core::SwarmTerminal,
        tmux: &Tmux,
        env: &Env,
    ) -> Result<(), crate::Error> {
        let swarm_id = swarm.swarm_id.as_str();
        if tmux.control_pid(terminal, swarm_id)? != Some(std::process::id()) {
            return Ok(());
        }
        if !swarm
            .members
            .iter()
            .any(|m| m.state == langspan_core::SwarmMemberState::Requested)
        {
            return Ok(());
        }
        let _panes =
            super::stop::lock_panes(state, swarm_id, "control pane", std::time::Duration::ZERO)?;
        let root = std::env::current_dir()?;
        let exe = std::env::current_exe()?;
        let settings = swarm_dir(state).join(swarm_id).join(SETTINGS_FILE);
        let launcher = MemberLauncher {
            tmux,
            state_dir: state,
            swarm_id,
            exe: &exe,
            root: &root,
            settings: &settings,
            window: &terminal.window_id,
            home: env.home.as_deref(),
        };
        for member in swarm
            .members
            .iter()
            .filter(|m| m.state == langspan_core::SwarmMemberState::Requested)
        {
            let reservation = &member.reservation;
            let opened = (|| -> Result<(), crate::Error> {
                let host = &hosts::CLAUDE;
                if reservation.host != host.id {
                    return Err("Choose Claude Code for the new pane.".into());
                }
                let program = host
                    .program(state, &root, &swarm.workspace_id, env, &mut Vec::new())?
                    .ok_or("Claude Code is missing from PATH.")?;
                launcher.open(&terminal.control_pane, host, &program, reservation, "")?;
                Ok(())
            })();
            if let Err(error) = opened {
                call(
                    state,
                    Command::ObserveSwarm {
                        swarm_id: swarm_id.into(),
                        step: SwarmStep::Unstarted {
                            member: reservation.name.clone(),
                            reason: "The control pane could not start the agent.".into(),
                        },
                    },
                    &[swarm_id, &reservation.name, "unstarted"],
                )?;
                return Err(error);
            }
        }
        Ok(())
    }

    fn server_gone<T>(state: &Path, swarm_id: &str) -> Result<T, crate::Error> {
        call(
            state,
            Command::ObserveSwarm {
                swarm_id: swarm_id.into(),
                step: SwarmStep::ServerGone,
            },
            &[swarm_id, "server-gone"],
        )?;
        Err(format!("Swarm {swarm_id} ended (server_gone).").into())
    }

    /// Goes to the swarm's window, or says where it is. An agent, whom `owner`
    /// refuses, is only told: it never moves what the owner looks at.
    pub(crate) fn return_to_swarm(
        state: &Path,
        workspace: &str,
        id: Option<&str>,
        owner: Result<(), crate::Error>,
    ) -> Result<Option<String>, crate::Error> {
        let swarm = match id {
            Some(id) => get_swarm(state, workspace, Some(id))?,
            None => {
                let id = review_runs(state, workspace)?
                    .into_iter()
                    .next()
                    .ok_or("No swarm to return to in this workspace.")?;
                get_swarm(state, workspace, Some(&id))?
            }
        };
        let terminal = swarm.terminal.as_ref().ok_or("No terminal location was recorded for this swarm. Return through the original tmux session.")?;
        let env = TmuxEnv::current();
        let tmux = Tmux::recorded(terminal, &env);
        let mut caller = env.clone();
        if let Err(refused) = owner {
            if !matches!(
                terminal.target,
                langspan_core::SwarmTarget::Enclosing { .. }
            ) {
                return Err(refused);
            }
            caller.tmux = None;
        }
        match tmux.visit(terminal, &swarm.swarm_id, &caller)? {
            tmux::Visit::Here => Ok(None),
            tmux::Visit::Destination(command) => Ok(Some(command)),
            tmux::Visit::Gone => server_gone(state, &swarm.swarm_id),
        }
    }

    /// `stop` with an explicit environment.
    pub fn stop_with(
        state_dir: &Path,
        workspace_id: &str,
        env: &Env,
    ) -> Result<Stopped, crate::Error> {
        stop_run(state_dir, workspace_id, None, env)
    }

    pub(super) fn stop_run(
        state_dir: &Path,
        workspace_id: &str,
        id: Option<&str>,
        env: &Env,
    ) -> Result<Stopped, crate::Error> {
        let swarm_id = get_swarm(state_dir, workspace_id, id)?.swarm_id;
        let caller = super::check_owner(state_dir, ("stop", "a swarm"), super::OWN_TERMINAL)?;
        let wait = super::stop::stop_lock_wait();
        let _panes = super::stop::lock_panes(state_dir, &swarm_id, "stop", wait)?;
        let swarm = get_swarm(state_dir, workspace_id, Some(&swarm_id))?;
        for member in &swarm.members {
            if let Some(pane) = &member.pane
                && super::stop::original(
                    state_dir,
                    &swarm_id,
                    &pane.pane_id,
                    &member.reservation.name,
                )?
                .is_some_and(|identity| caller.contains(&identity))
            {
                return Err(
                    "Only the owner can stop a swarm. Run Stop outside the agent pane.".into(),
                );
            }
        }
        let record: Option<LaunchRecord> = if swarm.terminal.is_some() {
            None
        } else {
            read_launch(&swarm_dir(state_dir).join(&swarm_id).join(LAUNCH_FILE))?
        };
        let mut stopped = Stopped {
            swarm_id: swarm_id.clone(),
            killed: Vec::new(),
            left: Vec::new(),
        };
        let mut caller = None;
        match server(state_dir, env, record.as_ref(), &swarm) {
            Ok(tmux) => {
                super::stop::members(state_dir, &tmux, &swarm, &mut stopped)?;
                for closed in super::stop::closed_live_members(&swarm, &stopped) {
                    let recorded = call(
                        state_dir,
                        Command::ObserveSwarm {
                            swarm_id: swarm_id.clone(),
                            step: SwarmStep::PaneClosed {
                                member: closed.into(),
                            },
                        },
                        &[&swarm_id, closed, "stop-closed"],
                    );
                    if let Err(error) = recorded {
                        eprintln!("Could not record that {closed}'s pane closed: {error}");
                    }
                }
                if let Some(control) = swarm
                    .terminal
                    .as_ref()
                    .map(|t| &t.control_pane)
                    .or_else(|| record.as_ref().map(|r| &r.control_pane))
                {
                    if env.tmux.tmux_pane.as_deref() == Some(control.as_ref())
                        && env.swarm.as_deref() == Some(swarm_id.as_ref())
                    {
                        caller = Some((tmux, control));
                    } else {
                        super::stop::close_control(state_dir, &tmux, control, &mut stopped)?;
                    }
                }
            }
            Err(error) if target_gone(&error) => {}
            Err(error) => return Err(error.into()),
        }
        call(
            state_dir,
            Command::SwarmStop {
                swarm_id: swarm_id.clone(),
            },
            &[&swarm_id],
        )?;
        // Killing our own pane can end this process.
        if let Some((tmux, pane)) = caller {
            super::stop::close_control(state_dir, &tmux, pane, &mut stopped)?;
        }
        Ok(stopped)
    }

    /// What the control pane does to its own swarm's tmux: move focus to a
    /// member's pane, and carry the waiting flag in the window's name and,
    /// on the private server, the terminal's title.
    pub(crate) struct Control {
        tmux: Tmux,
        swarm_id: String,
        window_id: String,
    }

    /// The tmux of the running swarm `swarm_id`, found the way `stop` finds it.
    pub(crate) fn control(state_dir: &Path, swarm_id: &str) -> Result<Control, crate::Error> {
        let dashboard = match call(state_dir, Command::Dashboard, &[])? {
            Outcome::Dashboard { dashboard } => dashboard,
            other => return Err(format!("unexpected reply: {other:?}").into()),
        };
        let swarm = (dashboard.swarms.into_iter())
            .map(|view| view.swarm)
            .find(|swarm| swarm.swarm_id == swarm_id)
            .ok_or("That swarm is not running.")?;
        if let Some(terminal) = &swarm.terminal {
            let tmux = Tmux::recorded(terminal, &TmuxEnv::current());
            if !tmux.present(terminal)? {
                return server_gone(state_dir, swarm_id);
            }
            return Ok(Control {
                tmux,
                swarm_id: swarm_id.into(),
                window_id: terminal.window_id.clone(),
            });
        }
        let record = read_launch(&swarm_dir(state_dir).join(swarm_id).join(LAUNCH_FILE))?
            .ok_or("The swarm's launch record is missing.")?;
        Ok(Control {
            tmux: server(state_dir, &Env::current(), Some(&record), &swarm)?,
            swarm_id: swarm_id.to_owned(),
            window_id: record.window_id,
        })
    }

    impl Control {
        /// Focus `pane_id` when its own tag names this swarm; false otherwise.
        pub(crate) fn focus(&self, pane_id: &str) -> Result<bool, crate::Error> {
            if !self.tmux.focus_swarm_pane(pane_id, &self.swarm_id)? {
                return Ok(false);
            }
            self.tmux.select_window(&self.window_id)?;
            Ok(true)
        }

        /// Name the swarm's window `name`; on the private server, also make
        /// `title` the title tmux gives the outer terminal.
        pub(crate) fn flag(&self, name: &str, title: &str) -> Result<(), crate::Error> {
            if matches!(self.tmux.target(), Target::Private { .. }) {
                self.tmux
                    .set_private_title(&tmux::session_name(&self.swarm_id), title)?;
            }
            self.tmux.rename_window(&self.window_id, name)?;
            Ok(())
        }
    }

    /// Kill `pane` when its own tag names the swarm. A pane already gone is
    /// neither killed nor left; a tmux that does not answer is an error,
    /// so the swarm is not marked stopped while its panes may run.
    pub(super) fn kill(tmux: &Tmux, pane: &str, stopped: &mut Stopped) -> Result<(), crate::Error> {
        match tmux.kill_swarm_pane(pane, &stopped.swarm_id) {
            Ok(true) => stopped.killed.push(pane.to_owned()),
            Ok(false) => stopped.left.push(pane.to_owned()),
            Err(error) if target_gone(&error) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    pub(super) fn target_gone(error: &TmuxError) -> bool {
        match error {
            // display-message prints an empty pane or session ID for a missing target.
            TmuxError::InvalidOutput { command, output } => {
                matches!(command.as_str(), "show-options" | "display-message")
                    && output.trim().is_empty()
            }
            TmuxError::CommandFailed { stderr, .. } => {
                stderr.starts_with("no server running on ")
                    || (stderr.starts_with("error connecting to ")
                        && stderr.ends_with("(No such file or directory)"))
            }
            _ => false,
        }
    }

    /// The server the swarm opened on: the owner's tmux named in its launch
    /// record, reached through any of its panes, or else the private one.
    fn server(
        state_dir: &Path,
        env: &Env,
        record: Option<&LaunchRecord>,
        swarm: &langspan_core::Swarm,
    ) -> Result<Tmux, TmuxError> {
        if let Some(terminal) = &swarm.terminal {
            return Ok(Tmux::recorded(terminal, &env.tmux));
        }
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
                Err(error) if target_gone(&error) => last = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or_else(|| TmuxError::InvalidArgument("No recorded pane.".into())))
    }

    /// Inspect the settings Claude reads at the pane cwd (ADR 0010). A linked
    /// worktree inherits the main checkout's local file, but starts its own session.
    pub(super) fn hooked(state_dir: &Path, root: &Path, env: &Env) -> Result<(), crate::Error> {
        let vendor = Vendor::ClaudeCode;
        let home = UserHome::new(env.home.clone())?;
        let super::launch::ClaudeSettings {
            root,
            local_root,
            local,
            shared,
            user,
        } = super::launch::ClaudeSettings::read(
            root,
            home.files(vendor).hooks,
            std::time::Instant::now() + env.tmux.call_timeout(),
        )?;
        // The first explicit setting wins, including an explicit false.
        if let Some((file, true)) = [&local, &shared, &user]
            .into_iter()
            .find_map(|(file, settings)| Some((file, settings.get("disableAllHooks")?.as_bool()?)))
        {
            return Err(format!(
                "Claude Code hooks are disabled by disableAllHooks in {}.",
                file.display()
            )
            .into());
        }
        let runnable = |exe: &Path, state: &Path| {
            install::same_directory(state, state_dir)
                && exe
                    .metadata()
                    .is_ok_and(|m| crate::fs::local::is_executable(&m))
        };
        let project = |dir: &Path, settings: &serde_json::Value| {
            if install::managed_hooks(settings, |h| install::is_managed_for(vendor, h)).is_empty() {
                return None;
            }
            Some(complete_hooks(settings, |h| {
                install::parse_project_hook(vendor, h).is_some_and(|hook| {
                    install::same_directory(&hook.root, dir)
                        && runnable(&hook.executable, &hook.state_dir)
                })
            }))
        };
        let coverage = if local_root == root {
            project(&root, &local.1).or_else(|| project(&root, &shared.1))
        } else {
            project(&root, &shared.1).or_else(|| project(&local_root, &local.1))
        };
        if coverage.unwrap_or_else(|| {
            complete_hooks(&user.1, |h| {
                install::parse_user_hook(vendor, h)
                    .is_some_and(|hook| runnable(&hook.executable, &hook.state_dir))
            })
        }) {
            return Ok(());
        }
        let report = detect::inspect(vendor, &home, state_dir);
        let command = report
            .next_step
            .unwrap_or_else(|| detect::install_command(vendor, &home, state_dir));
        Err(Requirement {
            why: "Claude Code's LangSpan hooks don't cover this workspace, so its agents could not join a swarm.".into(),
            fix: Fix::Run(command),
        }
        .into())
    }

    fn complete_hooks(
        settings: &serde_json::Value,
        ours: impl Fn(&serde_json::Value) -> bool,
    ) -> bool {
        install::missing_events(Vendor::ClaudeCode, settings, &ours).is_empty()
            && install::stale_matchers(Vendor::ClaudeCode, settings, ours).is_empty()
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
    pub(super) fn call(
        state_dir: &Path,
        command: Command,
        key: &[&str],
    ) -> Result<Outcome, crate::Error> {
        let kind = match &command {
            Command::WorkspaceRegister { .. } => "swarm-workspace",
            Command::SwarmStart { .. } => "swarm-start",
            Command::ObserveSwarm { .. } => "swarm-pane",
            Command::SwarmStop { .. } => "swarm-stop",
            _ => "swarm-read",
        };
        let request = Request::new(crate::ids::wire_id(kind, key), command);
        match crate::ipc::client::call(state_dir, &request)?.outcome {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_uuid_has_version_4_and_the_rfc_variant() {
        let id = session_uuid(&[0xff; 16], 0x40);
        assert_eq!(id, "ffffffff-ffff-4fff-bfff-ffffffffffff");
        let id = session_uuid(&[0; 16], 0x40);
        assert_eq!(id, "00000000-0000-4000-8000-000000000000");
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
