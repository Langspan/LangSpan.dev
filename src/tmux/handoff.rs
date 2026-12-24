use super::*;
use langspan_core::{SwarmTarget, SwarmTerminal};

pub(crate) enum Visit {
    Here,
    Destination(String),
    Gone,
}

/// Without a UTF-8 locale tmux writes `_` for a tab and for each byte of a
/// letter with an accent, unless it is told that its reader takes UTF-8.
const UTF8: &str = "-u";

impl Tmux {
    fn any_locally_tagged(
        &self,
        window: &str,
        panes: &[&str],
        swarm_id: &str,
    ) -> Result<bool, TmuxError> {
        for pane in panes {
            match self.pane_swarm_tag(pane) {
                Ok(tag) if tag.as_deref() == Some(swarm_id) => return Ok(true),
                Ok(_) => {}
                Err(error) => {
                    let closed_since_listing = self
                        .run(
                            "list-panes",
                            &["list-panes", "-t", window, "-F", "#{pane_id}"],
                        )
                        .is_ok_and(|live| !live.lines().any(|live_pane| live_pane == *pane));
                    if !closed_since_listing {
                        return Err(error);
                    }
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn opened(
        &self,
        swarm_id: &str,
        control: &CreatedPane,
    ) -> Result<SwarmTerminal, TmuxError> {
        let path = self.output("display-message", self.timeout, COMPLETE, |command| {
            command.args([
                UTF8,
                "display-message",
                "-p",
                "-t",
                &control.pane_id,
                "#{socket_path}",
            ]);
        })?;
        let target = match &self.target {
            Target::Private { socket_name } => SwarmTarget::Private {
                socket: socket_name.clone(),
                session: session_name(swarm_id),
            },
            Target::Enclosing { session_id } => SwarmTarget::Enclosing {
                session_id: session_id.clone(),
            },
        };
        Ok(SwarmTerminal {
            target,
            socket_path: path.strip_suffix('\n').unwrap_or(&path).into(),
            control_pane: control.pane_id.clone(),
            window_id: control.window_id.clone(),
        })
    }

    pub(crate) fn recorded(terminal: &SwarmTerminal, env: &TmuxEnv) -> Self {
        let mut tmux = Self::private_with_env("", env.clone());
        match &terminal.target {
            SwarmTarget::Private { socket, .. } => {
                tmux.target = Target::Private {
                    socket_name: socket.clone(),
                };
                tmux.env.tmux_tmpdir = Path::new(&terminal.socket_path)
                    .parent()
                    .and_then(Path::parent)
                    .map(Path::to_owned);
            }
            SwarmTarget::Enclosing { session_id } => {
                tmux.target = Target::Enclosing {
                    session_id: session_id.clone(),
                };
                tmux.env.tmux = Some(format!("{},0,0", terminal.socket_path).into());
            }
        }
        tmux
    }

    pub(crate) fn present(&self, terminal: &SwarmTerminal) -> Result<bool, TmuxError> {
        let target = match &terminal.target {
            SwarmTarget::Private { session, .. } => format!("={session}"),
            SwarmTarget::Enclosing { session_id } => session_id.clone(),
        };
        let result = tmux_output(
            &self.program,
            "has-session",
            self.timeout,
            COMPLETE,
            |cmd| {
                apply_common_env(cmd, &self.env);
                cmd.env_remove("TMUX").env_remove("TMUX_PANE").args([
                    "-S",
                    &terminal.socket_path,
                    "has-session",
                    "-t",
                    &target,
                ]);
            },
        );
        match result {
            Ok(output) if output.is_empty() => Ok(true),
            Ok(output) => Err(TmuxError::InvalidOutput {
                command: "has-session".into(),
                output,
            }),
            Err(TmuxError::CommandFailed {
                code: Some(1),
                stderr,
                ..
            }) if stderr == format!("no server running on {}", terminal.socket_path)
                || stderr
                    == format!(
                        "error connecting to {} (No such file or directory)",
                        terminal.socket_path
                    )
                || stderr == format!("can't find session: {target}")
                || target
                    .strip_prefix('=')
                    .is_some_and(|name| stderr == format!("can't find session: {name}")) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn visit(
        &self,
        terminal: &SwarmTerminal,
        swarm_id: &str,
        caller: &TmuxEnv,
    ) -> Result<Visit, TmuxError> {
        if !self.present(terminal)? {
            return Ok(Visit::Gone);
        }
        let session = match &terminal.target {
            SwarmTarget::Private { session, .. } => format!("={session}"),
            SwarmTarget::Enclosing { session_id } => session_id.clone(),
        };
        let window = format!("{session}:{}", terminal.window_id);
        let output = self.output("list-panes", self.timeout, COMPLETE, |command| {
            command.args([
                UTF8,
                "list-panes",
                "-t",
                &window,
                "-F",
                "#{socket_path}\t#{pane_id}\t#{@langspan-swarm}",
            ]);
        })?;
        let mut inherited_matches: Vec<&str> = output
            .lines()
            .filter_map(|line| {
                let (path, row) = line.split_once('\t')?;
                let (pane, tag) = row.split_once('\t')?;
                (path == terminal.socket_path && tag == swarm_id).then_some(pane)
            })
            .collect();
        inherited_matches.sort_by_key(|pane| *pane != terminal.control_pane);
        if !self.any_locally_tagged(&window, &inherited_matches, swarm_id)? {
            return Err(TmuxError::InvalidArgument(
                "Cannot confirm the recorded swarm window.".into(),
            ));
        }
        if let SwarmTarget::Enclosing { session_id } = &terminal.target {
            let current = caller
                .tmux
                .as_deref()
                .and_then(OsStr::to_str)
                .and_then(|value| value.rsplitn(3, ',').nth(2));
            if current != Some(&terminal.socket_path) {
                let command = format!(
                    "tmux -S {} attach -t '{}'",
                    crate::hosts::vendor::quote(&terminal.socket_path),
                    session_id
                );
                return Ok(Visit::Destination(format!(
                    "Swarm {swarm_id} is on {}. From outside tmux, run {command}.",
                    terminal.socket_path
                )));
            }
            self.select_window(&window)?;
            if caller
                .tmux
                .as_deref()
                .and_then(OsStr::to_str)
                .and_then(|v| v.rsplit(',').next())
                != session_id.strip_prefix('$')
            {
                self.run("switch-client", &["switch-client", "-t", session_id])?;
            }
            return Ok(Visit::Here);
        }
        let error = terminal::replace(&self.program, |command| {
            self.configure_target(command);
            command.args(["attach-session", "-t", &session]);
        });
        Err(TmuxError::Io {
            command: "attach-session".into(),
            message: error.to_string(),
        })
    }
}

#[cfg(test)]
#[path = "../../tests/properties/terminal/panes.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    const SWARM: &str = "s13150000";

    struct Server {
        root: PathBuf,
        env: TmuxEnv,
        socket: String,
    }

    impl Server {
        fn raw(&self, args: &[&str]) -> String {
            let output = Command::new("tmux")
                .args(["-L", &self.socket])
                .args(args)
                .env_remove("TMUX")
                .env_remove("TMUX_PANE")
                .env("TMUX_TMPDIR", self.env.tmux_tmpdir.as_ref().unwrap())
                .env("HOME", self.env.home.as_ref().unwrap())
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(output.status.success(), "tmux {args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = Command::new("tmux")
                .args(["-L", &self.socket, "kill-server"])
                .env_remove("TMUX")
                .env("TMUX_TMPDIR", self.env.tmux_tmpdir.as_ref().unwrap())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn tmux_available() -> bool {
        let found = Command::new("tmux")
            .arg("-V")
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| parse_version(&String::from_utf8_lossy(&out.stdout)).ok())
            .is_some_and(|version| version.is_supported());
        if !found && std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_some_and(|v| v == "1") {
            panic!("LANGSPAN_REQUIRE_TOOLS=1 needs tmux 3.2 or later to run this test");
        }
        found
    }

    fn swarm_window_under_global_tag(label: &str) -> Option<(Server, Tmux, CreatedPane)> {
        if !tmux_available() {
            eprintln!("skipped: tmux 3.2 or later is not available on this machine");
            return None;
        }
        let name = format!("ls1315{label}-{}", std::process::id());
        let root = std::env::temp_dir().join(&name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("t")).unwrap();
        std::fs::create_dir_all(root.join("h")).unwrap();
        let env = TmuxEnv {
            tmux: None,
            tmux_pane: None,
            tmux_tmpdir: Some(root.join("t")),
            home: Some(root.join("h")),
            path: std::env::var_os("PATH"),
            #[cfg(debug_assertions)]
            call_timeout: None,
        };
        let server = Server {
            root: root.clone(),
            env: env.clone(),
            socket: name,
        };

        server.raw(&["-f", "/dev/null", "new-session", "-d", "-s", "decoy"]);
        server.raw(&["set-option", "-g", SWARM_PANE_OPTION, SWARM]);

        let tmux = Tmux::private_with_env(server.socket.clone(), env.clone());
        let spec = PaneSpec {
            cwd: root.clone(),
            title: "control".into(),
            argv: vec![OsString::from("sleep"), OsString::from("30")],
            env: Vec::new(),
        };
        let control = tmux
            .open_swarm_window(SWARM, &root, (80, 24), &spec)
            .unwrap();
        Some((server, tmux, control))
    }

    #[test]
    fn a_candidate_pane_closed_since_listing_is_skipped() {
        let Some((server, tmux, control)) = swarm_window_under_global_tag("c") else {
            return;
        };
        let window = control.window_id.as_str();
        let closed = server.raw(&[
            "split-window",
            "-d",
            "-t",
            &control.pane_id,
            "-P",
            "-F",
            "#{pane_id}",
            "--",
            "sleep",
            "30",
        ]);
        server.raw(&["kill-pane", "-t", &closed]);
        assert!(tmux.pane_swarm_tag(&closed).is_err());

        let found = tmux.any_locally_tagged(window, &[&closed, &control.pane_id], SWARM);
        assert!(
            matches!(found, Ok(true)),
            "a closed candidate must not abort the search: {found:?}"
        );
        let found = tmux.any_locally_tagged(window, &[&closed], SWARM);
        assert!(matches!(found, Ok(false)), "{found:?}");
        let found = tmux.any_locally_tagged("@9999", &[&closed], SWARM);
        assert!(
            found.is_err(),
            "an error that is not a closed pane must propagate: {found:?}"
        );
    }

    #[test]
    fn visit_skips_an_inherited_tag_on_an_earlier_pane() {
        let Some((server, tmux, control)) = swarm_window_under_global_tag("v") else {
            return;
        };
        let forged = server.raw(&[
            "split-window",
            "-b",
            "-d",
            "-t",
            &control.pane_id,
            "-P",
            "-F",
            "#{pane_id}",
            "--",
            "sleep",
            "30",
        ]);
        let first = server.raw(&["list-panes", "-t", &control.window_id, "-F", "#{pane_id}"]);
        assert_eq!(first.lines().next(), Some(forged.as_str()));
        assert_eq!(tmux.pane_swarm_tag(&forged).unwrap(), None);

        let session_id = server.raw(&[
            "display-message",
            "-p",
            "-t",
            &control.pane_id,
            "#{session_id}",
        ]);
        let socket_path = server.raw(&[
            "display-message",
            "-p",
            "-t",
            &control.pane_id,
            "#{socket_path}",
        ]);
        let mut terminal = SwarmTerminal {
            target: SwarmTarget::Enclosing { session_id },
            socket_path,
            control_pane: control.pane_id.clone(),
            window_id: control.window_id.clone(),
        };
        let env = server.env.clone();
        let caller_outside_server_never_attaches = TmuxEnv {
            tmux: None,
            ..env.clone()
        };
        let caller = caller_outside_server_never_attaches;
        let visit = Tmux::recorded(&terminal, &env).visit(&terminal, SWARM, &caller);
        assert!(
            matches!(visit, Ok(Visit::Destination(_))),
            "return refused the real swarm window: {:?}",
            visit.err()
        );

        terminal.control_pane = "%999".into();
        let visit = Tmux::recorded(&terminal, &env).visit(&terminal, SWARM, &caller);
        assert!(
            matches!(visit, Ok(Visit::Destination(_))),
            "with no recorded control pane, return must still walk past the forged pane: {:?}",
            visit.err()
        );
    }
}
