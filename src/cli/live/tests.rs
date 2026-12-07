use super::*;
use crate::dashboard::steps::{Card, Lane, Step};
use draw::wrap_details;
use ratatui::backend::TestBackend;
use ratatui::text::Line;

fn snapshot(holders: &[(&str, &str)]) -> Live {
    Live {
        active_agents: 2,
        held_writes: holders
            .iter()
            .map(|(key, label)| Row::new((*key).to_owned(), (*label).to_owned()))
            .collect(),
        now_ms: 600_000,
        ..Live::default()
    }
}

fn press(view: &mut View, key: KeyCode) -> bool {
    view.key(KeyEvent::new(key, KeyModifiers::NONE))
}

fn screen(view: &mut View, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| view.draw(f)).unwrap();
    let buf = terminal.backend().buffer();
    buf.content().iter().map(|c| c.symbol()).collect()
}

fn inspected(view: &View) -> String {
    match &view.mode {
        Mode::Details(text, _) => text.clone(),
        _ => String::new(),
    }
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
    let Some(Destination::Start(choice)) = view.destination else {
        panic!("Missing swarm choice")
    };
    let mut cmd = Command::new("langspan");
    start::command(&mut cmd, Path::new("state"), &choice);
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

#[cfg(unix)]
#[test]
fn start_a_swarm_from_home_or_palette_and_cancel_before_launch() {
    let mut view = View::default();
    view.update(Ok(Live::default()));
    assert!(screen(&mut view, 80, 24).contains("Start a swarm"));
    assert!(!press(&mut view, KeyCode::Enter));
    assert!(screen(&mut view, 80, 24).contains("Your settings"));
    for _ in 0..6 {
        press(&mut view, KeyCode::Right);
    }
    let text = screen(&mut view, 40, 16);
    assert!(text.contains("Member 3: Claude Code") && !text.contains("Member 4:"));
    assert!(!press(&mut view, KeyCode::Esc));
    assert!(view.destination.is_none());
    press(&mut view, KeyCode::Char('4'));
    press(&mut view, KeyCode::Char(':'));
    for c in "start a swarm".chars() {
        press(&mut view, KeyCode::Char(c));
    }
    press(&mut view, KeyCode::Enter);
    assert!(screen(&mut view, 80, 24).contains("How far: until checks pass"));
    assert!(press(&mut view, KeyCode::Enter));
    assert!(view.destination.is_some());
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
    view.switch(VALUE);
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

#[test]
fn selection_tracks_the_holder_key_across_updates_and_failures() {
    let mut view = View::default();
    view.update(Ok(snapshot(&[("one", "first"), ("two", "second")])));
    press(&mut view, KeyCode::Char('3'));
    press(&mut view, KeyCode::Down);
    view.update(Ok(snapshot(&[("two", "second updated"), ("one", "first")])));
    assert_eq!(view.selection, 0);
    view.update(Err("read failed".into()));
    assert!(view.status(Instant::now()).contains("Stale"));
    press(&mut view, KeyCode::Enter);
    assert!(inspected(&view).starts_with("second updated"));
    press(&mut view, KeyCode::Esc);
    press(&mut view, KeyCode::Char('/'));
    press(&mut view, KeyCode::Char('Q'));
    assert!(view.rows().is_empty());
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Esc);
    assert_eq!(view.rows().len(), 2);
    assert!(press(&mut view, KeyCode::Char('q')));
}

#[test]
fn overview_shows_attention_the_now_line_and_recent_rows_at_eighty_columns() {
    let mut data = snapshot(&[("writer", "guide.txt held by writer")]);
    let row = |key: &str, label: &str| Row::new(key.into(), label.into());
    data.attention.push(row(
        "host codex",
        "Codex has no LangSpan hooks · preview the install: langspan install --hosts codex",
    ));
    data.landing_queue.push(row("ticket", "Queued change"));
    data.blocked_writes.push(row(
        "refusal",
        "guide.txt · held by writer · reviewer refused",
    ));
    data.agents.push(row("writer", "writer · updating guide"));
    data.activity.push(row("recent", "Session started"));
    let mut view = View::default();
    view.update(Ok(data));
    assert_eq!(SECTIONS[view.section], "Overview");
    let text = screen(&mut view, 80, 30);
    for text_ in [
        "Not coordinated",
        "Codex has no LangSpan hooks",
        "⚠ 1 not coordinated",
        "held · 10m",
        "Recent write refusals",
        "held by writer · reviewer refused",
        "Landing queue",
        "Queued change",
        "Agents",
        "updating guide",
        "Recent activity",
        "Session started",
    ] {
        assert!(text.contains(text_), "missing {text_}");
    }
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Enter);
    assert!(inspected(&view).starts_with("Queued change"));
    press(&mut view, KeyCode::Esc);
    press(&mut view, KeyCode::Char('3'));
    assert_eq!(SECTIONS[view.section], "Active holds");
    press(&mut view, KeyCode::Char('0'));
    assert_eq!(SECTIONS[view.section], "Overview");
    press(&mut view, KeyCode::Char('?'));
    assert!(screen(&mut view, 80, 30).contains("Look closer"));
    assert!(press(&mut view, KeyCode::Char('s')));
    assert!(matches!(view.destination, Some(Destination::Setup)));
}

#[test]
fn small_layout_and_grapheme_wrapping_keep_details_accessible() {
    let mut view = View::default();
    view.update(Ok(snapshot(&[("hold", "writer holds src/lib.rs")])));
    for (width, height) in [(12, 3), (26, 7), (80, 24), (112, 24)] {
        let text = screen(&mut view, width, height);
        if width >= 26 {
            assert!(text.contains("writer holds"));
            if width >= 110 {
                assert!(text.contains("Inspector"));
            }
        }
    }
    assert_eq!(
        wrap_details("a界b\ne\u{301}x", 3)
            .iter()
            .map(Line::to_string)
            .collect::<Vec<_>>(),
        ["a界", "b", "e\u{301}x"]
    );
    assert_eq!(
        wrap_details("held by claude-code b0b00000", 14)
            .iter()
            .map(Line::to_string)
            .collect::<Vec<_>>(),
        ["held by", "claude-code", "b0b00000"]
    );
}

#[test]
fn value_section_draws_the_figures_scrolls_and_asks_again_on_r() {
    let mut view = View::default();
    view.update(Ok(snapshot(&[])));
    press(&mut view, KeyCode::Char('8'));
    assert_eq!(SECTIONS[view.section], "Value");
    assert!(screen(&mut view, 80, 24).contains("Reading releases"));
    view.value = Some(value::tests::answer());
    let narrow = screen(&mut view, 80, 24);
    for text in [
        "Value delivery",
        "Value delivered",
        "v0.41.0",
        "Overview  Refusals",
        "read again",
    ] {
        assert!(narrow.contains(text), "missing {text:?}");
    }
    let wide = screen(&mut view, 120, 200);
    for text in [
        "Outcomes",
        "Delivery performance",
        "Work mix",
        "Coordination",
    ] {
        assert!(wide.contains(text), "missing {text:?}");
    }
    press(&mut view, KeyCode::Down);
    screen(&mut view, 80, 24);
    assert_eq!(view.scroll, 1);
    view.value_asked = Some(Instant::now());
    press(&mut view, KeyCode::Char('r'));
    assert!(view.value_asked.is_none());
    assert!(!view.value_open);
    press(&mut view, KeyCode::Char('t'));
    assert!(view.value_open);
    assert!(screen(&mut view, 100, 24).contains("hide tables"));
    view.value_marks = vec![0, 9, 30];
    view.scroll = 2;
    press(&mut view, KeyCode::Char(']'));
    assert_eq!(view.scroll, 9);
    press(&mut view, KeyCode::Char('['));
    assert_eq!(view.scroll, 0);
    press(&mut view, KeyCode::Char('1'));
    assert_eq!((view.section, view.scroll), (1, 0));
}

#[test]
fn a_long_unavailable_reason_leaves_the_title_in_the_header() {
    let mut view = View::default();
    view.update(Err("coordination unavailable at /tmp/a/very/long/state/directory/daemon.sock: connection refused (os error 61)".into()));
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| view.draw(f)).unwrap();
    let header: String = (0..80)
        .map(|x| terminal.backend().buffer()[(x, 0)].symbol().to_owned())
        .collect();
    assert!(header.contains("LangSpan"), "{header}");
    assert!(!header.contains("LangSpan Live"), "{header}");
    assert!(header.contains("✗ coordinator unavailable"), "{header}");
    assert!(header.trim_end().ends_with('…'), "{header}");
}

#[test]
fn a_new_refusal_is_announced_and_marked_unread_and_pause_holds_updates() {
    let mut view = View::default();
    let mut data = snapshot(&[]);
    view.update(Ok(data.clone()));
    assert!(view.notices.is_empty());
    data.blocked_writes.push(Row::new(
        "9".into(),
        "a.rs · codex b refused · held by claude a · conflict".into(),
    ));
    view.update(Ok(data.clone()));
    assert_eq!(view.notices.len(), 1);
    assert!(view.notices[0].text.starts_with("▲ a.rs · codex b refused"));
    assert!(view.unread.contains(&1));
    assert!(screen(&mut view, 120, 30).contains("▲ a.rs"));
    press(&mut view, KeyCode::Char('1'));
    assert!(!view.unread.contains(&1));
    // The same refusal again says nothing new.
    view.update(Ok(data.clone()));
    assert_eq!(view.notices.len(), 1);

    press(&mut view, KeyCode::Char('p'));
    data.held_writes
        .push(Row::new("h".into(), "b.rs · held".into()));
    view.update(Ok(data.clone()));
    view.update(Ok(data));
    assert!(view.data.as_ref().unwrap().held_writes.is_empty());
    assert_eq!(view.status(Instant::now()), "Paused · 2 updates waiting");
    assert!(screen(&mut view, 120, 30).contains("paused · 2 updates waiting"));
    press(&mut view, KeyCode::Char(' '));
    assert_eq!(view.data.as_ref().unwrap().held_writes.len(), 1);
}

#[test]
fn y_copies_the_fix_and_the_inspector_shows_what_the_coordinator_knows() {
    let mut view = View::default();
    let mut data = snapshot(&[]);
    let mut hold = Row::new("h".into(), "src/a.rs · held by codex b · 30s left".into());
    hold.copy = Some("src/a.rs".into());
    hold.at_ms = Some(540_000);
    hold.facts = vec!["Touched by claude a, codex b".into()];
    data.held_writes.push(hold);
    view.update(Ok(data));
    press(&mut view, KeyCode::Char('3'));
    press(&mut view, KeyCode::Char('y'));
    assert_eq!(view.effects, [Effect::Copy("src/a.rs".into())]);
    press(&mut view, KeyCode::Enter);
    let text = inspected(&view);
    for part in [
        "src/a.rs\nheld by codex b",
        "When  00:09:00 UTC · 1m ago",
        "• Touched by claude a, codex b",
        "y copies  src/a.rs",
    ] {
        assert!(text.contains(part), "missing {part:?} in {text}");
    }
    press(&mut view, KeyCode::Char('Y'));
    assert!(matches!(view.effects.last(), Some(Effect::Copy(t)) if t.contains("When")));
    press(&mut view, KeyCode::Esc);
    press(&mut view, KeyCode::Char('m'));
    assert_eq!(view.effects.last(), Some(&Effect::Mouse(true)));
}

#[test]
fn the_palette_finds_sections_rows_and_actions() {
    let mut view = View::default();
    let mut data = snapshot(&[("h", "src/queue.rs · held by codex b")]);
    data.lanes.push(Lane {
        session: "codex.b".into(),
        name: "fix/queue".into(),
        agent: "Codex".into(),
        cards: vec![],
    });
    view.update(Ok(data));
    press(&mut view, KeyCode::Char(':'));
    for c in "lanes".chars() {
        press(&mut view, KeyCode::Char(c));
    }
    assert!(screen(&mut view, 100, 30).contains("Go to Lanes"));
    press(&mut view, KeyCode::Enter);
    assert_eq!(view.section, LANES);
    view.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
    for c in "queue.rs".chars() {
        press(&mut view, KeyCode::Char(c));
    }
    press(&mut view, KeyCode::Enter);
    assert_eq!((view.section, view.selection), (3, 0));
    press(&mut view, KeyCode::Char(':'));
    for c in "pause".chars() {
        press(&mut view, KeyCode::Char(c));
    }
    press(&mut view, KeyCode::Enter);
    assert!(view.paused);
    press(&mut view, KeyCode::Char(':'));
    press(&mut view, KeyCode::Esc);
    assert!(matches!(view.mode, Mode::Browse));
}

#[test]
fn clicks_switch_sections_select_rows_and_open_them() {
    let mut view = View::new(Tones::default(), false);
    view.update(Ok(snapshot(&[
        ("one", "first"),
        ("two", "second · detail"),
    ])));
    screen(&mut view, 120, 30);
    let at = |view: &View, wanted: Hit| {
        let (rect, _) = view.hits.iter().find(|(_, h)| *h == wanted).unwrap();
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        }
    };
    view.mouse_event(at(&view, Hit::Section(3)));
    assert_eq!(view.section, 3);
    screen(&mut view, 120, 30);
    view.mouse_event(at(&view, Hit::Row(1)));
    assert_eq!(view.selection, 1);
    view.mouse_event(at(&view, Hit::Row(1)));
    assert!(inspected(&view).starts_with("second"));
    view.mode = Mode::Browse;
    screen(&mut view, 120, 30);
    view.mouse_event(at(&view, Hit::Key(KeyCode::Char('?'))));
    assert!(matches!(view.mode, Mode::Help));
    // A click on a row under the open key list closes the list and keeps the selection.
    view.mouse_event(at(&view, Hit::Row(0)));
    assert!(matches!(view.mode, Mode::Browse));
    assert_eq!(view.selection, 1);
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    view.mode = Mode::Browse;
    view.mouse_event(wheel);
    assert_eq!(view.selection, 0);
}

#[test]
fn lanes_show_each_sessions_steps_and_zoom() {
    let mut view = View::new(Tones::default(), false);
    let mut data = snapshot(&[]);
    data.lanes.push(Lane {
        session: "codex.b".into(),
        name: "fix/queue".into(),
        agent: "Codex".into(),
        cards: vec![Card {
            step: Step::Edit,
            first_ms: 590_000,
            last_ms: 595_000,
            count: 2,
            paths: vec!["src/queue.rs".into()],
            again: false,
            refusal: None,
            peer: None,
            seq: 4,
        }],
    });
    view.update(Ok(data));
    press(&mut view, KeyCode::Char('5'));
    let text = screen(&mut view, 100, 24);
    for part in ["Lanes · last 30s", "fix/queue", "Edited  src/queue.rs"] {
        assert!(text.contains(part), "missing {part:?}");
    }
    assert_eq!(view.count(LANES), Some(1));
    press(&mut view, KeyCode::Char('+'));
    assert!(screen(&mut view, 100, 24).contains("Lanes · last 1m"));
    press(&mut view, KeyCode::Enter);
    assert!(inspected(&view).starts_with("fix/queue\nCodex · b"));
    press(&mut view, KeyCode::Char('y'));
    assert_eq!(view.effects.last(), Some(&Effect::Copy("codex.b".into())));
}

#[test]
fn a_quiet_overview_is_a_home_screen_with_the_lockup_and_first_steps() {
    let mut view = View::default();
    let mut data = snapshot(&[]);
    data.activity
        .push(Row::new("1".into(), "Booted · #1".into()));
    view.update(Ok(data.clone()));
    assert!(view.rows().is_empty());
    let home = screen(&mut view, 120, 34);
    for part in ["LangSpan", "Nothing needs you", "langspan demo", "▄"] {
        assert!(home.contains(part), "missing {part:?}");
    }
    assert!(!home.contains("Booted"));
    data.agents
        .push(Row::new("a".into(), "claude-code a · active".into()));
    view.update(Ok(data));
    let busy = screen(&mut view, 120, 34);
    assert!(!busy.contains("Nothing needs you"));
    assert!(busy.contains("Booted"));
}

#[test]
fn true_colour_draws_the_rail_and_inspector_as_surfaces_and_marks_the_focused_pane() {
    let tones = theme::Tones::new(theme::Depth::True, false);
    let (surface, focus) = (tones.surface, tones.focus.fg);
    let mut view = View::new(tones, false);
    view.update(Ok(snapshot(&[("one", "a.rs · held by codex b")])));
    press(&mut view, KeyCode::Char('3'));
    let mut terminal = Terminal::new(TestBackend::new(140, 30)).unwrap();
    terminal.draw(|f| view.draw(f)).unwrap();
    let buf = terminal.backend().buffer();
    // The rail, at the left of the body, is filled; the list's corner is warm.
    assert_eq!(buf[(2, 20)].bg, surface.unwrap());
    let corner = (0..140).find(|x| buf[(*x, 1)].symbol() == "╭").unwrap();
    assert_eq!(Some(buf[(corner, 1)].fg), focus);
    // The inspector has no box of its own: one rounded corner on its row.
    let corners = (0..140).filter(|x| buf[(*x, 1)].symbol() == "╭").count();
    assert_eq!(corners, 1);
    let plain = screen(&mut View::default(), 140, 30);
    assert!(plain.contains("╭"));
}

mod ember_poses {
    use super::*;
    use crate::cli::ember::{self, Ink, Light, Mood, Pose};

    fn tips(pose: Pose) -> usize {
        let cells = ember::cells(pose, true);
        let count = |ink: &Option<Ink>| usize::from(*ink == Some(Ink::Tip));
        cells
            .iter()
            .flatten()
            .map(|(_, fg, bg)| count(fg) + count(bg))
            .sum()
    }

    #[test]
    fn each_state_has_its_light_its_word_and_its_pose() {
        let expected = [
            (Mood::Resting, Light::Dim, "Resting"),
            (Mood::Forming, Light::Amber, "Swarm forming"),
            (Mood::Working, Light::Teal, "Working"),
            (Mood::Shipped, Light::Teal, "Shipped"),
            (Mood::Waiting, Light::Amber, "Waiting on you"),
        ];
        for (mood, light, word) in expected {
            assert_eq!((mood.light(), mood.word()), (light, word), "{mood:?}");
        }
        let still = |mood| ember::pose(mood, 0, false);
        // Only waiting raises the sign, drawn in the tips' light above the body.
        assert!(tips(still(Mood::Waiting)) > tips(still(Mood::Resting)));
        for mood in [Mood::Resting, Mood::Forming, Mood::Working, Mood::Shipped] {
            assert_eq!(tips(still(mood)), tips(still(Mood::Resting)), "{mood:?}");
        }
        // A blink closes the eye, and changes nothing else.
        let open = still(Mood::Working);
        let shut = ember::cells(
            Pose {
                blink: true,
                ..open
            },
            true,
        );
        let changed: Vec<(usize, usize)> = ember::cells(open, true)
            .iter()
            .zip(&shut)
            .enumerate()
            .flat_map(|(y, (a, b))| {
                (0..a.len())
                    .filter(move |x| a[*x] != b[*x])
                    .map(move |x| (x, y))
            })
            .collect();
        assert!(!changed.is_empty());
        assert!(changed.iter().all(|(x, _)| *x == 13), "{changed:?}");
        // A hop lifts Ember a cell: its legs leave the bottom row.
        let hop = Pose {
            hop: true,
            ..still(Mood::Shipped)
        };
        let bottom = |pose| {
            ember::cells(pose, true)[5]
                .iter()
                .filter(|c| c.0 != ' ')
                .count()
        };
        assert!(bottom(still(Mood::Shipped)) > 0);
        assert_eq!(bottom(hop), 0);
    }

    #[test]
    fn motion_is_a_blink_and_a_hop_and_still_without_animation() {
        let times = (0..30_000).step_by(10);
        for mood in Mood::ALL {
            for at in times.clone() {
                let pose = ember::pose(mood, at, false);
                assert!(!pose.blink && !pose.hop, "{mood:?} at {at} ms moved");
            }
        }
        let moved =
            |mood, f: fn(Pose) -> bool| times.clone().any(|at| f(ember::pose(mood, at, true)));
        assert!(moved(Mood::Resting, |p| p.blink));
        assert!(moved(Mood::Working, |p| p.blink));
        assert!(moved(Mood::Shipped, |p| p.hop));
        assert!(ember::pose(Mood::Shipped, 0, true).hop);
        assert!(!ember::pose(Mood::Shipped, 2_000, true).hop);
        for mood in [Mood::Resting, Mood::Forming, Mood::Working] {
            assert!(!moved(mood, |p| p.hop), "{mood:?} hopped");
        }
        // Waiting on the owner stops Ember, so the stop reads.
        assert!(!moved(Mood::Waiting, |p| p.blink || p.hop));
        // The home screen draws the still pose under LANGSPAN_NO_ANIMATION.
        let mut view = View::new(theme::Tones::new(theme::Depth::True, false), false);
        view.update(Ok(snapshot(&[])));
        let first = screen(&mut view, 100, 30);
        assert!(first.contains("Resting"), "{first}");
        for _ in 0..40 {
            assert_eq!(screen(&mut view, 100, 30), first);
        }
    }

    #[test]
    fn a_monochrome_terminal_shows_ember_as_text_and_the_state_in_words() {
        let plain = theme::Tones::default();
        for mood in Mood::ALL {
            let pose = ember::pose(mood, 0, false);
            assert!(
                ember::cells(pose, false)
                    .iter()
                    .flatten()
                    .all(|(_, fg, bg)| bg.is_none() && fg.is_none_or(|ink| ink == Ink::Text))
            );
            for width in [100, 40, 20] {
                let lines = logo::lockup(&plain, width, pose, vec![]);
                let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
                assert!(text.contains(mood.word()), "{mood:?} at {width}: {text}");
                let mut styles = lines.iter().flat_map(|l| &l.spans).map(|s| s.style);
                assert!(styles.all(|s| s.fg.is_none() && s.bg.is_none()));
            }
        }
        let home = screen(&mut View::default(), 40, 30);
        assert!(home.contains("Resting") && home.contains("▄"), "{home}");
    }

    #[test]
    fn embers_red_is_its_own_and_its_lights_follow_the_terminal() {
        // Coral is the rest of the palette's accent; #D97757 is Claude's orange.
        let distance = |a: [u8; 3], b: [u8; 3]| {
            a.iter()
                .zip(b)
                .map(|(x, y)| (i32::from(*x) - i32::from(y)).pow(2))
                .sum::<i32>()
        };
        for other in [[216, 120, 89], [217, 119, 87], [184, 84, 52]] {
            assert!(distance(ember::BODY_RGB, other) > 80 * 80, "{other:?}");
        }
        let [r, g, b] = ember::BODY_RGB;
        assert!(r > 2 * g && r > 2 * b && r < 200, "deep red");
        let deep = theme::Tones::new(theme::Depth::True, false);
        let lines = logo::lines(&deep, ember::pose(Mood::Working, 0, false));
        let colours: Vec<_> = lines
            .iter()
            .flat_map(|l| &l.spans)
            .flat_map(|s| [s.style.fg, s.style.bg])
            .collect();
        assert!(colours.contains(&Some(ratatui::style::Color::Rgb(r, g, b))));
        let [tr, tg, tb] = ember::light_rgb(Light::Teal, false);
        assert!(colours.contains(&Some(ratatui::style::Color::Rgb(tr, tg, tb))));
    }

    #[test]
    fn lockup_keeps_word_and_below_styles_in_colour() {
        let deep = theme::Tones::new(theme::Depth::True, false);
        for mood in Mood::ALL {
            let pose = ember::pose(mood, 0, false);
            let want = logo::light(&deep, mood.light());
            for width in [100, 40, 20] {
                let below = vec![ratatui::text::Line::styled("✗ unreachable", deep.bad)];
                let lines = logo::lockup(&deep, width, pose, below);
                let word_span = lines
                    .iter()
                    .flat_map(|l| &l.spans)
                    .find(|s| s.content.as_ref() == mood.word())
                    .unwrap_or_else(|| panic!("missing word for {mood:?} at {width}"));
                assert_eq!(
                    word_span.style.fg, want.fg,
                    "state word lost its colour for {mood:?} at {width}"
                );
                let bad_span = lines
                    .iter()
                    .flat_map(|l| &l.spans)
                    .find(|s| s.content.as_ref().contains("unreachable"))
                    .unwrap_or_else(|| panic!("missing below line at {width}"));
                assert_eq!(
                    bad_span.style.fg, deep.bad.fg,
                    "below line lost its style at {width}"
                );
            }
        }
    }

    #[test]
    fn home_at_40_columns_wraps_the_tagline_without_truncating_words() {
        let mut view = View::default();
        view.update(Err(
            "coordination unavailable: No such file or directory".into()
        ));
        let home = screen(&mut view, 40, 30);
        assert!(home.contains("▄█████▄▄█████"), "{home}");
        assert!(home.contains("Resting"), "{home}");
        assert!(
            home.contains("agents"),
            "tagline clipped at 40 cols:\n{home}"
        );
        assert!(
            home.contains("directory"),
            "error line clipped at 40 cols:\n{home}"
        );
    }

    #[test]
    fn ember_stays_out_of_the_lanes() {
        let mut view = View::default();
        let mut data = snapshot(&[("one", "a.rs · held by codex b")]);
        data.agents
            .push(Row::new("a".into(), "claude-code a · active".into()));
        view.update(Ok(data));
        for section in [0, LANES] {
            view.switch(section);
            for width in [140, 100, 40] {
                let busy = screen(&mut view, width, 30);
                assert!(
                    !busy.contains("Resting") && !busy.contains("▄█████▄▄█████"),
                    "section {section} at {width}:\n{busy}"
                );
            }
        }
        // Empty lanes never draw Ember either.
        let mut empty = View::default();
        empty.update(Ok(snapshot(&[])));
        empty.switch(LANES);
        for width in [140, 100, 40] {
            let shown = screen(&mut empty, width, 30);
            assert!(
                !shown.contains("Resting") && !shown.contains("▄█████▄▄█████"),
                "empty lanes at {width}:\n{shown}"
            );
        }
    }
}

/// The Swarm section as a control pane (ADR 0063 item 10), from swarms the
/// real core decided: its ranking, keys, title and worst-case data.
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
                now_ms: now,
                ..Live::default()
            }
        }
    }

    fn control(live: Live) -> View {
        let mut view = View::default();
        view.update(Ok(live));
        view.switch(SWARM);
        view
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
        // Lead first, then as reserved; each lane's state in words.
        let at = |name| text.find(name).unwrap();
        assert!(at("claude-1  lead") < at("claude-2  agent"), "{text}");
        assert!(text.contains("◇ idle at its input"), "{text}");
        assert!(text.contains("⚑ waiting: permission prompt"), "{text}");
        assert_eq!(
            view.title(),
            "LangSpan · ⚑ claude-3 waiting: permission prompt · 0 working"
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
        // Enter focuses the selected member's pane: the lead.
        press(&mut view, KeyCode::Enter);
        assert!(matches!(&jobs(&mut view)[..], [Job::Focus { pane_id, .. }] if pane_id == "%1"));
        // The permission answered, the idle worker is next.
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
        // Tab: every joined member; the one still starting is left out.
        press(&mut view, KeyCode::Char('M'));
        press(&mut view, KeyCode::Tab);
        typed(&mut view, "rebase now");
        press(&mut view, KeyCode::Enter);
        let [Job::Message { to, .. }] = &jobs(&mut view)[..] else {
            panic!("expected one message job");
        };
        assert_eq!(to.len(), 2);
        // Esc cancels at once and sends nothing.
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
    fn without_animation_every_frame_is_still_and_waiting_stops_ember() {
        let mut core = Core::swarm(2, 2);
        let mut view = control(core.live(5));
        view.animate = false;
        let first = screen(&mut view, 120, 16);
        assert!(first.contains("Working"), "{first}");
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(60));
            assert_eq!(screen(&mut view, 120, 16), first);
        }
        core.wait(2, "question", 6);
        view.update(Ok(core.live(7)));
        view.animate = true;
        let waiting = screen(&mut view, 120, 16);
        assert!(waiting.contains("Waiting on you"), "{waiting}");
        assert_eq!(screen(&mut view, 120, 16), waiting);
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
        view.switch(SWARM);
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
                view.switch(SWARM);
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
                        // The flag and the state carry words, colour or not.
                        assert!(text.contains("⚑ cccc"), "{said}");
                        // Ten rows hold the flag and three lanes; the flag names
                        // the fourth, and the selection keeps its place.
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
                    // Ember's pixels start right of every lane's words.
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
        // A coordinator that stops answering: the last lanes stay, marked stale.
        let mut view = View::default();
        view.update(Ok(Live {
            swarms: vec![SwarmLive {
                swarm_id: "s1".into(),
                members: vec![lane(1, "claude-1".into(), None)],
                ..SwarmLive::default()
            }],
            ..Live::default()
        }));
        view.switch(SWARM);
        view.update(Err("coordination unavailable".into()));
        let text = screen(&mut view, 140, 12);
        assert!(
            text.contains("claude-1") && text.contains("stale"),
            "{text}"
        );
        let mut never = View::default();
        never.update(Err("coordination unavailable".into()));
        never.switch(SWARM);
        assert!(screen(&mut never, 40, 12).contains("not reachable"));
    }
}
