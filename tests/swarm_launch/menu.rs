use super::{Command, Fixture, Outcome, Process, SwarmReservation, require_tmux, support};
use rustix::process::{Pid, Signal, kill_process};
use rustix::termios::tcgetattr;
use std::time::Duration;
use support::terminal;

#[test]
fn external_signals_restore_the_swarm_return_menu_terminal() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    let registered = fixture.call(
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: fixture.workspace(),
            root: fixture.root().to_str().unwrap().into(),
        },
    );
    assert!(
        matches!(registered, Outcome::Workspace { .. }),
        "{registered:?}"
    );
    let reserved = fixture.call(
        "reserve",
        Command::SwarmStart {
            swarm_id: "menu-test".into(),
            workspace_id: fixture.workspace(),
            members: vec![SwarmReservation {
                name: "lead".into(),
                host: "claude-code".into(),
                session_id: "claude-code.menu-test".into(),
                lead: true,
            }],
        },
    );
    assert!(matches!(reserved, Outcome::Swarm { .. }), "{reserved:?}");
    let mut bare = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut bare, &fixture.home())
        .current_dir(fixture.root())
        .env("LANGSPAN_STATE_DIR", fixture.state())
        .env("TERM", "xterm-256color");
    let row = "Return to swarm menu-test";
    for signal in [Signal::TERM, Signal::HUP, Signal::INT] {
        let (master, slave) = terminal::pair(30, 100);
        let settings = || {
            if cfg!(target_os = "macos") {
                terminal::readable(&slave, Duration::ZERO);
            }
            format!("{:?}", tcgetattr(&slave).unwrap())
        };
        let before = settings();
        bare.stdin(slave.try_clone().unwrap())
            .stdout(slave.try_clone().unwrap())
            .stderr(slave.try_clone().unwrap());
        let mut session = terminal::Session {
            master,
            child: support::Owned::spawn(&mut bare),
            out: Vec::new(),
        };
        let mut answered = 0;
        support::wait_until(row, Duration::from_secs(10), || {
            session.pump(Duration::from_millis(50));
            while let Some(at) = session.out[answered..]
                .windows(4)
                .position(|w| w == b"\x1b[6n")
            {
                answered += at + 4;
                session.send(b"\x1b[1;1R");
            }
            session.flat().contains(row)
        });
        let start = session.out.len();
        kill_process(Pid::from_child(session.child.child()), signal).unwrap();
        support::wait_until(
            &format!("return menu exit on {signal:?}"),
            Duration::from_secs(5),
            || session.exited(),
        );
        session.pump(Duration::from_millis(100));
        assert!(session.child.child().wait().unwrap().success());
        assert!(session.out[start..].windows(6).any(|w| w == b"\x1b[?25h"));
        assert_eq!(settings(), before);
    }
}
