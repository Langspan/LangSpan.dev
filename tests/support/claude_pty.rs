use crate::support::terminal::{self, Session};
use rustix::event::{PollFd, PollFlags, Timespec};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

pub struct Typed<'a> {
    pub prompt: &'a str,
    pub pause: Duration,
    pub bound: Duration,
}

fn idle(session: &mut Session, period: Duration) {
    let end = Instant::now() + period;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        if terminal::readable(&session.master, left) {
            terminal::read_chunk(&mut session.master);
        }
    }
}

fn squeezed(text: &str) -> String {
    text.replace(' ', "")
}

fn after(text: &str, chars: usize) -> String {
    text.chars().skip(chars).collect()
}

fn end(mut session: Session) {
    for _ in 0..100 {
        if terminal::readable(&session.master, Duration::from_millis(100)) {
            terminal::read_chunk(&mut session.master);
        }
        if session.exited() {
            return;
        }
    }
    session.child.stop();
}

fn argument(mut session: Session, marker: &str) -> String {
    let start = Instant::now();
    let mut trusted = false;
    while start.elapsed() < Duration::from_secs(60) {
        if terminal::readable(&session.master, Duration::from_secs(1)) {
            match terminal::read_chunk(&mut session.master) {
                Some(chunk) => session.out.extend(chunk),
                None => break,
            }
        }
        let flat = session.flat();
        if flat.contains(marker) {
            break;
        }
        if !trusted && flat.contains("Enter") && squeezed(&flat).contains("trustthisfolder") {
            idle(&mut session, Duration::from_secs(1));
            session.send(b"\x1b[B");
            idle(&mut session, Duration::from_millis(500));
            session.send(b"\r");
            trusted = true;
        }
    }
    idle(&mut session, Duration::from_secs(4));
    session.send(b"/exit");
    idle(&mut session, Duration::from_secs(1));
    session.send(b"\r");
    let text = session.flat();
    end(session);
    text
}

fn typed_turn(
    mut session: Session,
    marker: &str,
    prompt: &str,
    pause: Duration,
    bound: Duration,
) -> String {
    session.pump(Duration::from_secs(6));
    if squeezed(&session.flat()).contains("trustthisfolder") {
        session.send(b"\x1b[B");
        idle(&mut session, Duration::from_millis(500));
        session.send(b"\r");
        session.pump(Duration::from_secs(5));
    }
    for c in prompt.chars() {
        session.send(c.to_string().as_bytes());
        session.pump(pause);
    }
    session.pump(Duration::from_secs(2));
    let sent = session.flat().chars().count();
    session.send(b"\r");
    let start = Instant::now();
    while start.elapsed() < bound {
        session.pump(Duration::from_secs(1));
        if squeezed(&after(&session.flat(), sent)).contains(marker) {
            break;
        }
    }
    idle(&mut session, Duration::from_secs(3));
    session.send(b"/exit\r");
    session.pump(Duration::from_secs(3));
    let text = after(&session.flat(), sent);
    session.child.stop();
    text
}

fn relay(session: &mut Session, tty: &mut File, period: Duration, done: impl Fn(&str) -> bool) {
    let end = Instant::now() + period;
    while Instant::now() < end && !done(&session.flat()) {
        let timeout = Timespec::try_from(Duration::from_millis(500)).unwrap();
        let mut fds = [
            PollFd::new(&session.master, PollFlags::IN),
            PollFd::new(&*tty, PollFlags::IN),
        ];
        if rustix::event::poll(&mut fds, Some(&timeout)).is_err() {
            continue;
        }
        let (from_session, from_tty) = (!fds[0].revents().is_empty(), !fds[1].revents().is_empty());
        if from_session {
            let Some(chunk) = terminal::read_chunk(&mut session.master) else {
                return;
            };
            tty.write_all(&chunk).unwrap();
            session.out.extend(chunk);
        }
        if from_tty {
            let mut keys = [0u8; 1024];
            let read = tty.read(&mut keys).unwrap();
            session.send(&keys[..read]);
        }
    }
}

fn relayed(mut session: Session, mut tty: File, marker: &str, ready: &Path) -> String {
    tty.write_all(
        b"\r\n[pty_claude_push] Answer Claude Code's prompts below; the test continues by itself after.\r\n",
    )
    .unwrap();
    // INVARIANT: nextest gives this live test 480 s
    relay(&mut session, &mut tty, Duration::from_secs(300), |flat| {
        squeezed(flat).contains("READYTOWAIT")
    });
    tty.write_all(b"\r\n[pty_claude_push] Session ready; waiting for the pushed message.\r\n")
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    std::fs::write(ready, now.as_secs_f64().to_string()).unwrap();
    let seen = session.flat().chars().count();
    let end = Instant::now() + Duration::from_secs(180);
    while Instant::now() < end && !after(&session.flat(), seen).contains(marker) {
        if !session.pump(Duration::from_millis(500)) {
            break;
        }
    }
    idle(&mut session, Duration::from_secs(2));
    session.send(b"/exit");
    idle(&mut session, Duration::from_secs(1));
    session.send(b"\r");
    let text = session.flat();
    for _ in 0..100 {
        if session.exited() {
            return text;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    session.child.stop();
    text
}

pub fn drive(
    mut claude: Command,
    dir: &Path,
    marker: &str,
    typed: Option<Typed>,
    ready: Option<&Path>,
) -> String {
    claude.current_dir(dir).env_remove("CLAUDE_CODE_ENTRYPOINT");
    let tty = ready.map(|_| {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .expect(
                "pty_claude_push: no terminal; a person must answer Claude Code's startup prompts",
            )
    });
    let session = Session::lead(&claude, 0, 0);
    match (typed, ready, tty) {
        (Some(turn), _, _) => typed_turn(session, marker, turn.prompt, turn.pause, turn.bound),
        (None, Some(ready), Some(tty)) => relayed(session, tty, marker, ready),
        _ => argument(session, marker),
    }
}
