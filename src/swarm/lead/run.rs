use super::harness::{Harness, Resume, clean_env};
use super::stream::{LeadEvent, Parser};
use crate::process::group::{GroupCommand, ProcessGroup};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdout, Stdio},
    thread::JoinHandle,
};

const STDERR_KEPT: usize = 2048;

pub(crate) struct Turn<'a> {
    pub(crate) harness: Harness,
    pub(crate) program: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) prompt: &'a str,
    pub(crate) resume: Option<&'a Resume>,
}

pub(crate) struct Running {
    harness: Harness,
    child: Child,
    group: ProcessGroup,
    stdout: Option<BufReader<ChildStdout>>,
    stderr: Option<JoinHandle<Vec<u8>>>,
    parser: Parser,
    pending: VecDeque<LeadEvent>,
}

pub(crate) fn start(turn: &Turn<'_>) -> Result<Running, crate::Error> {
    let harness = turn.harness;
    let command = GroupCommand::configured(turn.program, |command| {
        command
            .args(harness.args(turn.prompt, turn.resume))
            .current_dir(turn.root)
            .stdin(if harness.prompt_on_stdin() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        clean_env(command);
    });
    let (mut child, group) = command
        .spawn()
        .map_err(|error| format!("{} couldn't start: {error}", harness.display_name()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let prompt = turn.prompt.to_owned();
        std::thread::spawn(move || {
            let _closed_early_shows_in_the_exit = stdin.write_all(prompt.as_bytes());
        });
    }
    let stderr = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(read) = stderr.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                kept.extend_from_slice(&chunk[..read]);
                if kept.len() > STDERR_KEPT {
                    kept.drain(..kept.len() - STDERR_KEPT);
                }
            }
            kept
        })
    });
    Ok(Running {
        harness,
        stdout: child.stdout.take().map(BufReader::new),
        child,
        group,
        stderr,
        parser: Parser::new(harness),
        pending: VecDeque::new(),
    })
}

impl Running {
    pub(crate) fn group(&self) -> ProcessGroup {
        self.group.clone()
    }

    pub(crate) fn session(&self) -> Option<&str> {
        self.parser.session()
    }

    fn end(&mut self) {
        let status = self.child.wait();
        let stderr = self
            .stderr
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        if self.parser.finished() {
            return;
        }
        let status = match status {
            Ok(status) => status.to_string(),
            Err(error) => error.to_string(),
        };
        let said = String::from_utf8_lossy(&stderr);
        let said = said.trim();
        let mut message = format!(
            "{} stopped before it finished the turn ({status})",
            self.harness.display_name()
        );
        if !said.is_empty() {
            message.push_str(": ");
            message.push_str(said);
        }
        self.pending.push_back(LeadEvent::Error(message));
    }
}

impl Iterator for Running {
    type Item = LeadEvent;

    fn next(&mut self) -> Option<LeadEvent> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(event);
            }
            let stdout = self.stdout.as_mut()?;
            let mut line = Vec::new();
            match stdout.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => {
                    self.stdout = None;
                    self.end();
                }
                Ok(_) => {
                    let line = String::from_utf8_lossy(&line);
                    self.pending.extend(self.parser.line(&line));
                }
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.stdout.is_some() {
            let _ = self.group.kill();
            let _ = self.child.wait();
        }
    }
}
