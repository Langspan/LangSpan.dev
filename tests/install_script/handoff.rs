use super::*;
use std::time::{Duration, Instant};

fn in_terminal(mode: &str, install: &Command, ran: &Path) -> (std::process::ExitStatus, String) {
    let script = repo("scripts/install.sh");
    let mut command = if mode == "direct" {
        let mut direct = Command::new("/bin/sh");
        direct.arg(&script);
        direct
    } else {
        let mut piped = Command::new("/bin/sh");
        piped
            .args(["-c", "cat \"$1\" | /bin/sh", "sh"])
            .arg(&script);
        piped
    };
    for (name, value) in install.get_envs() {
        command.env(name, value.unwrap());
    }
    command.env("CHECK_GUIDE_INPUT", "1");
    match mode {
        "opt-out" => {
            command.env("LANGSPAN_NO_SETUP", "1");
        }
        "ci" => {
            command.env("CI", "1");
        }
        _ => {}
    }
    let role = match mode {
        "background" => "session-background",
        "quiet" => "session-quiet",
        _ => "session",
    };
    let mut session = support::terminal::Session::lead_as(role, &command, true, 0, 0);
    if matches!(mode, "direct" | "pipe") {
        support::wait_for(
            "the unpacked program to start",
            support::DAEMON_START_HANG,
            || {
                let ended = session.child.child().try_wait().unwrap();
                assert!(ended.is_none(), "the installer ended without it: {ended:?}");
                ran.exists()
                    .then_some(())
                    .ok_or_else(|| "not started".into())
            },
        );
    }
    session.send(b"q\n");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            !left.is_zero() && support::terminal::readable(&session.master, left),
            "installer failed to finish in a terminal"
        );
        match support::terminal::read_chunk(&mut session.master) {
            Some(chunk) => session.out.extend(chunk),
            None => break,
        }
    }
    let status = session.child.child().wait().unwrap();
    (status, String::from_utf8_lossy(&session.out).into_owned())
}

#[test]
fn only_a_foreground_interactive_install_hands_the_terminal_to_setup() {
    for mode in ["direct", "pipe", "opt-out", "ci", "background", "quiet"] {
        let fixture = Fixture::new(&format!("handoff-{mode}"));
        let bin = fixture.base.join("home/.local/bin/langspan");
        fs::remove_file(&bin).unwrap();
        let path = format!("{}:/usr/bin:/bin", fixture.base.join("stubs").display());
        let install = fixture.command("Linux", "x86_64", &[], &path);
        let ran = fixture.base.join("home/ran");
        let (status, stdout) = in_terminal(mode, &install, &ran);
        assert!(status.success(), "{mode}: {status} {stdout}");
        assert!(bin.is_file(), "{mode}: installation did not finish");
        if matches!(mode, "direct" | "pipe") {
            assert_eq!(
                fs::read_to_string(ran).unwrap(),
                "setup\n",
                "{mode}: {stdout}"
            );
            assert!(stdout.contains("guide received q"), "{mode}: {stdout}");
        } else {
            assert!(!ran.exists(), "{mode}: {stdout}");
        }
    }
}
