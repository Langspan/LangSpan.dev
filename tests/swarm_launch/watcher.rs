use super::*;
use langspan_core::{Event, SwarmExitReason, TaskAction, TaskState, WaitResult};

fn expire_wait(f: &Fixture, run: &Launched) -> String {
    support::owner_grants(&f.state(), true);
    let policy = f.call("wait-policy", serde_json::from_value(serde_json::json!({"op":"set_policy","workspace_id":f.workspace(),"case":"conflict","policy":"wait","wait_ms":250})).unwrap());
    assert!(!matches!(policy, Outcome::Error { .. }), "{policy:?}");
    fs::create_dir_all(f.root().join("src/auth")).unwrap();
    for (idx, member) in run.members.iter().take(2).enumerate() {
        let mut command = support::hook_command(
            &f.state(),
            "claude-code",
            &f.workspace(),
            &f.root(),
            &["--budget-ms", "4000"],
        );
        support::in_home(&mut command, &f.home())
            .env("PATH", f.path())
            .env("LANGSPAN_SWARM", &run.swarm_id);
        let body = serde_json::json!({"session_id":member.session_id.trim_start_matches("claude-code."),"cwd":f.root(),"hook_event_name":"PreToolUse","tool_name":"Write","tool_use_id":format!("held-{idx}"),"tool_input":{"file_path":f.root().join("src/auth/session.ts"),"content":"demo"}});
        let out = support::hook_output(&mut command, &body);
        assert!(out.status.success(), "{out:?}");
        if idx == 1 {
            assert!(
                String::from_utf8_lossy(&out.stdout).contains("This edit waited"),
                "{out:?}"
            );
        }
    }
    let Outcome::Events { events } = f.call(
        "wait-log",
        Command::Events {
            after: 0,
            limit: 1000,
        },
    ) else {
        panic!("missing wait log")
    };
    let waits: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.event {
            Event::WriteWaited {
                session_id,
                waited_ms,
                result: WaitResult::RefusedConflict,
                ..
            } if session_id == &run.members[1].session_id => Some(*waited_ms),
            _ => None,
        })
        .collect();
    let [ms] = waits.as_slice() else {
        panic!("expected one expired wait: {waits:?}")
    };
    if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

pub(super) fn prompt(f: &Fixture, run: &Launched, prompt_id: &str) -> String {
    let lead = &run.members[0];
    let mut command =
        support::hook_command(&f.state(), "claude-code", &f.workspace(), &f.root(), &[]);
    support::in_home(&mut command, &f.home())
        .env("PATH", f.path())
        .env("LANGSPAN_SWARM", &run.swarm_id);
    let mut body: Value = serde_json::from_str(&f.event_template("user-prompt-submit")).unwrap();
    body["session_id"] = lead.session_id.trim_start_matches("claude-code.").into();
    body["prompt_id"] = prompt_id.into();
    let out = support::hook_output(&mut command, &body);
    assert!(out.status.success(), "{out:?}");
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

fn close_member(retain: bool) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f
        .start(&["claude-code".into(), "claude-code".into()], &f.env())
        .unwrap();
    super::add::joined(&f, 3);
    let member = &run.members[1];
    let lead = &run.members[0];
    let call = |id: &str, cmd| {
        let out = f.call(id, cmd);
        assert!(!matches!(out, Outcome::Error { .. }), "{out:?}");
        out
    };
    for task in ["t1", "t2"] {
        call(
            &format!("add-{task}"),
            Command::TaskAdd {
                session_id: lead.session_id.clone(),
                title: "hidden task title".into(),
            },
        );
        call(
            &format!("claim-{task}"),
            Command::TaskUpdate {
                session_id: member.session_id.clone(),
                task_id: task.into(),
                action: TaskAction::Claim,
                evidence: None,
                reason: None,
            },
        );
    }
    call(
        "block",
        Command::TaskUpdate {
            session_id: member.session_id.clone(),
            task_id: "t2".into(),
            action: TaskAction::Block,
            evidence: None,
            reason: Some("agent text".into()),
        },
    );
    let duration = expire_wait(&f, &run);
    if retain {
        f.tmux_text(&["send-keys", "-t", &member.pane_id, "exit", "Enter"]);
    } else {
        f.tmux_text(&["kill-pane", "-t", &member.pane_id]);
    }
    support::wait_until("pane_closed recorded", Duration::from_secs(5), || {
        f.live()
            .is_some_and(|s| s.members[1].exit_reason == Some(SwarmExitReason::PaneClosed))
    });
    assert_eq!(f.pane_exists(&member.pane_id), retain);
    if retain {
        assert_eq!(
            f.tmux_text(&[
                "display-message",
                "-p",
                "-t",
                &member.pane_id,
                "#{pane_dead}"
            ])
            .trim(),
            "1"
        );
    }
    let Outcome::TaskLedger { tasks, .. } = call(
        "list",
        Command::TaskList {
            session_id: lead.session_id.clone(),
            after: None,
        },
    ) else {
        panic!("missing ledger")
    };
    assert_eq!(tasks.len(), 2);
    assert!(tasks.iter().all(|t| t.state == TaskState::Open
        && t.owner.is_none()
        && t.reason.as_deref() == Some("owner left the swarm")));
    let golden = include_str!("../golden/briefing/swarm-lead-notices.txt")
        .split_once("\n\n")
        .unwrap()
        .0
        .replace("<duration>", &duration);
    let first = prompt(&f, &run, "first");
    assert!(first.contains(&golden), "{first}");
    let second = prompt(&f, &run, "second");
    assert!(
        golden.lines().all(|line| !second.contains(line)),
        "{second}"
    );
    call(
        "duplicate",
        Command::ObserveSwarm {
            swarm_id: run.swarm_id.clone(),
            step: SwarmStep::PaneClosed {
                member: member.name.clone(),
            },
        },
    );
    let Outcome::Events { events } = call(
        "events",
        Command::Events {
            after: 0,
            limit: 1000,
        },
    ) else {
        panic!("missing events")
    };
    assert_eq!(events.iter().filter(|e| matches!(&e.event, Event::SwarmMemberExited {member:name,..} if name == &member.name)).count(), 1, "observing the same closure again must leave exactly one exit");
    f.tmux_text(&["kill-pane", "-t", &lead.pane_id]);
    support::wait_until("departed lead flagged", Duration::from_secs(5), || {
        f.live().is_some_and(|s| {
            s.members[0]
                .waiting
                .is_some_and(|w| w.kind == WaitKind::Question)
        })
    });
    support::wait_until(
        "control pane names the departed lead",
        Duration::from_secs(5),
        || {
            f.tmux_text(&["capture-pane", "-p", "-t", &run.control_pane])
                .contains("The lead has left")
        },
    );
}

#[test]
fn killed_member_pane_releases_tasks_and_tells_lead_once() {
    close_member(false);
}

#[test]
fn retained_dead_pane_releases_tasks_and_tells_lead_once() {
    close_member(true);
}

#[test]
fn watcher_reads_local_tags_for_control_and_retained_member() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let wrapper = f.tmux_stub_path();
    let trace = f.base.join("tmux.log");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
        trace.display(),
        f.base.join("tools/tmux").display()
    );
    fs::write(&wrapper, script).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let run = f
        .start(&["claude-code".into(), "claude-code".into()], &f.env())
        .unwrap();
    super::add::joined(&f, 3);
    let member = &run.members[1].pane_id;
    let other = &run.members[2].pane_id;
    f.tmux_text(&[
        "set-option",
        "-p",
        "-t",
        other,
        "@langspan-swarm",
        "other\nextra row",
    ]);
    f.tmux_text(&["send-keys", "-t", other, "exit", "Enter"]);
    support::wait_until("other pane retained", Duration::from_secs(5), || {
        f.tmux_text(&["display-message", "-p", "-t", other, "#{pane_dead}"])
            .trim()
            == "1"
    });
    fs::write(&trace, "").unwrap();
    f.tmux_text(&["send-keys", "-t", member, "exit", "Enter"]);
    support::wait_until("owned pane closed", Duration::from_secs(5), || {
        f.live()
            .is_some_and(|s| s.members[1].exit_reason == Some(SwarmExitReason::PaneClosed))
    });
    assert_eq!(f.live().unwrap().members[2].exit_reason, None);
    let calls = fs::read_to_string(trace).unwrap();
    for pane in [&run.control_pane, member] {
        assert!(
            calls.contains(&format!("show-options -pqv -t {pane} @langspan-swarm")),
            "missing pane-local tag read for {pane}"
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum Forged {
    Global,
    Session,
    Window,
}

fn forge_tag(f: &Fixture, pane: &str, swarm_id: &str, scope: Forged) {
    let field = |format: &str| {
        f.tmux_text(&["display-message", "-p", "-t", pane, format])
            .trim()
            .to_owned()
    };
    f.tmux_text(&["set-option", "-p", "-u", "-t", pane, "@langspan-swarm"]);
    let target = match scope {
        Forged::Global => vec!["-g".to_owned()],
        Forged::Session => vec!["-t".to_owned(), field("#{session_id}")],
        Forged::Window => vec!["-w".to_owned(), "-t".to_owned(), field("#{window_id}")],
    };
    let mut args = vec!["set-option"];
    args.extend(target.iter().map(String::as_str));
    args.extend(["@langspan-swarm", swarm_id]);
    f.tmux_text(&args);
    assert_eq!(
        field("#{@langspan-swarm}"),
        swarm_id,
        "tmux formats inherit the {scope:?} tag"
    );
    assert_eq!(
        f.tmux_text(&["show-options", "-pqv", "-t", pane, "@langspan-swarm"])
            .trim(),
        "",
        "a pane-local read must exclude the {scope:?} tag"
    );
}

fn retain_dead(f: &Fixture, pane: &str) {
    f.tmux_text(&["send-keys", "-t", pane, "exit", "Enter"]);
    support::wait_until("pane retained dead", Duration::from_secs(5), || {
        f.tmux_text(&["display-message", "-p", "-t", pane, "#{pane_dead}"])
            .trim()
            == "1"
    });
}

fn pane_closed(f: &Fixture, idx: usize) -> bool {
    f.live()
        .is_some_and(|s| s.members[idx].exit_reason == Some(SwarmExitReason::PaneClosed))
}

/// An untagged dead pane must not count as a member's closed pane just
/// because a server, session or window option carries the swarm ID.
fn inherited_tag_does_not_close_untagged_member(scope: Forged) {
    if !require_tmux() {
        return;
    }
    {
        let f = Fixture::new();
        f.install_hooks();
        let run = f
            .start(&["claude-code".into(), "claude-code".into()], &f.env())
            .unwrap();
        super::add::joined(&f, 3);
        let forged = &run.members[1].pane_id;
        forge_tag(&f, forged, &run.swarm_id, scope);
        retain_dead(&f, forged);
        retain_dead(&f, &run.members[2].pane_id);
        support::wait_until(
            "tagged member closure confirms a watcher pass checked every member, including the forged pane",
            Duration::from_secs(5),
            || pane_closed(&f, 2),
        );
        assert!(
            !pane_closed(&f, 1),
            "{scope:?}: inherited tag closed a member"
        );
        let brief = prompt(&f, &run, "after-forgery");
        assert!(
            !brief.contains(&format!("{} left the swarm", run.members[1].name)),
            "{scope:?}: {brief}"
        );
    }
}

#[test]
fn global_swarm_tag_does_not_close_an_untagged_member() {
    inherited_tag_does_not_close_untagged_member(Forged::Global);
}

#[test]
fn session_swarm_tag_does_not_close_an_untagged_member() {
    inherited_tag_does_not_close_untagged_member(Forged::Session);
}

#[test]
fn window_swarm_tag_does_not_close_an_untagged_member() {
    inherited_tag_does_not_close_untagged_member(Forged::Window);
}

/// The watcher acts only from a control pane that carries the tag itself.
#[test]
fn inherited_swarm_tag_does_not_confirm_the_control_pane() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let trace = f.base.join("tmux.log");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
        trace.display(),
        f.base.join("tools/tmux").display()
    );
    let wrapper = f.tmux_stub_path();
    fs::write(&wrapper, script).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let run = f.start(&["claude-code".into()], &f.env()).unwrap();
    super::add::joined(&f, 2);
    forge_tag(&f, &run.control_pane, &run.swarm_id, Forged::Global);
    retain_dead(&f, &run.members[1].pane_id);
    let listing_that_starts_each_pass = format!("list-panes -s -t {} -F", run.control_pane);
    let passes = || {
        fs::read_to_string(&trace)
            .unwrap_or_default()
            .matches(&listing_that_starts_each_pass)
            .count()
    };
    let seen = passes();
    support::wait_until(
        "two pass starts after pane death ensure one complete watcher check",
        Duration::from_secs(5),
        || passes() >= seen + 2,
    );
    assert!(
        !pane_closed(&f, 1),
        "inherited tag confirmed the control pane"
    );
    f.tmux_text(&[
        "set-option",
        "-p",
        "-t",
        &run.control_pane,
        "@langspan-swarm",
        &run.swarm_id,
    ]);
    support::wait_until(
        "restoring the control pane’s local tag reports the same retained pane closed",
        Duration::from_secs(5),
        || pane_closed(&f, 1),
    );
}

#[derive(Clone, Copy)]
enum ExitOrder {
    PromptBeforeClosure,
    SessionEndFirst,
    PaneClosureFirst,
}

fn check_exit_notice(order: ExitOrder) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let run = f.start(&["claude-code".into()], &f.env()).unwrap();
    super::add::joined(&f, 2);
    let member = &run.members[1];
    let session_end = || {
        let mut command =
            support::hook_command(&f.state(), "claude-code", &f.workspace(), &f.root(), &[]);
        support::in_home(&mut command, &f.home())
            .env("PATH", f.path())
            .env("LANGSPAN_SWARM", &run.swarm_id);
        let mut body: Value = serde_json::from_str(&f.event_template("session-end")).unwrap();
        body["session_id"] = member.session_id.trim_start_matches("claude-code.").into();
        let out = support::hook_output(&mut command, &body);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("session_ended"),
            "{out:?}"
        );
    };
    let close = || {
        f.tmux_text(&["kill-pane", "-t", &member.pane_id]);
        support::wait_until(
            "watcher observed pane closure",
            Duration::from_secs(5),
            || {
                f.live()
                    .is_some_and(|s| s.members[1].exit_reason == Some(SwarmExitReason::PaneClosed))
            },
        );
    };
    let first_prompt = || {
        let text = prompt(&f, &run, "after-exit");
        assert_eq!(
            text.matches("claude-2 left the swarm").count(),
            1,
            "{text:?}"
        );
    };
    match order {
        ExitOrder::PromptBeforeClosure => {
            session_end();
            first_prompt();
            close();
        }
        ExitOrder::SessionEndFirst => {
            session_end();
            close();
            first_prompt();
        }
        ExitOrder::PaneClosureFirst => {
            close();
            session_end();
            first_prompt();
        }
    }
    assert!(!prompt(&f, &run, "after-both").contains("claude-2 left the swarm"));
}

#[test]
fn exit_notice_before_the_watcher_observes_closure() {
    check_exit_notice(ExitOrder::PromptBeforeClosure);
}

#[test]
fn exit_notice_after_session_end_then_pane_closure() {
    check_exit_notice(ExitOrder::SessionEndFirst);
}

#[test]
fn exit_notice_after_pane_closure_then_session_end() {
    check_exit_notice(ExitOrder::PaneClosureFirst);
}
