use super::*;
use langspan_core::{SwarmTarget, SwarmTerminal};

pub(crate) enum Visit {
    Here,
    Destination(String),
    Gone,
}

impl Tmux {
    pub(crate) fn opened(
        &self,
        swarm_id: &str,
        control: &CreatedPane,
    ) -> Result<SwarmTerminal, TmuxError> {
        let path = self.output("display-message", self.timeout, COMPLETE, |command| {
            command.args([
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
                "list-panes",
                "-t",
                &window,
                "-F",
                "#{socket_path}\t#{pane_id}\t#{@langspan-swarm}",
            ]);
        })?;
        let tagged = output.lines().find_map(|line| {
            let (path, row) = line.split_once('\t')?;
            let (pane, tag) = row.split_once('\t')?;
            (path == terminal.socket_path && tag == swarm_id).then_some(pane)
        });
        let local_tag = tagged
            .map(|pane| self.pane_swarm_tag(pane))
            .transpose()?
            .flatten();
        if local_tag.as_deref() != Some(swarm_id) {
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
