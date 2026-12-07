use super::*;

fn stop(f: &Fixture, id: &str) -> std::process::Output {
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cmd, &f.home())
        .current_dir(f.root())
        .env("PATH", f.path())
        .env("TMUX_TMPDIR", f.base.join("t"))
        .args(["--state-dir"])
        .arg(f.state())
        .args(["swarm", "stop", id, "--json"])
        .output()
        .unwrap()
}

pub(super) fn group(pid: u32) -> Option<u32> {
    let ps = Process::new("ps")
        .args(["-o", "pgid=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8(ps.stdout).unwrap().trim().parse().ok()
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
        support::wait_until("ps shows process gone", Duration::from_secs(3), || {
            group(pid).is_none()
        });
    }
    let ps = Process::new("/bin/ps")
        .args(["-A", "-o", "pgid="])
        .output()
        .unwrap();
    assert!(ps.status.success(), "{ps:?}");
    assert!(
        !String::from_utf8(ps.stdout)
            .unwrap()
            .lines()
            .map(|s| s.trim().parse::<u32>().unwrap())
            .any(|group| group == lead.pid)
    );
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
    assert_eq!(group(run.members[2].pid), None);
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
    // Positive control: the properly tagged member in the same run stopped.
    assert!(!f.pane_exists(&run.members[2].pane_id));
    assert_eq!(group(run.members[2].pid), None);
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
    let wrapper = f.base.join("bin/tmux");
    fs::write(&wrapper, format!(r#"#!/bin/sh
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
"#, base=f.base.display(), socket=f.socket())).unwrap();
    fs::set_permissions(wrapper, fs::Permissions::from_mode(0o755)).unwrap();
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
