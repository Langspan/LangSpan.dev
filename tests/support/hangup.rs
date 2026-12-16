use crate::support::{alive, stand_in, terminal, wait_for, wait_until};
use rustix::process::{Pid, Signal, kill_process};
use std::fs::File;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const EMPTY_FRAME: &[u8] = b"\x1b[39m\x1b[49m\x1b[59m\x1b[0m\x1b[?25l";

struct Run {
    master: Option<File>,
    slave: Option<OwnedFd>,
    child: Child,
    probe: Option<std::path::PathBuf>,
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(marker) = &self.probe
            && let Ok(text) = std::fs::read_to_string(marker)
            && let Ok(pid) = text.trim().parse::<i32>()
            && let Some(pid) = Pid::from_raw(pid)
        {
            let _ = kill_process(pid, Signal::KILL);
        }
        self.slave.take();
        self.master.take();
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

impl Run {
    fn master(&mut self) -> &mut File {
        self.master.as_mut().unwrap()
    }

    fn send(&mut self, bytes: &[u8]) {
        terminal::send(self.master(), bytes);
    }

    fn running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    fn frame(&mut self, marker: &[u8]) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut output = Vec::new();
        while !output.windows(marker.len()).any(|window| window == marker) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero() && terminal::readable(self.master(), left),
                "Live did not render {:?}",
                String::from_utf8_lossy(marker)
            );
            let chunk = terminal::read_chunk(self.master()).unwrap_or_default();
            assert!(
                !chunk.is_empty() && self.running(),
                "Live exited before the terminal closed"
            );
            output.extend(chunk);
        }
    }

    fn drain(&mut self) {
        while terminal::readable(self.master(), Duration::from_millis(50)) {
            if terminal::read_chunk(self.master()).is_none() {
                return;
            }
        }
    }

    fn exit(&mut self) -> ExitStatus {
        let limit = Duration::from_secs(5);
        let deadline = Instant::now() + limit;
        while self.running() {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "Live did not exit within {limit:?}");
            if terminal::readable(self.master(), left.min(Duration::from_millis(50)))
                && terminal::read_chunk(self.master()).is_none()
            {
                break;
            }
        }
        self.child.wait().unwrap()
    }
}

fn redraws(run: &mut Run) -> usize {
    let settle = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settle && terminal::readable(run.master(), Duration::from_millis(50)) {
        if terminal::read_chunk(run.master()).is_none() {
            break;
        }
    }
    let mut extra = Vec::new();
    let observe = Instant::now() + Duration::from_millis(600);
    loop {
        let left = observe.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        if terminal::readable(run.master(), left) {
            match terminal::read_chunk(run.master()) {
                Some(chunk) => extra.extend(chunk),
                None => break,
            }
        }
    }
    let mut redraws = Vec::new();
    let mut at = 0;
    while at < extra.len() {
        if extra[at..].starts_with(EMPTY_FRAME) {
            at += EMPTY_FRAME.len();
        } else {
            redraws.push(extra[at]);
            at += 1;
        }
    }
    redraws.len()
}

fn still(run: &mut Run) {
    run.frame(b"up to date");
    let redraws = redraws(run);
    assert!(
        redraws == 0,
        "LANGSPAN_NO_ANIMATION=1 must keep the terminal still (got {redraws} bytes of animation redraws); \
         disable shimmer, blink and motion when LANGSPAN_NO_ANIMATION is set"
    );
    run.send(b"?");
    run.frame(b"Swarm keys");
    run.drain();
    run.send(b"\x1b");
    run.frame(b"Start a swarm in tmux panes.");
    run.drain();
    run.send(b"q");
    let status = run.exit();
    assert!(
        status.success(),
        "Live exited with status {status} after input under LANGSPAN_NO_ANIMATION=1"
    );
}

fn animated(run: &mut Run) {
    run.frame(b"up to date");
    let redraws = redraws(run);
    assert!(
        redraws == 0,
        "an idle Live must hold still with animation on (got {redraws} bytes of redraws)"
    );
    run.send(b"?");
    let started = Instant::now();
    run.frame(b"Swarm keys");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "Live blocked input for {elapsed:.2?} during an active animation effect; \
         handle keys on the next tick without blocking on effects"
    );
    run.drain();
    run.send(b"\x1b");
    run.frame(b"Start a swarm in tmux panes.");
    run.drain();
    run.send(b"q");
    let status = run.exit();
    assert!(
        status.success(),
        "Live exited with status {status} after input during animation"
    );
}

fn picker(run: &mut Run, marker: &Path) {
    run.frame(b"\x1b[?1049h");
    run.send(b"n");
    run.frame(b"Lead:");
    wait_until(
        "fake host did not start its version probe",
        Duration::from_secs(5),
        || std::fs::read_to_string(marker).is_ok_and(|text| !text.trim().is_empty()),
    );
    let started = Instant::now();
    run.send(b"q");
    let status = wait_for("Live to quit the picker", Duration::from_secs(20), || {
        run.child.try_wait().unwrap().ok_or("running".to_owned())
    });
    let elapsed = started.elapsed();
    eprintln!("picker quit took {elapsed:.3?}");
    assert!(
        status.success() && elapsed < Duration::from_secs(3),
        "picker quit took {elapsed:.3?} (status {status})"
    );
    let pid: i32 = std::fs::read_to_string(marker)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let quit = Instant::now();
    wait_until(
        "version probe survived picker exit",
        Duration::from_secs(5),
        || !alive(pid),
    );
    let gone = quit.elapsed();
    eprintln!("probe {pid} gone {gone:.3?} after quit");
    assert!(
        gone < Duration::from_secs(2),
        "version probe survived picker exit"
    );
}

fn hangup(run: &mut Run, mode: &str) {
    run.frame(b"Resize");
    if mode == "partial-key" {
        run.send(&[0xC3]);
        let slave = run.slave.as_ref().unwrap();
        wait_until(
            "Live did not read the partial key",
            Duration::from_secs(5),
            || terminal::queued(slave) == 0,
        );
        terminal::resize(slave, 30, 100);
        kill_process(Pid::from_child(&run.child), Signal::WINCH).unwrap();
        run.frame(b"Progress");
        run.send(&[0xA9]);
    }
    assert!(run.running(), "Live exited before the terminal closed");
    run.master.take();
    let status = wait_for(
        "Live kept running after its terminal closed",
        Duration::from_secs(5),
        || run.child.try_wait().unwrap().ok_or("running".to_owned()),
    );
    assert!(
        status.success(),
        "Live exited with status {status} after its terminal closed"
    );
}

pub fn drive(mode: &str, mut command: Command, state: &Path) {
    let picker_mode = mode == "picker-quit";
    let still_mode = mode == "no-animation";
    let animated_mode = mode == "input-during-effect";
    let (rows, cols) = if picker_mode || still_mode || animated_mode || mode == "swarm" {
        (30, 100)
    } else {
        (4, 16)
    };
    let (master, slave) = terminal::pair(rows, cols);
    command
        .env("TERM", "xterm-256color")
        .env("PATH", "/usr/bin:/bin");
    if still_mode || animated_mode {
        command.env_remove("NO_COLOR").env("COLORTERM", "truecolor");
        if still_mode {
            command.env("LANGSPAN_NO_ANIMATION", "1");
        } else {
            command.env_remove("LANGSPAN_NO_ANIMATION");
        }
    }
    let mut probe = None;
    if picker_mode {
        let found = Command::new("/bin/sh")
            .args(["-c", "command -v tmux"])
            .output()
            .unwrap();
        assert!(
            found.status.success(),
            "The Live picker fixture requires tmux"
        );
        let tmux = std::fs::canonicalize(String::from_utf8(found.stdout).unwrap().trim()).unwrap();
        std::os::unix::fs::symlink(tmux, state.join("tmux")).unwrap();
        for host in ["claude", "codex"] {
            assert!(
                rustix::fs::access(state.join(host), rustix::fs::Access::EXEC_OK).is_ok(),
                "the test writes the pre-warmed fake {host}"
            );
        }
        let marker = state.join("probe-pid");
        command
            .env("PATH", format!("{}:/usr/bin:/bin", state.display()))
            .env("PROBE_PID", &marker);
        probe = Some(marker);
    }
    let mut launched = if still_mode || animated_mode {
        let mut outer = stand_in::session("session", &command, false);
        outer.stdout(Stdio::null());
        outer
    } else {
        command.stdout(slave.try_clone().unwrap());
        command
    };
    launched
        .stdin(slave.try_clone().unwrap())
        .stderr(slave.try_clone().unwrap());
    let child = launched.spawn().unwrap();
    drop(launched);
    let mut run = Run {
        master: Some(master),
        slave: Some(slave),
        child,
        probe: probe.clone(),
    };
    if let Some(marker) = &probe {
        picker(&mut run, marker);
    } else if still_mode {
        still(&mut run);
    } else if animated_mode {
        animated(&mut run);
    } else if mode == "swarm" {
        run.frame(b"claude-1");
        run.send(b"q");
        let status = wait_for("the swarm view to quit", Duration::from_secs(5), || {
            run.child.try_wait().unwrap().ok_or("running".to_owned())
        });
        assert!(status.success(), "swarm view exited with {status}");
    } else {
        hangup(&mut run, mode);
    }
}
