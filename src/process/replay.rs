use super::bounded::{OwnedChild, poll_until};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::Stdio,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    time::{Duration, Instant},
};

const MAX_LINE_BYTES: u64 = 1 << 20;

pub(crate) fn read_line(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    if input
        .by_ref()
        .take(MAX_LINE_BYTES + 1)
        .read_line(&mut line)?
        == 0
    {
        return Ok(None);
    }
    if line.len() as u64 > MAX_LINE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "a line is longer than {MAX_LINE_BYTES} bytes; send one JSON object on each line"
            ),
        ));
    }
    Ok(Some(line))
}

pub(crate) struct ReplayAdapter {
    lines: Option<Sender<(String, bool)>>,
    answers: Receiver<Result<String, crate::Error>>,
    process: OwnedChild,
    timeout: Duration,
}

impl ReplayAdapter {
    pub(crate) fn start(
        program: &str,
        args: &[String],
        timeout: Duration,
    ) -> Result<Self, crate::Error> {
        let mut process = OwnedChild::start(program, |command| {
            command
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
        })
        .map_err(|error| format!("could not start the adapter {program:?}: {error}"))?;
        let Some((mut stdin, stdout)) = process.take_pipes() else {
            return Err("the adapter started without its pipes".into());
        };
        let mut stdout = BufReader::new(stdout);
        let (lines, sent) = channel::<(String, bool)>();
        let (answered, answers) = channel();
        std::thread::Builder::new().spawn(move || {
            for (line, expects_reply) in sent {
                let answer = match writeln!(stdin, "{line}").and_then(|()| stdin.flush()) {
                    Err(error) => {
                        Err(format!("the adapter ended before it read a line: {error}").into())
                    }
                    Ok(()) if !expects_reply => Ok(String::new()),
                    Ok(()) => read_line(&mut stdout)
                        .map_err(crate::Error::from)
                        .and_then(|line| {
                            line.ok_or_else(|| "the adapter ended before it answered".into())
                        }),
                };
                if answered.send(answer).is_err() {
                    return;
                }
            }
        })?;
        Ok(Self {
            lines: Some(lines),
            answers,
            process,
            timeout,
        })
    }

    pub(crate) fn send(
        &mut self,
        line: String,
        expects_reply: bool,
    ) -> Result<String, crate::Error> {
        self.lines
            .as_ref()
            .ok_or("the adapter was closed")?
            .send((line, expects_reply))
            .map_err(|_| "the adapter's thread ended")?;
        match self.answers.recv_timeout(self.timeout) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Disconnected) => Err("the adapter's thread ended".into()),
            Err(RecvTimeoutError::Timeout) => {
                self.cancel();
                Err(format!(
                    "the adapter did not answer within {} ms",
                    self.timeout.as_millis()
                )
                .into())
            }
        }
    }

    pub(crate) fn cancel(&mut self) {
        self.lines = None;
        self.process.cancel();
    }

    pub(crate) fn stop_and_reap(mut self) -> Result<(), crate::Error> {
        self.lines = None;
        poll_until(
            Instant::now() + self.timeout,
            Duration::from_millis(5),
            || Ok(self.process.has_exited()?.then_some(())),
        )?
        .ok_or("the adapter did not exit after its input ended")?;
        let status = self.process.stop_and_reap()?;
        if !status.success() {
            return Err(format!("the adapter exited with {status} after its input ended").into());
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[test]
fn replay_panic() {
    use rustix::process::{Pid, test_kill_process};
    let bound = Duration::from_secs(5);
    let args = [
        "-c".into(),
        "read -r request; sleep 30 & echo \"$$ $!\"; wait".into(),
    ];
    let panic = std::panic::catch_unwind(|| {
        let mut adapter = ReplayAdapter::start("/bin/sh", &args, bound).unwrap();
        let reply = adapter.send("request".into(), true).unwrap();
        let (child, helper) = reply.trim().split_once(' ').unwrap();
        let pid = |text: &str| Pid::from_raw(text.parse().unwrap()).unwrap();
        let (child, helper) = (pid(child), pid(helper));
        assert!(test_kill_process(child).is_ok() && test_kill_process(helper).is_ok());
        std::panic::panic_any((child, helper, Instant::now() + bound));
    })
    .unwrap_err();
    let (child, helper, deadline) = *panic.downcast::<(Pid, Pid, Instant)>().unwrap();
    assert_eq!(test_kill_process(child), Err(rustix::io::Errno::SRCH));
    assert_eq!(
        poll_until(deadline, Duration::from_millis(10), || {
            Ok((test_kill_process(helper) == Err(rustix::io::Errno::SRCH)).then_some(()))
        })
        .unwrap(),
        Some(())
    );
    assert!(Instant::now() < deadline);
}
