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
    AtFirstPrompt { flag: Option<&'static str> },
}

pub(super) struct Lead {
    argv: &'static [&'static str],
    pub(super) notice: &'static str,
}

const CLAUDE_LEAD: Lead = Lead {
    argv: &[
        "--tools",
        "Bash,Glob,Grep,Read",
        "--disallowedTools",
        "ListAgents",
        "SendMessage",
        "Task",
        "Agent",
        "Workflow",
        "ToolSearch",
        "WebSearch",
        "WebFetch",
        "RemoteTrigger",
        "ScheduleWakeup",
        "CronCreate",
        "CronDelete",
        "CronList",
        "PushNotification",
        "Monitor",
        "TaskStop",
        "EnterWorktree",
        "ExitWorktree",
        "DesignSync",
        "McpTaskCheck",
        "NotebookEdit",
        "Edit",
        "Write",
    ],
    notice: "The Claude Code lead starts with built-in tools limited to Bash, Glob, Grep and Read; the mechanism is verified in print mode only, and its effect on MCP tools is unverified. Its shell stays for langspan commands; your Claude Code permissions decide any other command.",
};

type Preflight =
    fn(&str, &Path, &Path, &str, &Env, &mut Vec<String>) -> Result<Option<PathBuf>, crate::Error>;

pub(super) struct Host {
    pub(super) id: &'static str,
    pub(super) records_as: &'static str,
    pub(super) binary: &'static str,
    pub(super) member_prefix: &'static str,
    pub(super) session_prefix: &'static str,
    verified_versions: &'static [&'static str],
    joins: Joins,
    preflight: Preflight,
    argv: fn(&Path, &str, &Path) -> Vec<OsString>,
    pub(super) lead: Lead,
}

pub(super) const CLAUDE: Host = Host {
    id: CLAUDE_CODE_HOST,
    records_as: CLAUDE_CODE_HOST,
    binary: "claude",
    member_prefix: "claude-",
    session_prefix: "claude-code.",
    verified_versions: &["2.1.337"],
    joins: Joins::AtLaunch,
    preflight: |binary, state, root, _, env, _| {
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
    lead: CLAUDE_LEAD,
};

const HOSTS: &[Host] = &[
    CLAUDE,
    Host {
        id: CODEX_HOST,
        records_as: CODEX_HOST,
        binary: "codex",
        member_prefix: "codex-",
        session_prefix: "codex.",
        verified_versions: &["0.174.0"],
        joins: Joins::AtLaunch,
        preflight: |binary, state, root, workspace, env, _| {
            let program = tmux::resolve_program(binary, env.tmux.path.as_deref());
            if let Some(path) = &program {
                codex_hooks::preflight(
                    path,
                    env.home.as_deref(),
                    root,
                    state,
                    workspace,
                    Instant::now() + env.tmux.call_timeout(),
                )?;
            }
            Ok(program)
        },
        argv: |program, _, _| vec![program.into(), "--no-daemon".into()],
        lead: Lead {
            argv: &[],
            notice: "LangSpan can't remove a Codex lead's edit and shell tools: Codex's workspace-write sandbox also blocks LangSpan's socket, and no other Codex setting is verified. LangSpan's hooks refuse the lead's edits and named shell writes of files the repository keeps, naming a worker to hand them to; other shell commands can still change files.",
        },
    },
    Host {
        id: langspan_core::ANTIGRAVITY_HOST,
        records_as: langspan_core::ANTIGRAVITY_HOST,
        binary: "agy",
        member_prefix: "agy-",
        session_prefix: "antigravity.",
        verified_versions: &["1.5.25"],
        joins: Joins::AtFirstPrompt { flag: Some("-i") },
        preflight: |binary, state, root, workspace, env, notices| {
            let program = tmux::resolve_program(binary, env.tmux.path.as_deref());
            if program.is_some() {
                agy_hooks(state, root, workspace, env.home.as_deref(), notices)?;
            }
            Ok(program)
        },
        argv: |program, _, _| vec![program.into()],
        lead: Lead {
            argv: &[],
            notice: "LangSpan can't remove an Antigravity lead's edit and shell tools: no Antigravity setting that removes them is verified. LangSpan's hooks refuse the lead's edits and named shell writes of files the repository keeps, naming a worker to hand them to; other shell commands can still change files.",
        },
    },
];

static GROK: Host = Host {
    id: crate::hosts::vendor::GROK_BUILD,
    records_as: CLAUDE_CODE_HOST,
    binary: "grok",
    member_prefix: "grok-",
    session_prefix: "claude-code.",
    verified_versions: &[],
    joins: Joins::AtLaunch,
    preflight: |binary, state, _, _, env, _| {
        let program = tmux::resolve_program(binary, env.tmux.path.as_deref());
        if program.is_some() {
            grok_hooks(state, env.home.as_deref())?;
        }
        Ok(program)
    },
    argv: |program, _, _| vec![program.into()],
    lead: Lead {
        argv: &[],
        notice: "LangSpan can't remove a Grok Build lead's edit and shell tools: no Grok setting that removes them is verified. LangSpan's hooks refuse the lead's edits and named shell writes of files the repository keeps, naming a worker to hand them to; other shell commands can still change files.",
    },
};

pub(super) fn get(id: &str) -> Result<&'static Host, crate::Error> {
    HOSTS
        .iter()
        .chain([&GROK])
        .find(|host| host.id == id && langspan_core::SWARM_HOSTS.contains(&host.records_as))
        .ok_or_else(|| {
            format!(
                "{id} is not offered for swarms. Choose claude-code, codex, antigravity or grok."
            )
            .into()
        })
}

pub(super) fn offered(path: Option<&std::ffi::OsStr>) -> Vec<&'static str> {
    HOSTS
        .iter()
        .filter(|host| get(host.id).is_ok())
        .chain((tmux::resolve_program(GROK.binary, path).is_some()).then_some(&GROK))
        .map(|host| host.id)
        .collect()
}

fn grok_hooks(state: &Path, home: Option<&Path>) -> Result<(), crate::Error> {
    use crate::install::{self, Vendor, grok, user_install::detect};

    let home = detect::UserHome::new(home.map(Path::to_owned))?;
    let dir = grok::home(&home.home, home.env_path("GROK_HOME"));
    let file = dir.as_deref().map(grok::hooks_path);
    let settings = match &file {
        Some(file) => install::read(file)?.unwrap_or_default(),
        None => serde_json::Value::Null,
    };
    let joins = settings["hooks"]["SessionStart"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|group| group["hooks"].as_array())
        .flatten()
        .filter_map(grok::registration)
        .any(|hook| {
            install::same_directory(&hook.state_dir, state)
                && hook
                    .executable
                    .metadata()
                    .is_ok_and(|m| crate::fs::local::is_executable(&m))
        });
    if joins {
        return Ok(());
    }
    let install = detect::install_command(Vendor::ClaudeCode, &home, state);
    Err(match file {
        Some(file) => format!("Grok Build's native LangSpan hooks in {} don't send this coordinator's session-start hook, so a Grok agent could not join a swarm. Run `{install}` first.", file.display()),
        None => format!("Grok Build's home (~/.grok or GROK_HOME) is missing, so LangSpan has not installed its native Grok hooks. Start `grok` once, then run `{install}`."),
    }
    .into())
}

fn agy_hooks(
    state: &Path,
    root: &Path,
    workspace: &str,
    home: Option<&Path>,
    notices: &mut Vec<String>,
) -> Result<(), crate::Error> {
    use crate::install::{self, Vendor};

    let vendor = Vendor::Antigravity;
    let file = root.join(".agents/hooks.json");
    let settings = install::read(&file)?.unwrap_or_default();
    let ours = |entry: &serde_json::Value| {
        install::parse_project_hook(vendor, entry).is_some_and(|hook| {
            hook.workspace_id == workspace
                && install::same_directory(&hook.root, root)
                && install::same_directory(&hook.state_dir, state)
                && hook
                    .executable
                    .metadata()
                    .is_ok_and(|m| crate::fs::local::is_executable(&m))
        })
    };
    if !install::switched_off(vendor, &settings)
        && install::missing_events(vendor, &settings, ours).is_empty()
        && install::stale_matchers(vendor, &settings, ours).is_empty()
    {
        let table = vendor.installed_table(&settings);
        let home = crate::install::user_install::detect::UserHome::new(home.map(Path::to_owned))?;
        let global = home.files(vendor).hooks;
        let Some(user) = install::read(&global)? else {
            return Ok(());
        };
        let project = format!(
            "langspan hooks install antigravity --workspace {} --root {} --state-dir {} --apply",
            install::quote(workspace),
            install::quote(&root.to_string_lossy()),
            install::quote(&state.to_string_lossy())
        );
        if user.get(table).is_some() {
            let rename = if table == install::ANTIGRAVITY_PROJECT_GROUP {
                format!(
                    "Rename the user-level `{table}` group in {}. ",
                    global.display()
                )
            } else {
                String::new()
            };
            return Err(format!("Antigravity's user-level `{table}` hook group shadows the project group in {}. {rename}Run `{project}`.", file.display()).into());
        }
        let older = install::agy::older_destinations(&user, state, root, &settings)
            .map_err(|(group, event)| format!("Cannot verify the user-level Antigravity hook in {}, group `{group}`, event `{event}`. Reinstall the user hooks with a build that supports `langspan-project`, or remove the entry.", global.display()))?;
        for (group, dest) in older {
            let remedy = format!(
                "With a build that supports `langspan-project`, run `langspan install --hosts antigravity --state-dir {} --apply` and `{project}`.",
                install::quote(&dest.to_string_lossy())
            );
            if install::same_directory(&dest, state) {
                return Err(format!("Cannot start an Antigravity member. The older user-level `{group}` group sends duplicate events to this coordinator ({}). A single v0.53.0 install needs an upgrade. {remedy}", state.display()).into());
            }
            notices.push(format!("The older user-level `{group}` group also sends this member's events to the coordinator at {} until a release carries this fix. {remedy}", dest.display()));
        }
        return Ok(());
    }
    Err(format!(
        "Install and enable LangSpan's Antigravity hooks for this workspace and coordinator in {}.",
        file.display()
    )
    .into())
}

fn probe_version(program: &Path, cancel: Option<&std::sync::atomic::AtomicBool>) -> Option<String> {
    use crate::process::{
        bounded::{self, BoundedOutput},
        group::GroupCommand,
    };

    const OUTPUT_LIMIT: usize = 512;
    let command = GroupCommand::configured(program, |command| {
        command.arg("--version");
    });
    let deadline = Instant::now() + std::time::Duration::from_secs(15);
    let BoundedOutput::Exited {
        status,
        stdout,
        stderr,
    } = bounded::probe_cancellable(command, deadline, OUTPUT_LIMIT, OUTPUT_LIMIT, cancel).ok()?
    else {
        return None;
    };
    if !status.success() {
        return None;
    }
    [stdout, stderr].iter().find_map(|bytes| {
        let text = std::str::from_utf8(bytes).ok()?;
        let text = if bytes.len() == OUTPUT_LIMIT {
            text.get(..text.rfind(|c: char| c.is_ascii_whitespace())?)?
        } else {
            text
        };
        first_version(text).map(str::to_owned)
    })
}

fn first_version(text: &str) -> Option<&str> {
    text.split_ascii_whitespace().find(|word| is_version(word))
}

fn is_version(word: &str) -> bool {
    let valid_suffix = |suffix: &str| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    };
    let (version, build) = word
        .split_once('+')
        .map_or((word, None), |(v, b)| (v, Some(b)));
    let (core, pre) = version
        .split_once('-')
        .map_or((version, None), |(v, p)| (v, Some(p)));
    let mut parts = core.split('.');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    }) && parts.next().is_none()
        && pre.is_none_or(valid_suffix)
        && build.is_none_or(valid_suffix)
}

impl Host {
    pub(super) fn notices(
        &self,
        program: Option<&Path>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        home: Option<&Path>,
    ) -> Vec<String> {
        let mut notices: Vec<_> = self.version_notice(program, cancel).into_iter().collect();
        if self.id == CODEX_HOST {
            notices.extend(super::codex_sandbox::notice(home));
        }
        notices
    }

    fn version_notice(
        &self,
        program: Option<&Path>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Option<String> {
        let name = crate::hosts::display_name(self.id);
        match program.and_then(|path| probe_version(path, cancel)) {
            Some(version) if self.verified_versions.contains(&version.as_str()) => None,
            Some(version) => Some(format!("not verified with {name} {version}")),
            None => Some(format!("could not read the {name} version")),
        }
    }

    pub(super) fn program(
        &self,
        state: &Path,
        root: &Path,
        workspace: &str,
        env: &Env,
        notices: &mut Vec<String>,
    ) -> Result<Option<PathBuf>, crate::Error> {
        (self.preflight)(self.binary, state, root, workspace, env, notices)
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
        if member.lead {
            argv.extend(self.lead.argv.iter().map(OsString::from));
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
        HOSTS
            .iter()
            .filter(|host| get(host.id).is_ok())
            .map(|host| host.id)
            .collect::<Vec<_>>(),
        langspan_core::SWARM_HOSTS
    );
}

#[test]
fn swarm_hosts_come_from_the_host_table() {
    let ids: Vec<_> = HOSTS.iter().chain([&GROK]).map(|host| host.id).collect();
    for id in &ids {
        assert_eq!(ids.iter().filter(|other| *other == id).count(), 1, "{id}");
        assert!(crate::hosts::vendor::display_name(id).is_some(), "{id}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_version_words() {
        for word in [
            "0.174.0",
            "2.1.337",
            "1.2.3-beta.1",
            "1.2.3+abc",
            "1.2.3-rc.1+build-2",
            "01.2.3",
        ] {
            assert!(is_version(word), "{word:?}");
        }
        for word in [
            "1.2",
            "1.2.3.",
            "v1.2.3",
            "a.b.c",
            "",
            "1.2.3-",
            "1.2.3+",
            "1.2.3-+x",
            "1.2.3+x+y",
            "1.2.3-x_y",
        ] {
            assert!(!is_version(word), "{word:?}");
        }
        assert_eq!(first_version("codex-cli 0.174.0"), Some("0.174.0"));
        assert_eq!(first_version("2.1.337 (Claude Code)"), Some("2.1.337"));
    }

    fn pane_argv(host: &Host) -> Vec<OsString> {
        role_argv(host, false)
    }

    fn role_argv(host: &Host, lead: bool) -> Vec<OsString> {
        let member = SwarmReservation {
            name: "member".into(),
            host: host.id.into(),
            session_id: format!("{}abc", host.session_prefix),
            lead,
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
        let agy = HOSTS.iter().find(|host| host.binary == "agy").expect(
            "docs/evidence/swarm-host-agy/ records first-prompt timing with the prompt typed into the TUI. The -i flag comes from the plan.",
        );
        assert_eq!(agy.id, langspan_core::ANTIGRAVITY_HOST);
        assert_eq!(pane_argv(agy), ["program", "-i", FIRST_PROMPT]);
        for host in HOSTS {
            assert_eq!(
                matches!(host.joins, Joins::AtFirstPrompt { .. }),
                host.id == agy.id,
                "{} needs a named first-prompt capture",
                host.id
            );
        }
    }

    #[test]
    fn offered_agy_uses_the_fixed_first_prompt() {
        assert_eq!(
            pane_argv(get(langspan_core::ANTIGRAVITY_HOST).unwrap()),
            ["program", "-i", FIRST_PROMPT]
        );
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
    fn only_the_lead_gets_its_hosts_tool_restriction() {
        let denied = [
            "ListAgents",
            "SendMessage",
            "Task",
            "Agent",
            "Workflow",
            "ToolSearch",
            "WebSearch",
            "WebFetch",
            "RemoteTrigger",
            "ScheduleWakeup",
            "CronCreate",
            "CronDelete",
            "CronList",
            "PushNotification",
            "Monitor",
            "TaskStop",
            "EnterWorktree",
            "ExitWorktree",
            "DesignSync",
            "McpTaskCheck",
            "NotebookEdit",
            "Edit",
            "Write",
        ]
        .map(OsString::from);
        let claude = get(CLAUDE_CODE_HOST).unwrap();
        let mut expected = pane_argv(claude);
        expected
            .extend(["--tools", "Bash,Glob,Grep,Read", "--disallowedTools"].map(OsString::from));
        expected.extend(denied.iter().cloned());
        assert_eq!(role_argv(claude, true), expected);
        let prompted = Host {
            joins: Joins::AtFirstPrompt { flag: Some("-i") },
            ..CLAUDE
        };
        let mut tail = vec![OsString::from("--disallowedTools")];
        tail.extend(denied);
        for host in [claude, &prompted] {
            let argv = role_argv(host, true);
            assert!(argv.ends_with(&tail), "{argv:?}");
        }
        for id in [CODEX_HOST, langspan_core::ANTIGRAVITY_HOST] {
            let host = get(id).unwrap();
            assert_eq!(role_argv(host, true), pane_argv(host), "{id}");
            assert!(
                host.lead.notice.starts_with("LangSpan can't remove"),
                "{id}"
            );
        }
    }

    #[test]
    fn grok_starts_plain_grok_and_is_recorded_as_claude_code() {
        let grok = get("grok").unwrap();
        assert_eq!(
            (grok.binary, grok.records_as, grok.session_prefix),
            ("grok", CLAUDE_CODE_HOST, "claude-code.")
        );
        assert!(matches!(grok.joins, Joins::AtLaunch));
        assert_eq!(pane_argv(grok), ["program"]);
        assert_eq!(role_argv(grok, true), ["program"]);
        assert!(grok.lead.notice.starts_with("LangSpan can't remove"));
    }

    #[test]
    fn the_start_dialog_offers_grok_only_when_it_is_on_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ls-grok-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(offered(Some(dir.as_os_str())), langspan_core::SWARM_HOSTS);
        let grok = dir.join("grok");
        std::fs::write(&grok, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&grok, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut expected = langspan_core::SWARM_HOSTS.to_vec();
        expected.push("grok");
        assert_eq!(offered(Some(dir.as_os_str())), expected);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn grok_needs_its_native_hook_file_for_this_coordinator() {
        use crate::install::{Presence, UserRegistration, grok};
        let home = std::env::temp_dir().join(format!("ls-grok-hooks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let state = home.join("state");
        std::fs::create_dir_all(&state).unwrap();
        let fix = "langspan install --hosts claude-code --apply";
        let refused = grok_hooks(&state, Some(&home)).unwrap_err().to_string();
        assert!(
            refused.contains(fix) && refused.contains(".grok"),
            "{refused}"
        );
        let file = grok::hooks_path(&home.join(".grok"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let refused = grok_hooks(&state, Some(&home)).unwrap_err().to_string();
        assert!(
            refused.contains(fix) && refused.contains(&file.display().to_string()),
            "{refused}"
        );
        let registration = |state_dir: &Path| UserRegistration {
            executable: std::env::current_exe().unwrap(),
            state_dir: state_dir.to_owned(),
            share_prompt: true,
            presence: Presence::default(),
            outline_reads: false,
            usage: false,
        };
        let write = |state_dir: &Path| {
            let hooks = grok::plan(None, Some(&registration(state_dir))).unwrap();
            std::fs::write(&file, serde_json::to_vec(&hooks).unwrap()).unwrap();
        };
        write(&home.join("elsewhere"));
        assert!(grok_hooks(&state, Some(&home)).is_err());
        write(&state);
        grok_hooks(&state, Some(&home)).unwrap();
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn first_prompt_matches_the_owner_decision() {
        assert_eq!(
            FIRST_PROMPT.as_bytes(),
            b"You are in a LangSpan swarm. Wait for a message from the lead."
        );
    }
}
