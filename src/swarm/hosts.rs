use super::{Env, codex_hooks, unix::hooked};
use crate::tmux::{self, PaneSpec};
use langspan_core::{CLAUDE_CODE_HOST, CODEX_HOST, SwarmReservation};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Instant,
};

type Preflight = fn(&str, &Path, &Path, &str, &Env) -> Result<Option<PathBuf>, crate::Error>;

pub(super) struct Host {
    pub(super) id: &'static str,
    pub(super) binary: &'static str,
    pub(super) member_prefix: &'static str,
    pub(super) session_prefix: &'static str,
    preflight: Preflight,
    argv: fn(&Path, &str, &Path) -> Vec<OsString>,
}

pub(super) const CLAUDE: Host = Host {
    id: CLAUDE_CODE_HOST,
    binary: "claude",
    member_prefix: "claude-",
    session_prefix: "claude-code.",
    preflight: |binary, state, root, _, env| {
        hooked(state, root, env)?;
        Ok(tmux::resolve_program(binary, env.tmux.path.as_deref()))
    },
    argv: |program, uuid, settings| {
        vec![
            program.into(),
            "--session-id".into(),
            uuid.into(),
            "--settings".into(),
            settings.into(),
        ]
    },
};

const HOSTS: &[Host] = &[
    CLAUDE,
    Host {
        id: CODEX_HOST,
        binary: "codex",
        member_prefix: "codex-",
        session_prefix: "codex.",
        preflight: |binary, state, root, workspace, env| {
            let program = tmux::resolve_program(binary, env.tmux.path.as_deref());
            if let Some(path) = &program {
                codex_hooks::preflight(
                    path,
                    env.home.as_deref(),
                    root,
                    state,
                    workspace,
                    Instant::now() + tmux::CALL_TIMEOUT,
                )?;
            }
            Ok(program)
        },
        argv: |program, _, _| vec![program.into(), "--no-daemon".into()],
    },
];

pub(super) fn get(id: &str) -> Result<&'static Host, crate::Error> {
    HOSTS.iter().find(|host| host.id == id).ok_or_else(|| {
        format!("{id} is not offered for swarms. Choose claude-code or codex.").into()
    })
}

impl Host {
    pub(super) fn program(
        &self,
        state: &Path,
        root: &Path,
        workspace: &str,
        env: &Env,
    ) -> Result<Option<PathBuf>, crate::Error> {
        (self.preflight)(self.binary, state, root, workspace, env)
    }

    pub(super) fn pane<'a>(
        &self,
        program: &Path,
        member: &'a SwarmReservation,
        root: &Path,
        settings: &Path,
    ) -> Result<(&'a str, PaneSpec), crate::Error> {
        let uuid = member
            .session_id
            .strip_prefix(self.session_prefix)
            .ok_or("A reserved session ID lost its host.")?;
        Ok((
            uuid,
            PaneSpec {
                cwd: root.to_owned(),
                title: member.name.clone(),
                argv: (self.argv)(program, uuid, settings),
                env: vec![("LANGSPAN_SWARM_MEMBER".into(), member.name.clone().into())],
            },
        ))
    }
}

#[test]
fn host_table_covers_the_offered_hosts() {
    assert_eq!(
        HOSTS.iter().map(|host| host.id).collect::<Vec<_>>(),
        langspan_core::SWARM_HOSTS
    );
}
