use super::*;

fn stop_command(f: &Fixture, id: &str) -> Process {
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cmd, &f.home())
        .current_dir(f.root())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_TEST_SWARM_CALL_MS", "15000")
        .env("TMUX_TMPDIR", f.base.join("t"))
        .args(["--state-dir"])
        .arg(f.state())
        .args(["swarm", "stop", id, "--json"]);
    cmd
}

fn stop(f: &Fixture, id: &str) -> std::process::Output {
    stop_command(f, id).output().unwrap()
}

fn hold_control_pane_in_split_window_until_split_released(f: &Fixture) -> Launched {
    let run = f.start(&[], &f.env()).unwrap();
    super::add::joined(f, 1);
    let paused = f.base.join("split-paused");
    let real = langspan::install::quote(f.base.join("tools/tmux").to_str().unwrap());
    let wrapper = f.tmux_stub_path();
    support::write_executable(
        &wrapper,
        format!(
            "#!/bin/sh\ncase \" $* \" in *' split-window '*) if [ ! -e '{p}' ]; then : > '{p}'; TMUX_TMPDIR='{t}' {real} -L '{socket}' wait-for split-released || exit 1; fi ;; esac\nexec {real} \"$@\"\n",
            p = paused.display(),
            t = f.base.join("t").display(),
            socket = f.socket(),
        ),
    );
    let lead = &run.members[0];
    let request = f.call(
        "reserve-second",
        Command::SwarmAdd {
            swarm_id: run.swarm_id.clone(),
            by: lead.session_id.clone().into(),
            host: "claude-code".into(),
            session_id: "claude-code.6f6c1d6e-2b1a-4c3e-8a5f-0d4b2e7c9a11".into(),
        },
    );
    assert!(matches!(request, Outcome::Swarm { .. }), "{request:?}");
    support::wait_until(
        "the control pane's 2 s refresh (why these tests are slow_) to open the requested pane under the pane lock",
        Duration::from_secs(10),
        || paused.is_file(),
    );
    run
}

#[test]
fn slow_stop_waits_for_the_control_pane_to_finish_opening_a_requested_pane() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = hold_control_pane_in_split_window_until_split_released(&f);
    let waiting = f.base.join("stop-waiting");
    let mut stopping = stop_command(&f, &run.swarm_id)
        .env("LANGSPAN_TEST_PANE_LOCK_WAITING", &waiting)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    support::wait_until(
        "the stop waits for the pane lock or exits",
        Duration::from_secs(10),
        || waiting.is_file() || stopping.try_wait().unwrap().is_some(),
    );
    f.tmux_text(&["wait-for", "-S", "split-released"]);
    let stopped = stopping.wait_with_output().unwrap();

    assert!(stopped.status.success(), "{stopped:?}");
    assert!(waiting.is_file(), "the stop never waited for the pane lock");
    let stopped: Value = serde_json::from_slice(&stopped.stdout).unwrap();
    let killed = stopped["killed"].as_array().unwrap();
    assert_eq!(killed.len(), 3, "{stopped}");
    assert!(!f.pane_exists(&run.control_pane));
    assert!(!f.pane_exists(&run.members[0].pane_id));
}

#[test]
fn slow_stop_refuses_naming_the_control_pane_when_its_hold_outlasts_the_wait() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = hold_control_pane_in_split_window_until_split_released(&f);
    let holder = f.tmux_text(&[
        "display-message",
        "-p",
        "-t",
        &run.control_pane,
        "#{pane_pid}",
    ]);
    let refused = stop_command(&f, &run.swarm_id)
        .env("LANGSPAN_TEST_STOP_LOCK_WAIT_MS", "200")
        .output()
        .unwrap();
    f.tmux_text(&["wait-for", "-S", "split-released"]);

    assert!(!refused.status.success(), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let refusal = format!(
        "Cannot change panes for swarm {}: the control pane process (pid {}) has held its pane lock for ",
        run.swarm_id,
        holder.trim()
    );
    assert!(stderr.contains(&refusal), "{stderr}");
    assert!(
        stderr.contains(" s. Retry after its pane operation finishes."),
        "{stderr}"
    );
    assert!(f.pane_exists(&run.control_pane));
    assert!(f.pane_exists(&run.members[0].pane_id));
}

pub(super) fn group(pid: u32) -> Option<u32> {
    let ps = Process::new("ps")
        .args(["-o", "pgid=,stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let stdout = String::from_utf8(ps.stdout).unwrap();
    let mut fields = stdout.split_whitespace();
    let pgid = fields.next()?.parse().ok()?;
    let stat = fields.next()?;
    (!stat.starts_with('Z')).then_some(pgid)
}

#[track_caller]
fn wait_for_group_gone(pid: u32) {
    wait_for_group_gone_within(pid, Duration::from_secs(10));
}

#[track_caller]
fn wait_for_group_gone_within(pid: u32, limit: Duration) {
    support::wait_for(
        &format!("process {pid}'s group to disappear"),
        limit,
        || match group(pid) {
            None => Ok(()),
            Some(pgid) => Err(format!("pid {pid} still in group {pgid}")),
        },
    );
}

#[test]
fn named_stop_terminates_the_ended_group_after_grace_and_preserves_the_next_run() {
    stop_background("stubborn");
}

#[test]
fn stop_escalates_a_verified_child_after_its_leader_exits_on_term() {
    stop_background("orphan");
}

fn stop_background(command: &str) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&[], &f.env()).unwrap();
    super::add::joined(&f, 1);
    let lead = &run.members[0];
    f.tmux_text(&["send-keys", "-t", &lead.pane_id, command, "Enter"]);
    let child_file = f.base.join("child");
    support::wait_until("background child", Duration::from_secs(5), || {
        fs::read_to_string(&child_file).is_ok_and(|s| s.trim().parse::<u32>().is_ok())
    });
    let child = fs::read_to_string(child_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    struct Cleanup(langspan_core::ProcessIdentity);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if langspan::process::identify(self.0.pid).ok().as_ref() == Some(&self.0)
                && let Some(pid) = rustix::process::Pid::from_raw(self.0.pid as i32)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
    }
    let _cleanup = Cleanup(langspan::process::identify(child).unwrap());
    let ended = f.call(
        "end-run",
        Command::SwarmEnd {
            swarm_id: run.swarm_id.clone(),
            by: Some(lead.session_id.clone().into()),
            confirmed: false,
            summary: None,
        },
    );
    assert!(matches!(ended, Outcome::Swarm { .. }), "{ended:?}");
    let next = f.start(&[], &f.env()).unwrap();
    assert_eq!(group(lead.pid), Some(lead.pid));
    assert_eq!(group(child), Some(lead.pid));
    let start = std::time::Instant::now();
    let stopped = stop(&f, &run.swarm_id);
    assert!(stopped.status.success(), "{stopped:?}");
    assert!(start.elapsed() >= Duration::from_secs(5));
    for pid in [lead.pid, child] {
        wait_for_group_gone(pid);
    }
    let ps = Process::new("/bin/ps")
        .args(["-A", "-o", "pgid=,stat="])
        .output()
        .unwrap();
    assert!(ps.status.success(), "{ps:?}");
    assert!(!String::from_utf8(ps.stdout).unwrap().lines().any(|row| {
        let mut fields = row.split_whitespace();
        fields.next().and_then(|s| s.parse::<u32>().ok()) == Some(lead.pid)
            && !fields.next().is_some_and(|stat| stat.starts_with('Z'))
    }));
    assert!(!f.pane_exists(&lead.pane_id));
    assert_eq!(group(next.members[0].pid), Some(next.members[0].pid));
    assert!(f.pane_exists(&next.control_pane));
}

#[test]
fn named_stop_skips_replaced_and_retagged_panes_and_refuses_an_unknown_run() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f
        .start(&["claude-code".into(), "claude-code".into()], &f.env())
        .unwrap();
    super::add::joined(&f, 3);
    let unknown = stop(&f, "sffffffff");
    assert!(!unknown.status.success());
    assert!(
        String::from_utf8_lossy(&unknown.stderr)
            .contains("No running or ended swarm named sffffffff")
    );
    let stale = &run.members[0];
    let kept = &run.members[1];
    f.tmux_text(&["respawn-pane", "-k", "-t", &stale.pane_id, "sleep 600"]);
    let replacement = f
        .tmux_text(&["display-message", "-p", "-t", &stale.pane_id, "#{pane_pid}"])
        .trim()
        .parse::<u32>()
        .unwrap();
    assert_ne!(replacement, stale.pid);
    f.tmux_text(&[
        "set-option",
        "-p",
        "-t",
        &kept.pane_id,
        "@langspan-swarm",
        "different",
    ]);
    let stopped = stop(&f, &run.swarm_id);
    assert!(stopped.status.success(), "{stopped:?}");
    let report: Value = serde_json::from_slice(&stopped.stdout).unwrap();
    for (pane, pid) in [(&stale.pane_id, replacement), (&kept.pane_id, kept.pid)] {
        assert!(
            report["left"]
                .as_array()
                .unwrap()
                .contains(&Value::from(pane.clone()))
        );
        assert!(f.pane_exists(pane));
        assert_eq!(group(pid), Some(pid));
    }
    assert!(!f.pane_exists(&run.members[2].pane_id));
    wait_for_group_gone(run.members[2].pid);
}

/// A pane whose swarm tag comes only from a server, session or window
/// option is not the swarm's, so Stop must leave its process group alone.
#[test]
fn stop_never_signals_a_pane_whose_tag_is_only_inherited() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f
        .start(&["claude-code".into(), "claude-code".into()], &f.env())
        .unwrap();
    super::add::joined(&f, 3);
    let forged = &run.members[1];
    let field = |format: &str| {
        f.tmux_text(&["display-message", "-p", "-t", &forged.pane_id, format])
            .trim()
            .to_owned()
    };
    let (session, window) = (field("#{session_id}"), field("#{window_id}"));
    f.tmux_text(&[
        "set-option",
        "-p",
        "-u",
        "-t",
        &forged.pane_id,
        "@langspan-swarm",
    ]);
    for scope in [
        vec!["-g"],
        vec!["-t", session.as_str()],
        vec!["-w", "-t", window.as_str()],
    ] {
        let mut args = vec!["set-option"];
        args.extend(scope);
        args.extend(["@langspan-swarm", run.swarm_id.as_str()]);
        f.tmux_text(&args);
    }
    assert_eq!(field("#{@langspan-swarm}"), run.swarm_id);
    let stopped = stop(&f, &run.swarm_id);
    assert!(stopped.status.success(), "{stopped:?}");
    let report: Value = serde_json::from_slice(&stopped.stdout).unwrap();
    assert!(
        report["left"]
            .as_array()
            .unwrap()
            .contains(&Value::from(forged.pane_id.clone())),
        "{report}"
    );
    assert!(f.pane_exists(&forged.pane_id));
    assert_eq!(group(forged.pid), Some(forged.pid));
    assert!(!f.pane_exists(&run.members[2].pane_id));
    wait_for_group_gone(run.members[2].pid);
    f.tmux_text(&["kill-pane", "-t", &forged.pane_id]);
}

#[test]
fn member_dead_at_second_inspection_is_closed() {
    stop_during_inspection("dead");
}

#[test]
fn member_gone_at_second_inspection_is_finished() {
    stop_during_inspection("gone");
}

#[test]
fn control_gone_after_tag_check_is_finished() {
    stop_during_inspection("control");
}

fn stop_during_inspection(change: &str) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&[], &f.env()).unwrap();
    super::add::joined(&f, 1);
    let pane = if change == "control" {
        &run.control_pane
    } else {
        &run.members[0].pane_id
    };
    let wrapper = f.tmux_stub_path();
    support::write_executable(
        &wrapper,
        format!(
            r#"#!/bin/sh
set -eu
tmux='{base}/tools/tmux'
pane='{pane}'
for last do :; done
case " $* " in
  *" -t $pane "*) if [ "$last" = '#{{pane_id}} #{{pane_dead}} #{{pane_pid}}' ] && [ ! -f '{base}/changed' ]; then
    if [ '{change}' != control ] && [ ! -f '{base}/seen' ]; then
      touch '{base}/seen'
    else
      if [ '{change}' = dead ]; then
        "$tmux" -L '{socket}' send-keys -t "$pane" exit Enter
        "$tmux" -L '{socket}' wait-for member-exited
      else
        "$tmux" -L '{socket}' kill-pane -t "$pane"
      fi
      touch '{base}/changed'
    fi
  fi ;;
esac
exec "$tmux" "$@"
"#,
            base = f.base.display(),
            socket = f.socket()
        ),
    );
    let stopped = std::thread::scope(|scope| {
        let stopping = scope.spawn(|| stop(&f, &run.swarm_id));
        if change == "dead" {
            wait_for_dead_member(&f, &run.members[0]);
            f.tmux_text(&["wait-for", "-S", "member-exited"]);
        }
        stopping.join().unwrap()
    });
    assert!(f.base.join("changed").exists(), "{stopped:?}");
    assert!(
        stopped.status.success(),
        "{}",
        String::from_utf8_lossy(&stopped.stderr)
    );
    let report: Value = serde_json::from_slice(&stopped.stdout).unwrap();
    assert!(
        !report["left"]
            .as_array()
            .unwrap()
            .contains(&Value::from(pane.clone())),
        "{change} pane listed in left: {}",
        report["left"]
    );
    assert!(!f.pane_exists(pane));
}

fn wait_for_dead_member(f: &Fixture, member: &LaunchedMember) {
    let group = member.pid.to_string();
    support::wait_for(
        "the retained pane and its processes to exit",
        Duration::from_secs(10),
        || {
            let dead = f.tmux_text(&["display-message", "-pt", &member.pane_id, "#{pane_dead}"]);
            if dead.trim() != "1" {
                return Err(format!("pane_dead={dead:?}"));
            }
            let ps = Process::new("/bin/ps")
                .args(["-A", "-o", "pgid=,stat="])
                .output()
                .unwrap();
            assert!(ps.status.success(), "{ps:?}");
            for row in String::from_utf8(ps.stdout).unwrap().lines() {
                let mut fields = row.split_whitespace();
                if fields.next() == Some(group.as_str()) && !fields.next().unwrap().starts_with('Z')
                {
                    return Err(row.to_owned());
                }
            }
            Ok(())
        },
    );
}

#[test]
fn group_treats_an_unreaped_zombie_as_gone_while_keeping_live_members() {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    use std::os::unix::process::CommandExt;

    let mut exited = Process::new("true").process_group(0).spawn().unwrap();
    let exited_pid = exited.id();
    waitid(
        WaitId::Pid(Pid::from_child(&exited)),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    )
    .unwrap();
    let observed_zombie = group(exited_pid);
    wait_for_group_gone(exited_pid);
    assert!(exited.wait().unwrap().success());
    assert_eq!(observed_zombie, None);

    let mut live = Process::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let live_pid = live.id();
    let observed_live = group(live_pid);
    let failure = std::panic::catch_unwind(|| {
        wait_for_group_gone_within(live_pid, Duration::from_millis(50));
    });
    let stdin = live.stdin.take().unwrap();
    let ready = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            ready.wait();
            drop(stdin);
        });
        ready.wait();
        wait_for_group_gone(live_pid);
    });
    let _ = live.wait();
    assert_eq!(observed_live, Some(live_pid));
    let panic = failure.expect_err("a live process group must fail the bounded wait");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("");
    assert!(
        message.contains(&format!("pid {live_pid} still in group {live_pid}")),
        "{message}"
    );
}
