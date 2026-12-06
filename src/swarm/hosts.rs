use super::{Env, codex_hooks, unix::hooked};
use crate::tmux::{self, PaneSpec};
use langspan_core::{CLAUDE_CODE_HOST, CODEX_HOST, SwarmReservation};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Instant,
};

const FIRST_PROMPT: &str = "You are in a LangSpan swarm. Wait for a message from the lead.";

enum Joins {
    AtLaunch,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "No offered host has evidence for joining at its first prompt yet"
        )
    )]
    AtFirstPrompt {
        flag: Option<&'static str>,
    },
}

type Preflight = fn(&str, &Path, &Path, &str, &Env) -> Result<Option<PathBuf>, crate::Error>;

pub(super) struct Host {
    pub(super) id: &'static str,
    pub(super) binary: &'static str,
    pub(super) member_prefix: &'static str,
    pub(super) session_prefix: &'static str,
    joins: Joins,
    preflight: Preflight,
    argv: fn(&Path, &str, &Path) -> Vec<OsString>,
}

pub(super) const CLAUDE: Host = Host {
    id: CLAUDE_CODE_HOST,
    binary: "claude",
    member_prefix: "claude-",
    session_prefix: "claude-code.",
    joins: Joins::AtLaunch,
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
        joins: Joins::AtLaunch,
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
        let mut argv = (self.argv)(program, uuid, settings);
        if let Joins::AtFirstPrompt { flag } = self.joins {
            argv.extend(flag.map(OsString::from));
            argv.push(FIRST_PROMPT.into());
        }
        Ok((
            uuid,
            PaneSpec {
                cwd: root.to_owned(),
                title: member.name.clone(),
                argv,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pane_argv(host: &Host) -> Vec<OsString> {
        let member = SwarmReservation {
            name: "member".into(),
            host: host.id.into(),
            session_id: format!("{}abc", host.session_prefix),
            lead: false,
        };
        host.pane(
            Path::new("program"),
            &member,
            Path::new("."),
            Path::new("settings"),
        )
        .unwrap()
        .1
        .argv
    }

    #[test]
    fn offered_hosts_require_evidence_to_join_at_first_prompt() {
        for host in HOSTS {
            assert!(
                matches!(host.joins, Joins::AtLaunch),
                "{} is marked AtFirstPrompt. That needs its retained join capture \
                 (docs/plans/0063-slice-4-more-harnesses.md section 5 (a)) and removing \
                 the expect(dead_code) on Joins::AtFirstPrompt.",
                host.id
            );
        }
    }

    #[test]
    fn offered_hosts_join_at_launch_with_the_original_argv() {
        for (id, expected) in [
            (
                "claude-code",
                &["program", "--session-id", "abc", "--settings", "settings"][..],
            ),
            ("codex", &["program", "--no-daemon"][..]),
        ] {
            let host = get(id).unwrap();
            assert!(matches!(host.joins, Joins::AtLaunch));
            assert_eq!(pane_argv(host), expected);
        }
    }

    #[test]
    fn first_prompt_uses_the_hosts_startup_form_once() {
        for flag in [None, Some("-i")] {
            let host = Host {
                joins: Joins::AtFirstPrompt { flag },
                ..CLAUDE
            };
            let mut expected = vec!["program", "--session-id", "abc", "--settings", "settings"];
            expected.extend(flag);
            expected.push(FIRST_PROMPT);
            assert_eq!(pane_argv(&host), expected);
        }
    }

    #[test]
    fn first_prompt_matches_the_owner_decision() {
        assert_eq!(
            FIRST_PROMPT.as_bytes(),
            b"You are in a LangSpan swarm. Wait for a message from the lead."
        );
    }
}
