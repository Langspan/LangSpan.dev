use super::*;
use ratatui::backend::TestBackend;
#[cfg(unix)]
use std::process::Command;
fn press(view: &mut View, key: KeyCode) -> bool {
    view.key(KeyEvent::new(key, KeyModifiers::NONE))
}

fn screen(view: &mut View, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| view.draw(f)).unwrap();
    let buf = terminal.backend().buffer();
    buf.content().iter().map(|c| c.symbol()).collect()
}

#[test]
fn failed_window_title_job_is_silent() {
    let state = std::env::current_exe().unwrap();
    let (jobs, notices) = swarm::worker(state).unwrap();
    jobs.send(swarm::Job::Flag {
        swarm_id: "unavailable".into(),
        name: "LangSpan".into(),
        title: "LangSpan".into(),
    })
    .unwrap();
    drop(jobs);
    let lines: Vec<_> = notices.into_iter().map(|(line, _)| line).collect();
    assert!(lines.is_empty(), "visible notices: {lines:?}");
}

#[cfg(unix)]
#[test]
fn start_picker_offers_codex_and_agy_for_member_and_lead() {
    let mut view = View::default();
    press(&mut view, KeyCode::Char('n'));
    press(&mut view, KeyCode::Right);
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Char(' '));
    assert!(screen(&mut view, 80, 24).contains("Member 1: Codex"));
    press(&mut view, KeyCode::Char(' '));
    assert!(screen(&mut view, 80, 24).contains("Member 1: Antigravity"));
    press(&mut view, KeyCode::Up);
    press(&mut view, KeyCode::Char(' '));
    assert!(screen(&mut view, 80, 24).contains("Lead: Codex"));
    press(&mut view, KeyCode::Char(' '));
    assert!(screen(&mut view, 80, 24).contains("Lead: Antigravity"));
    assert!(press(&mut view, KeyCode::Enter));
    let Some(choice) = view.destination else {
        panic!("Missing swarm choice")
    };
    let mut cmd = Command::new("langspan");
    start::command(&mut cmd, Path::new("state"), &choice, &view.start_goal);
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        [
            "--state-dir",
            "state",
            "swarm",
            "start",
            "--lead",
            "antigravity",
            "--with",
            "antigravity,claude-code"
        ]
    );
}

#[test]
#[cfg(unix)]
fn a_fresh_start_submits_only_its_edited_goal() {
    let mut view = View::default();
    press(&mut view, KeyCode::Char('n'));
    press(&mut view, KeyCode::Char('x'));
    press(&mut view, KeyCode::Esc);
    press(&mut view, KeyCode::Char('n'));
    for c in "ship the feature q+-é".chars() {
        assert!(!press(&mut view, KeyCode::Char(c)));
    }
    press(&mut view, KeyCode::Backspace);
    assert!(press(&mut view, KeyCode::Enter));
    let mut cmd = std::process::Command::new("langspan");
    start::command(
        &mut cmd,
        Path::new("state"),
        &view.destination.unwrap(),
        &view.start_goal,
    );
    let args: Vec<_> = cmd.get_args().collect();
    assert_eq!(&args[args.len() - 2..], ["--goal", "ship the feature q+-"]);
}

#[test]
#[cfg(unix)]
fn the_goal_row_says_it_takes_typing_and_member_rows_keep_q_plus_minus() {
    let mut view = View::default();
    press(&mut view, KeyCode::Char('n'));
    let text = screen(&mut view, 80, 24);
    assert!(
        text.contains("Goal: type a goal · ↓ members · Esc back"),
        "{text}"
    );
    assert!(!press(&mut view, KeyCode::Char('+')));
    assert!(!screen(&mut view, 80, 24).contains("Member 2:"));
    let typed = screen(&mut view, 80, 24);
    assert!(
        typed.contains("› Goal: +") && !typed.contains("type a goal"),
        "{typed}"
    );
    press(&mut view, KeyCode::Backspace);
    press(&mut view, KeyCode::Down);
    assert!(!screen(&mut view, 80, 24).contains("type a goal"));
    press(&mut view, KeyCode::Char('+'));
    assert!(screen(&mut view, 80, 24).contains("Member 2:"));
    press(&mut view, KeyCode::Char('-'));
    assert!(!screen(&mut view, 80, 24).contains("Member 2:"));
    assert!(press(&mut view, KeyCode::Char('q')));
    assert!(view.destination.is_none() && view.start_goal.is_empty());
}

#[test]
#[cfg(unix)]
fn the_start_key_keeps_the_install_command_on_screen_when_tmux_is_missing() {
    let mut view = View {
        tmux_error: Some("Install tmux: brew install tmux".into()),
        last_swarm: crate::swarm::Choice {
            with: vec!["claude-code".into(); 2],
            ..Default::default()
        },
        ..View::default()
    };

    press(&mut view, KeyCode::Char('n'));
    assert!(screen(&mut view, 80, 24).contains("brew install tmux"));
    assert!(!press(&mut view, KeyCode::Enter));
    assert!(view.destination.is_none());
    press(&mut view, KeyCode::Esc);
    view.tmux_error = None;
    press(&mut view, KeyCode::Char('n'));
    let text = screen(&mut view, 80, 24);
    assert!(text.contains("Member 2: Claude Code") && !text.contains("Member 3:"));
}

#[cfg(unix)]
#[test]
fn picker_caps_members_and_cancels_before_launch() {
    let mut view = View::default();
    press(&mut view, KeyCode::Char('n'));
    for _ in 0..6 {
        press(&mut view, KeyCode::Right);
    }
    let text = screen(&mut view, 40, 16);
    assert!(text.contains("Member 3: Claude Code") && !text.contains("Member 4:"));
    assert!(text.contains("How far: until checks pass"), "{text}");
    assert!(!press(&mut view, KeyCode::Esc));
    assert!(view.destination.is_none());
}
mod control_pane {
    use super::*;
    use crate::dashboard::terminal::{SwarmLane, SwarmLive, swarms};
    use langspan_core::{Command, Outcome, State, SwarmMemberState, WaitKind, apply, decide};
    use serde_json::{Value, json};
    use swarm::Job;

    /// A core state from wire commands, as the coordinator would decide them.
    struct Core(State);

    impl Core {
        fn send(&mut self, command: Value, now: u64) -> Outcome {
            let command: Command = serde_json::from_value(command).unwrap();
            let decision = decide(&self.0, &command, "req", now);
            for event in &decision.events {
                apply(&mut self.0, event).unwrap();
            }
            decision.outcome
        }

        /// A swarm of `count` members in workspace `w`; the first `joined` join.
        fn swarm(count: usize, joined: usize) -> Self {
            let mut core = Self(State::default());
            core.send(
                json!({"op":"workspace_register","workspace_id":"w","root":"/work/w"}),
                0,
            );
            let members: Vec<_> = (1..=count)
                .map(|n| {
                    json!({"name":format!("claude-{n}"),"host":"claude-code",
                    "session_id":format!("claude-code.agent{n}"),"lead":n==1})
                })
                .collect();
            core.send(
                json!({"op":"swarm_start","swarm_id":"s1","workspace_id":"w","members":members}),
                1,
            );
            for n in 1..=count {
                core.send(
                    json!({"op":"observe_swarm","swarm_id":"s1","step":{"step":"started",
                    "member":format!("claude-{n}"),"pane_id":format!("%{n}"),"pid":n}}),
                    2,
                );
                if n <= joined {
                    core.send(
                        json!({"op":"session_register","workspace_id":"w",
                        "session_id":format!("claude-code.agent{n}")}),
                        3,
                    );
                    core.send(
                        json!({"op":"swarm_attach","swarm_id":"s1",
                        "session_id":format!("claude-code.agent{n}")}),
                        4,
                    );
                }
            }
            core
        }

        fn wait(&mut self, n: usize, kind: &str, now: u64) {
            self.send(
                json!({"op":"observe_session_waiting",
                "session_id":format!("claude-code.agent{n}"),"waiting":kind}),
                now,
            );
        }

        fn live(&mut self, now: u64) -> Live {
            let Outcome::Dashboard { dashboard } = self.send(json!({"op":"dashboard"}), now) else {
                panic!("expected a dashboard");
            };
            Live {
                swarms: swarms(&dashboard, Some("s1")),
                ..Live::default()
            }
        }
    }

    fn control(live: Live) -> View {
        let mut view = View::default();
        view.update(Ok(live));

        view
    }

    #[test]
    fn header_counts_the_working_member_in_the_list() {
        let mut view = control(Core::swarm(1, 1).live(5));
        let text = screen(&mut view, 80, 16);
        assert!(text.contains("claude-1  lead   ● working"), "{text}");
        assert_eq!(view.title(), "LangSpan · 1 working");
        assert!(
            text.chars()
                .take(80)
                .collect::<String>()
                .contains("1 working")
        );
    }

    #[test]
    fn joined_antigravity_activity_counts_toward_working() {
        let mut joined = lane(1, "agy-1".into(), None);
        joined.session_id = "antigravity.agent1".into();
        joined.activity = Some("last activity 5s ago".into());
        let mut idle = lane(2, "agy-2".into(), Some(WaitKind::Idle));
        idle.session_id = "antigravity.agent2".into();
        idle.activity = Some("last activity 1m ago".into());
        let live = Live {
            swarms: vec![SwarmLive {
                swarm_id: "s1".into(),
                members: vec![joined, idle],
                waiting: Some(1),
                ..SwarmLive::default()
            }],
            ..Live::default()
        };
        assert_eq!(live.working(), 1);
        let mut view = control(live);
        let text = screen(&mut view, 100, 16);
        assert!(text.contains("● last activity 5s ago"), "{text}");
        assert!(text.contains("◇ idle at its input"), "{text}");
        assert!(!text.contains("last activity 1m ago"), "{text}");
        assert_eq!(
            view.title(),
            "LangSpan · ⚑ agy-2 waiting: idle at its input · 1 working"
        );
        assert!(
            text.chars()
                .take(100)
                .collect::<String>()
                .contains("1 working"),
            "{text}"
        );
    }

    #[test]
    fn pause_holds_updates_and_space_resumes_at_the_latest_snapshot() {
        let mut view = control(Core::swarm(1, 1).live(5));
        press(&mut view, KeyCode::Char('p'));
        view.update(Ok(Core::swarm(2, 2).live(5)));
        view.update(Ok(Core::swarm(3, 3).live(5)));
        assert_eq!(view.status(Instant::now()), "Paused · 2 updates waiting");
        assert_eq!(view.picks().len(), 1);

        press(&mut view, KeyCode::Char(' '));
        assert_eq!(view.status(Instant::now()), "Up to date");
        assert_eq!(view.picks().len(), 3);
        press(&mut view, KeyCode::Char(' '));
        assert_eq!(view.status(Instant::now()), "Paused · 0 updates waiting");
    }

    #[test]
    fn selection_follows_the_member_and_survives_a_failed_refresh() {
        let mut live = Core::swarm(3, 3).live(5);
        let mut view = control(live.clone());
        press(&mut view, KeyCode::Down);
        live.swarms[0].members.swap(1, 2);
        view.update(Ok(live));
        assert_eq!(view.selection, 2);
        view.update(Err("connection lost".into()));
        assert_eq!(
            view.pick_session(view.selection).as_deref(),
            Some("claude-code.agent2")
        );
        assert_eq!(
            view.status(view.updated.unwrap()),
            "Stale · last updated 0s ago · connection lost"
        );
    }

    #[test]
    fn copy_keys_choose_session_or_details_and_mouse_capture_toggles() {
        let mut view = View::new(Tones::default(), false);
        view.update(Ok(Core::swarm(1, 1).live(5)));
        for key in ['y', 'Y', 'm', 'm'] {
            press(&mut view, KeyCode::Char(key));
        }
        assert_eq!(
            view.effects,
            [
                Effect::Copy("claude-code.agent1".into()),
                Effect::Copy(
                    "claude-1\nlead · working\nSession claude-code.agent1\nSwarm s1".into()
                ),
                Effect::Mouse(false),
                Effect::Mouse(true),
            ]
        );
    }

    #[test]
    fn mouse_selects_visible_rows_opens_them_and_scrolls() {
        use crate::dashboard::terminal::Outside;
        let mut live = Core::swarm(2, 2).live(5);
        live.swarms[0].outside.push(Outside {
            session_id: "codex.other".into(),
            label: "outside worker".into(),
        });
        let mut view = control(live);
        let text = screen(&mut view, 120, 24);
        let row = |label: &str| {
            text.chars()
                .collect::<Vec<_>>()
                .chunks(120)
                .position(|line| line.iter().collect::<String>().contains(label))
                .unwrap() as u16
        };
        let mouse = |kind, row| MouseEvent {
            kind,
            column: 5,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let click = |row| mouse(MouseEventKind::Down(MouseButton::Left), row);
        let member = row("claude-2");
        view.mouse_event(click(member));
        assert_eq!(view.selection, 1);
        assert!(view.effects.is_empty());
        view.mouse_event(click(member));
        assert!(matches!(&jobs(&mut view)[..], [Job::Focus { pane_id, .. }] if pane_id == "%2"));

        let outside = row("outside worker");
        view.mouse_event(click(outside));
        assert_eq!(view.selection, 2);
        assert!(matches!(view.mode, Mode::Browse));
        view.mouse_event(click(outside));
        assert!(matches!(&view.mode, Mode::Details(_, Some(id)) if id == "codex.other"));
        view.mouse_event(click(0));
        assert!(matches!(view.mode, Mode::Browse));
        view.mouse_event(mouse(MouseEventKind::ScrollUp, outside));
        assert_eq!(view.selection, 1);
        view.mouse_event(mouse(MouseEventKind::ScrollDown, outside));
        assert_eq!(view.selection, 2);
    }

    fn jobs(view: &mut View) -> Vec<Job> {
        std::mem::take(&mut view.effects)
            .into_iter()
            .filter_map(|e| match e {
                Effect::Pane(job) => Some(job),
                _ => None,
            })
            .collect()
    }

    fn typed(view: &mut View, text: &str) {
        for c in text.chars() {
            press(view, KeyCode::Char(c));
        }
    }

    #[test]
    fn a_five_line_control_pane_names_the_waiting_member_and_jump_key() {
        let mut core = Core::swarm(2, 2);
        core.wait(2, "permission", 20);
        let mut view = control(core.live(30));
        let text = screen(&mut view, 80, 5);
        assert!(
            text.contains("claude-2 is waiting on you: permission prompt"),
            "{text}"
        );
        assert!(text.contains("w goes there"));
    }

    #[test]
    fn a_permission_prompt_outranks_an_idle_worker_and_the_jump_key_reaches_it() {
        let mut core = Core::swarm(3, 3);
        core.wait(2, "idle", 10);
        core.wait(3, "permission", 20);
        let mut view = control(core.live(30));
        let text = screen(&mut view, 100, 16);
        assert!(
            text.contains("⚑ claude-3 is waiting on you: permission prompt"),
            "{text}"
        );
        let at = |name| text.find(name).unwrap();
        assert!(at("claude-1  lead") < at("claude-2  agent"), "{text}");
        assert!(text.contains("◇ idle at its input"), "{text}");
        assert!(text.contains("⚑ waiting: permission prompt"), "{text}");
        assert_eq!(
            view.title(),
            "LangSpan · ⚑ claude-3 waiting: permission prompt · 1 working"
        );
        press(&mut view, KeyCode::Char('w'));
        assert_eq!(
            jobs(&mut view),
            [Job::Focus {
                swarm_id: "s1".into(),
                pane_id: "%3".into(),
                name: "claude-3".into()
            }]
        );
        press(&mut view, KeyCode::Enter);
        assert!(matches!(&jobs(&mut view)[..], [Job::Focus { pane_id, .. }] if pane_id == "%1"));
        core.send(json!({"op":"observe_session_waiting","session_id":"claude-code.agent3","waiting":null}), 40);
        view.update(Ok(core.live(41)));
        assert_eq!(
            view.waiting_title(),
            Some(("claude-2", "idle at its input"))
        );
    }

    #[test]
    fn unjoined_agy_names_the_loaded_hook_list() {
        let mut live = Core::swarm(2, 1).live(20_003);
        let member = &mut live.swarms[0].members[1];
        member.session_id = "antigravity.reserved".into();
        member.name = "agy-2".into();
        let text = screen(&mut control(live), 150, 16);
        assert!(text.contains("agy-2 hasn't joined. Its project hooks may not be loaded. Check /hooks for the langspan-project group."), "{text}");
    }

    #[test]
    fn a_member_that_has_not_joined_after_twenty_seconds_is_flagged_with_why() {
        let mut core = Core::swarm(2, 1);
        let mut view = control(core.live(10_000));
        assert!(view.waiting().is_none());
        assert!(screen(&mut view, 120, 16).contains("◌ starting"));
        view.update(Ok(core.live(20_003)));
        let text = screen(&mut view, 140, 16);
        assert!(
            text.contains(
                "claude-2 hasn't joined; it may be asking you to trust this folder or to sign in."
            ),
            "{text}"
        );
        assert!(text.contains("⚑ hasn't joined"), "{text}");
        assert_eq!(view.waiting_title(), Some(("claude-2", "not joined")));
    }

    #[test]
    fn m_messages_one_member_or_all_and_x_stops_only_after_asking() {
        let mut core = Core::swarm(3, 2);
        let mut view = control(core.live(5));
        press(&mut view, KeyCode::Down);
        press(&mut view, KeyCode::Char('M'));
        typed(&mut view, "use the new handler, q included");
        assert!(
            matches!(view.mode, Mode::Message(..)),
            "q must type, not quit"
        );
        assert!(screen(&mut view, 100, 16).contains("To claude-2:"));
        press(&mut view, KeyCode::Enter);
        assert_eq!(
            jobs(&mut view),
            [Job::Message {
                workspace_id: "w".into(),
                to: vec![("claude-code.agent2".into(), "claude-2".into())],
                text: "use the new handler, q included".into(),
            }]
        );
        press(&mut view, KeyCode::Char('M'));
        press(&mut view, KeyCode::Tab);
        typed(&mut view, "rebase now");
        press(&mut view, KeyCode::Enter);
        let [Job::Message { to, .. }] = &jobs(&mut view)[..] else {
            panic!("expected one message job");
        };
        assert_eq!(to.len(), 2);
        press(&mut view, KeyCode::Char('M'));
        typed(&mut view, "never mind");
        press(&mut view, KeyCode::Esc);
        assert!(matches!(view.mode, Mode::Browse) && jobs(&mut view).is_empty());

        press(&mut view, KeyCode::Char('X'));
        assert!(screen(&mut view, 100, 16).contains("Stop the swarm and close its 3 agent panes?"));
        press(&mut view, KeyCode::Esc);
        assert!(jobs(&mut view).is_empty());
        press(&mut view, KeyCode::Char('X'));
        press(&mut view, KeyCode::Char('y'));
        assert_eq!(
            jobs(&mut view),
            [Job::Stop {
                workspace_id: "w".into(),
                swarm_id: "s1".into()
            }]
        );
    }

    #[test]
    fn stop_confirms_the_selected_run_even_when_rows_reorder() {
        let mut live = Core::swarm(1, 1).live(5);
        let mut other = live.swarms[0].clone();
        other.swarm_id = "other".into();
        other.members[0].session_id = "codex.other".into();
        live.swarms.push(other);
        let mut view = control(live.clone());
        press(&mut view, KeyCode::Down);
        press(&mut view, KeyCode::Char('X'));
        live.swarms[0].members.clear();
        view.update(Ok(live));
        press(&mut view, KeyCode::Char('y'));
        assert!(
            matches!(&jobs(&mut view)[..], [Job::Stop { swarm_id, .. }] if swarm_id == "other")
        );
    }

    #[test]
    fn end_requires_confirmation_and_leaves_the_panes_open() {
        let mut view = control(Core::swarm(2, 2).live(5));
        press(&mut view, KeyCode::Char('E'));
        assert!(screen(&mut view, 80, 12).contains("End run for review?"));
        press(&mut view, KeyCode::Esc);
        assert!(jobs(&mut view).is_empty());
        press(&mut view, KeyCode::End);
        press(&mut view, KeyCode::Char('y'));
        assert_eq!(
            jobs(&mut view),
            [Job::End {
                swarm_id: "s1".into()
            }]
        );
    }

    #[test]
    fn escape_during_a_notice_acts_at_once() {
        let mut core = Core::swarm(1, 1);
        let mut view = control(core.live(5));
        press(&mut view, KeyCode::Char('w'));
        assert!(!view.notices.is_empty());
        press(&mut view, KeyCode::Char('M'));
        press(&mut view, KeyCode::Esc);
        assert!(matches!(view.mode, Mode::Browse));
        press(&mut view, KeyCode::Esc);
        assert!(view.notices.is_empty());
    }

    #[test]
    fn inferred_permission_names_the_uncertainty_and_jumps_to_the_pane() {
        let mut core = Core::swarm(2, 1);
        let mut snapshot =
            serde_json::to_value(langspan_core::SnapshotRecord::of(&core.0)).unwrap();
        let agy = &mut snapshot["state"]["swarms"]["s1"]["members"][1];
        agy["name"] = "agy-2".into();
        agy["host"] = "antigravity".into();
        agy["session_id"] = "antigravity.reserved".into();
        core.0 = serde_json::from_value::<langspan_core::SnapshotRecord>(snapshot)
            .unwrap()
            .into_state();
        let mut view = control(core.live(22_000));
        assert_eq!(view.waiting_title(), Some(("agy-2", "not joined")));
        let session = "antigravity.agent";
        core.send(
            json!({"op":"session_register","workspace_id":"w","session_id":session}),
            22_001,
        );
        core.send(
            json!({"op":"swarm_attach","swarm_id":"s1","member":"agy-2","pane_id":"%2",
            "session_id":session, "join_event":"SessionStart"}),
            22_002,
        );
        core.send(json!({"op":"session_seen","session_id":session}), 23_000);
        core.send(
            json!({"op":"observe_session_waiting","session_id":session,"waiting":"idle"}),
            24_000,
        );
        view.update(Ok(core.live(28_000)));
        let activity = screen(&mut view, 100, 16);
        assert!(activity.contains("last activity 5s ago"), "{activity}");
        assert!(view.waiting_title().is_none(), "{activity}");
        assert_eq!(view.title(), "LangSpan · 2 working");
        let header: String = activity.chars().take(100).collect();
        assert!(header.contains("2 working"), "{header}");
        core.send(
            json!({"op":"observe_session_waiting","session_id":session,
            "waiting":"permission","wait_source":"inferred"}),
            29_000,
        );
        view.update(Ok(core.live(30_000)));
        let text = screen(&mut view, 100, 16);
        assert!(
            text.contains("may be asking you") && text.contains("inferred"),
            "{text}"
        );
        press(&mut view, KeyCode::Char('w'));
        assert!(matches!(&jobs(&mut view)[..], [Job::Focus { pane_id, .. }] if pane_id == "%2"));
    }

    fn lane(n: usize, name: String, wait: Option<WaitKind>) -> SwarmLane {
        SwarmLane {
            name,
            session_id: format!("claude-code.agent{n}"),
            lead: n == 1,
            state: SwarmMemberState::Joined,
            pane_id: Some(format!("%{n}")),
            wait,
            inferred: false,
            activity: None,
            work: Some("Editing src/auth/session.ts".into()),
        }
    }

    #[test]
    fn ended_lanes_keep_the_reason_and_members_at_forty_columns() {
        let mut view = View {
            animate: false,
            ..View::default()
        };
        view.update(Ok(Live {
            swarms: vec![SwarmLive {
                swarm_id: "s1".into(),
                ended: Some(langspan_core::SwarmEnd {
                    reason: langspan_core::SwarmExitReason::LeadEnded,
                    at: langspan_core::Stamp {
                        generation: 1,
                        at_ms: 3,
                    },
                    summary: Some("Review the parser".into()),
                }),
                members: vec![
                    lane(1, "claude-1".into(), None),
                    lane(2, "claude-2".into(), None),
                ],
                ..SwarmLive::default()
            }],
            ..Live::default()
        }));

        let text = screen(&mut view, 40, 24);
        for fact in [
            "Run ended: lead_ended",
            "Lead summary: Review the parser",
            "claude-1",
            "claude-2",
            "open for review",
        ] {
            assert!(text.contains(fact), "{text}");
        }
    }

    #[test]
    fn the_worst_cases_stay_legible_in_words_and_ember_never_covers_a_lane() {
        let long = "c".repeat(90);
        let cases: Vec<(&str, Vec<SwarmLive>)> = vec![
            ("no swarm", vec![]),
            (
                "no members",
                vec![SwarmLive {
                    swarm_id: "s1".into(),
                    ..SwarmLive::default()
                }],
            ),
            (
                "one",
                vec![SwarmLive {
                    swarm_id: "s1".into(),
                    members: vec![lane(1, "claude-1".into(), None)],
                    ..SwarmLive::default()
                }],
            ),
            (
                "four, one long",
                vec![SwarmLive {
                    swarm_id: "s1".into(),
                    members: (1..=4)
                        .map(|n| {
                            let name = if n == 4 {
                                long.clone()
                            } else {
                                format!("claude-{n}")
                            };
                            lane(n, name, (n == 4).then_some(WaitKind::Permission))
                        })
                        .collect(),
                    waiting: Some(3),
                    ..SwarmLive::default()
                }],
            ),
        ];
        for (case, swarms) in cases {
            for depth in [theme::Depth::None, theme::Depth::True] {
                let mut view = View::new(Tones::new(depth, false), false);
                view.update(Ok(Live {
                    swarms: swarms.clone(),
                    ..Live::default()
                }));

                for (width, height) in [(40, 12), (80, 10), (140, 16)] {
                    let text = screen(&mut view, width, height);
                    let rows: Vec<String> = text
                        .chars()
                        .collect::<Vec<_>>()
                        .chunks(usize::from(width))
                        .map(|r| r.iter().collect())
                        .collect();
                    let said = format!("{case} {depth:?} {width}x{height}:\n{}", rows.join("\n"));
                    match case {
                        "no swarm" => assert!(text.contains("No swarm is running"), "{said}"),
                        "no members" => assert!(text.contains("No members yet"), "{said}"),
                        _ => assert!(text.contains("claude-1"), "{said}"),
                    }
                    if case == "four, one long" {
                        assert!(text.contains("⚑ cccc"), "{said}");
                        if height > 10 {
                            let word = if width >= 80 {
                                "⚑ waiting: permission prompt"
                            } else {
                                "⚑ permission"
                            };
                            assert!(text.contains(word), "{said}");
                            assert_eq!(text.matches("● working").count(), 3, "{said}");
                        }
                    }
                    for row in rows
                        .iter()
                        .filter(|r| r.contains("claude-") || r.contains("cccc"))
                    {
                        let words = row.rfind(|c: char| c.is_alphanumeric()).unwrap_or(0);
                        let ember = row.find(['█', '▀', '▄']).unwrap_or(usize::MAX);
                        assert!(words < ember, "{said}");
                    }
                }
            }
        }
        let mut view = View::default();
        view.update(Ok(Live {
            swarms: vec![SwarmLive {
                swarm_id: "s1".into(),
                members: vec![lane(1, "claude-1".into(), None)],
                ..SwarmLive::default()
            }],
            ..Live::default()
        }));

        view.update(Err("coordination unavailable".into()));
        let text = screen(&mut view, 140, 12);
        assert!(
            text.contains("claude-1") && text.contains("stale"),
            "{text}"
        );
        let mut never = View::default();
        never.update(Err("coordination unavailable".into()));

        assert!(screen(&mut never, 40, 12).contains("not reachable"));
    }
}
