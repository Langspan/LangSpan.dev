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
