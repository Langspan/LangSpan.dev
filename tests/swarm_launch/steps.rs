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
ticks=0
while [ ! -s "{base}/{host}-start.cmd" ]; do
    ticks=$((ticks + 1))
    if [ "$ticks" -gt 100 ]; then
        echo "missing {host} start command" >&2
        exit 1
    fi
    sleep 0.1
done
sed "s/@SESSION@/$id/" "{base}/session-start.json" | sh -c "$(cat "{base}/{host}-start.cmd")"
while read -r request; do
    case "$request" in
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

pub(super) fn client(f: &Fixture, step: &str, args: &[&str]) -> String {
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

fn command(f: &Fixture, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new(BINARY);
    support::in_home(&mut command, &f.home())
        .current_dir(f.root())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_DIR", f.state())
        .env("TMUX_TMPDIR", f.base.join("t"))
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .args(args)
        .stdin(std::process::Stdio::null());
    command
}

fn langspan(f: &Fixture, args: &[&str]) -> std::process::Output {
    support::run_step(&args.join(" "), LIMIT, command(f, args))
}

fn on_terminal(f: &Fixture, args: &[&str], keys: &str) -> String {
    let mut session =
        support::terminal::Session::lead_as("session", &command(f, args), true, 48, 160);
    session.send(keys.as_bytes());
    assert!(!session.pump(LIMIT), "{args:?}: {}", session.flat());
    let status = session.child.child().wait().unwrap();
    assert!(status.success(), "{args:?}: {}", session.flat());
    session.flat()
}

fn said(f: &Fixture, args: &[&str]) -> String {
    let output = langspan(f, args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_swarm_prevents_a_conflict_and_the_commands_explain_it() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::with_state("home/.local/state/langspan");
    standins(&f);
    let installed = ["--hosts", "claude-code", "--grok", "yes", "--apply"];
    said(&f, &[&["install"][..], &installed].concat());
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
    said(
        &f,
        &[
            "swarm",
            "start",
            "--lead",
            "claude-code",
            "--with",
            "grok",
            "--goal",
            "add dark mode",
        ],
    );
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
    let admit = |member: &langspan_core::SwarmMember, request: &str| {
        let pane = &member.pane.as_ref().unwrap().pane_id;
        client(&f, request, &["send-keys", "-t", pane, request, "Enter"]);
        support::wait_for(request, LIMIT, || {
            fs::read_to_string(f.base.join(request)).map_err(|e| e.to_string())
        })
    };
    let view = said(&f, &["swarm", "view"]);
    for member in [holder, waiter] {
        assert!(view.contains(&member.reservation.name), "{view}");
    }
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
    let view = said(&f, &["swarm", "view"]);
    assert!(view.contains("README.md"), "{view}");
    let bar = said(&f, &["statusline", "--deadline-ms", "5000"]);
    assert!(bar.contains("1 conflict prevented"), "{bar}");
    let brief = [
        "brief",
        &waiter.reservation.session_id,
        "--request-id",
        "reference-brief",
    ];
    let reference = said(&f, &brief);
    assert!(reference.contains("README.md"), "{reference}");
    let why = format!(
        "{} refused README.md: {} was editing it",
        waiter.reservation.session_id, holder.reservation.session_id
    );
    for view in [said(&f, &["swarm", "view"]), on_terminal(&f, &[], "")] {
        assert!(view.contains(&why), "{why}\n{view}");
    }
    the_owner_reaches_one_member_or_all_and_stops_after_a_yes(&f, &swarm, &why);
}

fn the_owner_reaches_one_member_or_all_and_stops_after_a_yes(
    f: &Fixture,
    swarm: &Swarm,
    why: &str,
) {
    let [holder, waiter] = &swarm.members[..] else {
        panic!("{swarm:?}")
    };
    let (holder, waiter) = if holder.reservation.lead {
        (holder, waiter)
    } else {
        (waiter, holder)
    };
    let name = &waiter.reservation.name;
    let member = said(f, &["swarm", "view", "--member", name]);
    for fact in [
        name.as_str(),
        &waiter.reservation.session_id,
        &swarm.workspace_id,
        &swarm.swarm_id,
        why,
    ] {
        assert!(member.contains(fact), "{fact}\n{member}");
    }
    assert!(!said(f, &["swarm", "view", "--member", &holder.reservation.name]).contains(why));

    let active = || {
        let window = &swarm.terminal.as_ref().unwrap().window_id;
        let ask = ["display-message", "-p", "-t", window, "#{pane_id}"];
        client(f, "active pane", &ask).trim().to_owned()
    };
    for member in [holder, waiter] {
        let name = &member.reservation.name;
        let mut attach = command(f, &["swarm", "attach", &swarm.swarm_id, "--member", name]);
        attach.env("TERM", "xterm-256color");
        let mut attach = support::terminal::Session::lead_as("session", &attach, true, 48, 160);
        let pane = &member.pane.as_ref().unwrap().pane_id;
        support::wait_for("attach to reach the named member", LIMIT, || {
            attach.pump(Duration::from_millis(50));
            let printed = attach.flat();
            assert!(!attach.exited(), "attach ended: {printed}");
            let here = !client(f, "clients", &["list-clients"]).is_empty() && active() == *pane;
            here.then_some(()).ok_or(printed)
        });
    }

    let outsider = "codex.outsider";
    f.call(
        "outsider",
        Command::SessionRegister {
            session_id: outsider.into(),
            workspace_id: swarm.workspace_id.clone(),
            parent: None,
            headless: false,
        },
    );
    let sent = said(f, &["swarm", "message", "only for one", "--to", name]);
    assert!(sent.contains(name.as_str()), "{sent}");
    said(f, &["swarm", "message", "for every member"]);
    let unknown = langspan(f, &["swarm", "message", "lost", "--to", "nobody"]);
    assert!(!unknown.status.success(), "{unknown:?}");
    let read = |session: &str| {
        let request = format!("read-{session}");
        said(f, &["brief", session, "--request-id", &request])
    };
    let (one, lead) = (
        read(&waiter.reservation.session_id),
        read(&holder.reservation.session_id),
    );
    let outside = read(outsider);
    assert!(
        one.contains("only for one") && one.contains("for every member"),
        "{one}"
    );
    assert!(
        !lead.contains("only for one") && lead.contains("for every member"),
        "{lead}"
    );
    assert!(!outside.contains("for every member"), "{outside}");
    said(f, &["swarm", "message", "for the guest", "--to", outsider]);

    let kept = on_terminal(f, &["swarm", "stop"], "n\n");
    assert!(kept.contains("Nothing was stopped."), "{kept}");
    assert!(f.live().is_some(), "{kept}");
    on_terminal(f, &["swarm", "stop"], "y\n");
    assert!(f.live().is_none());
}

#[test]
fn swarm_start_gives_the_lead_the_goal_and_joins_the_picked_agents_without_pane_input() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::with_state("home/.local/state/langspan");
    f.install_hooks();
    fs::create_dir_all(f.home().join(".codex")).unwrap();
    codex_host::install(&f.base.join("bin"));
    said(&f, &["install", "--apply", "--hosts", "codex"]);
    let goal = "--inspect 'two words' and $status";
    said(
        &f,
        &[
            "swarm",
            "start",
            "--lead",
            "claude-code",
            "--with",
            "codex",
            "--goal",
            goal,
        ],
    );
    let swarm = f.live().unwrap();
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
        serde_json::json!(["--no-daemon", WORKER_PROMPT])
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
