use super::*;

const LIMIT: Duration = Duration::from_secs(20);
const BINARY: &str = env!("CARGO_BIN_EXE_langspan");

fn standins(f: &Fixture) {
    support::fake_services(&f.base.join("bin"));
    fs::create_dir(f.home().join(".claude")).unwrap();
    fs::write(f.home().join(".claude.json"), "{}").unwrap();
    fs::create_dir(f.home().join(".grok")).unwrap();
    for (host, version) in [("claude", "2.1.337 (Claude Code)"), ("grok", "grok 1.0")] {
        support::write_executable(
            f.base.join("bin").join(host),
            format!(
                r#"#!/bin/sh
if [ "$1" = --version ]; then echo '{version}'; exit; fi
id=12345678-abcd-4000-8123-000000000001
while [ "$#" -gt 0 ]; do
    if [ "$1" = --session-id ]; then id=$2; shift; fi
    shift
done
sed "s/@SESSION@/$id/" "{base}/session-start.json" | sh -c "$(cat "{base}/{host}-start.cmd")"
while read -r request; do
    case "$request" in
        goal)
            "{BINARY}" brief "claude-code.$id" --request-id read-goal > "{base}/goal.tmp" &&
                mv "{base}/goal.tmp" "{base}/goal";;
        hold|contend|retry)
            "{BINARY}" admit "claude-code.$id" README.md --ttl-ms 60000 --request-id "$request" > "{base}/$request.tmp"
            echo "$?" >> "{base}/$request.tmp"
            mv "{base}/$request.tmp" "{base}/$request";;
    esac
done
"#,
                base = f.base.display()
            ),
        );
    }
}

fn client(f: &Fixture, step: &str, args: &[&str]) -> String {
    let mut command = std::process::Command::new(f.base.join("tools/tmux"));
    command
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["-L", &f.socket()])
        .args(args)
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env("TMUX_TMPDIR", f.base.join("t"))
        .env("HOME", f.home());
    let output = support::run_step(step, LIMIT, command);
    assert!(output.status.success(), "{step}: {output:?}");
    String::from_utf8(output.stdout).unwrap_or_else(|error| panic!("{step}: {error}"))
}

#[test]
fn inline_swarm_prevents_a_conflict_and_explains_it() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::with_state("home/.local/state/langspan");
    standins(&f);
    let driver = f.base.join("drive");
    support::write_executable(
        &driver,
        format!(
            r#"#!/bin/sh
before=$(stty -g) || exit 1
env -i HOME="{base}/home" PATH="{base}/bin:/usr/bin:/bin" TMUX_TMPDIR="{base}/t" TERM=xterm-256color LANGSPAN_AUTOSTART=off "{BINARY}" --home "{base}/home"
rc=$?
after=$(stty -g) || exit 1
echo "TUI exited $rc"
[ "$before" = "$after" ] && echo "Terminal modes restored"
read -r line
"#,
            base = f.base.display()
        ),
    );
    let recorder = f.base.join("recorder");
    let sock = recorder.to_str().unwrap();
    client(
        &f,
        "new-session",
        &[
            "-S",
            sock,
            "new-session",
            "-d",
            "-x",
            "180",
            "-y",
            "44",
            "-c",
            f.root().to_str().unwrap(),
            driver.to_str().unwrap(),
        ],
    );
    let screen = |needles: &[&str]| {
        support::wait_for(&needles.join(", "), LIMIT, || {
            let shown = client(
                &f,
                "capture-pane",
                &["-S", sock, "capture-pane", "-p", "-J", "-S", "-100"],
            );
            if needles.iter().all(|needle| shown.contains(needle)) {
                Ok(())
            } else {
                Err(shown)
            }
        })
    };
    let send = |keys: &[&str]| {
        let step = format!("send-keys {}", keys.join(" "));
        let mut args = vec!["-S", sock, "send-keys"];
        args.extend_from_slice(keys);
        client(&f, &step, &args);
    };

    screen(&["1. Yes, connect them"]);
    send(&["1"]);
    screen(&["Connected Claude Code and Grok Build"]);
    for (path, host) in [
        (".claude/settings.json", "claude"),
        (".grok/hooks/langspan.json", "grok"),
    ] {
        let settings: Value =
            serde_json::from_slice(&fs::read(f.home().join(path)).unwrap()).unwrap();
        let hook = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        fs::write(f.base.join(format!("{host}-start.cmd")), hook).unwrap();
    }
    send(&["/swarm add dark mode", "Enter"]);
    screen(&["Swarm started", "⎿  add dark mode"]);
    let swarm = support::wait_for("both launched members to join", LIMIT, || {
        let live = f.live();
        live.as_ref()
            .filter(|s| {
                s.members.len() == 2
                    && s.members
                        .iter()
                        .all(|m| m.state == SwarmMemberState::Joined)
            })
            .cloned()
            .ok_or_else(|| format!("{live:?}"))
    });
    let holder = swarm.members.iter().find(|m| m.reservation.lead).unwrap();
    let waiter = swarm.members.iter().find(|m| !m.reservation.lead).unwrap();
    let holder_label = holder.reservation.name.as_str();
    let waiter_label = waiter.reservation.name.as_str();
    client(
        &f,
        "lead reads goal",
        &[
            "send-keys",
            "-t",
            &holder.pane.as_ref().unwrap().pane_id,
            "goal",
            "Enter",
        ],
    );
    let goal = support::wait_for("lead's briefing", LIMIT, || {
        fs::read_to_string(f.base.join("goal")).map_err(|e| e.to_string())
    });
    assert!(goal.contains("add dark mode"), "{goal}");
    let admit = |member: &langspan_core::SwarmMember, request: &str| {
        let pane = &member.pane.as_ref().unwrap().pane_id;
        client(&f, request, &["send-keys", "-t", pane, request, "Enter"]);
        support::wait_for(request, LIMIT, || {
            fs::read_to_string(f.base.join(request)).map_err(|e| e.to_string())
        })
    };
    support::wait_for("both joined agents on one agents row", LIMIT, || {
        let shown = client(
            &f,
            "capture-pane",
            &["-S", sock, "capture-pane", "-p", "-J"],
        );
        if shown
            .lines()
            .any(|line| line.contains(holder_label) && line.contains(waiter_label))
        {
            Ok(())
        } else {
            Err(shown)
        }
    });
    let held = admit(holder, "hold");
    assert!(
        held.starts_with("Admission ") && held.ends_with("0\n"),
        "{held}"
    );
    for request in ["contend", "retry"] {
        let denied = admit(waiter, request);
        assert!(
            denied.contains(&format!(
                "{} holds [\"README.md\"]",
                holder.reservation.session_id
            )) && !denied.ends_with("\n0\n"),
            "{denied}"
        );
    }
    screen(&[
        &format!("● {holder_label} README.md"),
        &format!("◐ {waiter_label} waiting"),
        "1 conflict prevented",
    ]);
    let Outcome::StateSummary { summary, .. } = f.call(
        "waiting",
        Command::StateSummary {
            root: None,
            from_ms: 0,
        },
    ) else {
        panic!("expected state summary")
    };
    assert_eq!((summary.waiting, summary.collisions_avoided_today), (1, 1));

    let mut command = std::process::Command::new(BINARY);
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state())
        .args([
            "brief",
            &waiter.reservation.session_id,
            "--request-id",
            "reference-brief",
        ]);
    let output = support::run_step("brief", LIMIT, command);
    let reference =
        String::from_utf8(output.stdout).unwrap_or_else(|error| panic!("brief: {error}"));
    let err = String::from_utf8(output.stderr).unwrap_or_else(|error| panic!("brief: {error}"));
    assert_eq!(output.status.code(), Some(0), "{err}");
    assert!(reference.contains("README.md"), "{reference}");
    let why = format!("/why {waiter_label}");
    send(&[&why, "Enter"]);
    screen(&[
        &format!("> {why}"),
        &format!("{waiter_label} is waiting: {holder_label} is editing README.md."),
        "It resumes when that edit finishes.",
    ]);
    send(&["q"]);
    screen(&["TUI exited 0", "Terminal modes restored"]);
    assert_eq!(
        client(
            &f,
            "alternate-screen",
            &["-S", sock, "display-message", "-p", "#{alternate_on}"],
        )
        .trim(),
        "0"
    );
}

#[test]
fn slash_swarm_starts_the_goal_and_joins_the_picked_agents_without_pane_input() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::with_state("home/.local/state/langspan");
    f.install_hooks();
    fs::create_dir_all(f.home().join(".codex")).unwrap();
    codex_host::install(&f.base.join("bin"));
    let mut install = Process::new(BINARY);
    let installed = support::in_home(&mut install, &f.home())
        .env("PATH", f.path())
        .args(["install", "--apply", "--hosts", "codex", "--home"])
        .arg(f.home())
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
    let driver = f.base.join("drive");
    support::write_executable(
        &driver,
        format!(
            "#!/bin/sh\nexec env -i HOME='{0}/home' PATH='{0}/bin:/usr/bin:/bin' TMUX_TMPDIR='{0}/t' LANGSPAN_AUTOSTART=off TERM=xterm-256color '{BINARY}' --home '{0}/home'\n",
            f.base.display()
        ),
    );
    let socket = f.base.join("recorder");
    let sock = socket.to_str().unwrap();
    client(
        &f,
        "open workspace",
        &[
            "-S",
            sock,
            "new-session",
            "-d",
            "-x",
            "120",
            "-y",
            "40",
            "-c",
            f.root().to_str().unwrap(),
            driver.to_str().unwrap(),
        ],
    );
    let goal = "--inspect 'two words' and $status";
    support::wait_for("workspace prompt", LIMIT, || {
        let screen = client(&f, "workspace", &["-S", sock, "capture-pane", "-p"]);
        screen
            .contains("? for shortcuts")
            .then_some(())
            .ok_or(screen)
    });
    client(
        &f,
        "submit swarm goal",
        &["-S", sock, "send-keys", &format!("/swarm {goal}"), "Enter"],
    );
    let swarm = support::wait_for("Claude and Codex reservations", LIMIT, || {
        f.live()
            .filter(|s| s.members.len() == 2)
            .ok_or_else(|| client(&f, "workspace", &["-S", sock, "capture-pane", "-p"]))
    });
    assert_eq!(swarm.members[0].reservation.name, "claude-1");
    assert_eq!(swarm.members[1].reservation.name, "codex-2");
    let logs = support::wait_for("Claude argv", LIMIT, || {
        f.claude_logs()
            .into_iter()
            .next()
            .ok_or_else(|| "no Claude process".into())
    });
    let args: Vec<_> = logs
        .iter()
        .filter_map(|line| line.strip_prefix("arg="))
        .collect();
    assert_eq!(
        args.split(|arg| *arg == "--").nth(1),
        Some([goal].as_slice()),
        "{args:?}"
    );
    add::joined(&f, 2);
    let recorded: Value =
        serde_json::from_slice(&fs::read(f.root().join("pane-command")).unwrap()).unwrap();
    assert_eq!(
        recorded[0],
        serde_json::json!([
            "--no-daemon",
            "You are in a LangSpan swarm. Wait for a message from the lead."
        ])
    );
}

struct StopGroup(i32);

impl Drop for StopGroup {
    fn drop(&mut self) {
        if let Some(pid) = rustix::process::Pid::from_raw(self.0) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .unwrap_or_else(|| "unreadable panic".to_owned())
}

fn reap_stalled_client(head: &str, tail: &str, step: &str) {
    reap_client(head, tail, step, false);
}

fn reap_client(head: &str, tail: &str, step: &str, own_group: bool) {
    let base = support::scratch_dir("lss");
    let leader_path = base.join("leader");
    let grandchild_path = base.join("grandchild");
    let group_path = base.join("group");
    let script = base.join("hang");
    let writer = if own_group {
        let writer_path = base.join("writer.pl");
        fs::write(
            &writer_path,
            "use POSIX qw(setpgid getpgrp);\nsetpgid(0, 0) or die \"setpgid: $!\";\nopen my $fh, \">\", $ARGV[0] or die $!;\nprint {$fh} getpgrp(), \"\\n\" or die $!;\nclose $fh or die $!;\nsleep 30 while 1;\n",
        )
        .unwrap();
        format!(
            "perl {} {} &\n",
            writer_path.display(),
            group_path.display()
        )
    } else {
        "sleep 30 &\n".to_owned()
    };
    support::write_executable(
        &script,
        format!(
            "#!/bin/sh\n{head}echo $$ > {}\n{writer}echo $! > {}\n{tail}\n",
            leader_path.display(),
            grandchild_path.display(),
        ),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let program = script.clone();
    let name = step.to_owned();
    std::thread::spawn(move || {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            support::run_step(
                &name,
                std::time::Duration::from_secs(5),
                std::process::Command::new(program),
            )
        }));
        let _ = tx.send(caught);
    });
    let leader = support::wait_for(
        "the stalled client's pid",
        std::time::Duration::from_secs(5),
        || {
            std::fs::read_to_string(&leader_path)
                .ok()
                .and_then(|text| text.trim().parse().ok())
                .ok_or_else(|| "not yet".to_owned())
        },
    );
    let grandchild = support::wait_for(
        "the stalled client's grandchild",
        std::time::Duration::from_secs(5),
        || {
            std::fs::read_to_string(&grandchild_path)
                .ok()
                .and_then(|text| text.trim().parse().ok())
                .ok_or_else(|| "not yet".to_owned())
        },
    );
    let _stop = StopGroup(leader);
    let writer = StopGroup(grandchild);
    if own_group {
        let recorded = support::wait_for(
            "the writer's recorded process group",
            std::time::Duration::from_secs(5),
            || {
                let text =
                    std::fs::read_to_string(&group_path).map_err(|error| error.to_string())?;
                text.trim().parse::<i32>().map_err(|_| text)
            },
        );
        let observed =
            rustix::process::getpgid(rustix::process::Pid::from_raw(grandchild)).unwrap();
        let leader_group = rustix::process::Pid::from_raw(leader).unwrap();
        assert_ne!(
            observed, leader_group,
            "writer stayed in the leader's group"
        );
        assert_eq!(
            rustix::process::Pid::from_raw(recorded),
            Some(observed),
            "writer reported a different group than it is in"
        );
        assert!(
            support::alive(grandchild),
            "writer died before the deadline"
        );
    }
    match rx.recv_timeout(std::time::Duration::from_secs(12)) {
        Ok(Err(payload)) => {
            let text = panic_text(payload.as_ref());
            assert!(text.contains(step), "{text}");
            assert!(text.contains("stalled"), "{text}");
        }
        Ok(Ok(_)) => panic!("a stalled client returned"),
        Err(_) => panic!("a stalled client ignored its deadline"),
    }
    if own_group {
        assert!(
            support::alive(grandchild),
            "the writer died with the leader's group"
        );
    }
    support::process_gone(leader);
    if own_group || !head.is_empty() {
        drop(writer);
    }
    support::process_gone(grandchild);
}

#[test]
fn cleanup_after_a_failed_walk_returns_when_tmux_stops_answering() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    let tmux = f.base.join("tools/tmux");
    fs::remove_file(&tmux).unwrap();
    support::write_executable(&tmux, "#!/bin/sh\nsleep 30\n");
    fs::write(f.base.join("recorder"), "").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _f = f;
            panic!("the walk failed");
        }));
        let _ = tx.send(caught.map_err(|payload| panic_text(payload.as_ref())));
    });
    match rx.recv_timeout(Duration::from_secs(45)) {
        Ok(Err(text)) => assert_eq!(text, "the walk failed"),
        Ok(Ok(())) => panic!("the walk did not fail"),
        Err(_) => panic!("cleanup waited on an unresponsive tmux server"),
    }
}

#[test]
fn a_stalled_step_client_is_reaped_and_names_the_step() {
    reap_stalled_client("", "wait", "capture-pane");
}

#[test]
fn a_leader_that_exits_first_is_reaped_with_its_writer() {
    reap_stalled_client("", "exit 0", "collect-output");
}

#[test]
fn a_writer_in_its_own_group_cannot_hold_a_step_past_its_deadline() {
    reap_client("", "exit 0", "collect-output", true);
}

#[test]
fn a_non_executable_tmux_is_unavailable() {
    let stub = support::scratch_dir("lsn").join("tmux");
    fs::write(&stub, b"#!/bin/sh\necho tmux 3.3a\n").unwrap();
    let mut perms = fs::metadata(&stub).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o644);
    fs::set_permissions(&stub, perms).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tmux_supported(&stub)));
    match caught {
        Ok(true) => panic!("a non-executable file counted as supported tmux"),
        Ok(false) => assert!(
            std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_none_or(|value| value != "1"),
            "LANGSPAN_REQUIRE_TOOLS=1 skipped a missing tmux"
        ),
        Err(payload) => {
            let text = panic_text(payload.as_ref());
            assert!(
                text.contains("LANGSPAN_REQUIRE_TOOLS=1 needs tmux 3.2 or later"),
                "{text}"
            );
            assert!(!text.contains("Permission denied"), "{text}");
        }
    }
}

#[test]
fn a_stalled_tmux_version_probe_names_its_step() {
    let stub = support::scratch_dir("lsv").join("tmux");
    support::write_executable(&stub, "#!/bin/sh\nsleep 30\n");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let caught = std::panic::catch_unwind(|| tmux_supported(&stub));
        let _ = tx.send(caught.map_err(|payload| panic_text(payload.as_ref())));
    });
    match rx.recv_timeout(Duration::from_secs(12)) {
        Ok(Err(text)) => assert!(text.contains("tmux -V stalled"), "{text}"),
        Ok(Ok(found)) => panic!("a stalled tmux -V returned {found}"),
        Err(_) => panic!("the tmux version probe ignored its deadline"),
    }
}
