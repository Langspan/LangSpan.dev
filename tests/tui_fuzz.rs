use crossterm::event::KeyCode;
use langspan::tui::{App, fixtures, render};
use proptest::prelude::*;
use ratatui::{Terminal, backend::TestBackend};

#[derive(Debug, Clone)]
enum Event {
    Key(KeyCode),
    Resize(u16, u16),
}

fn events() -> impl Strategy<Value = Event> {
    use KeyCode::*;
    let keys = vec![
        Up,
        Down,
        Enter,
        Esc,
        PageDown,
        PageUp,
        Left,
        Right,
        Backspace,
        Char('1'),
        Char('2'),
        Char('j'),
        Char('k'),
        Char('s'),
        Char('b'),
        Char('?'),
        Char('f'),
        Char('n'),
        Char('o'),
        Char('q'),
    ];
    prop_oneof![
        6 => proptest::sample::select(keys).prop_map(Event::Key),
        1 => any::<char>().prop_map(|c| Event::Key(Char(c))),
        2 => (0u16..=160, 0u16..=48).prop_map(|(w, h)| Event::Resize(w, h)),
        1 => Just(Event::Resize(80, 24)),
    ]
}

fn check_copy(text: &str) {
    let lower = text.to_ascii_lowercase();
    for word in lower.split(|c: char| !c.is_alphanumeric() && c != '-') {
        assert!(
            !matches!(
                word,
                "wcp"
                    | "session"
                    | "sessions"
                    | "lease"
                    | "leases"
                    | "handoff"
                    | "handoffs"
                    | "oid"
                    | "one-way"
                    | "two-way"
            ),
            "{text}"
        );
    }
    for phrase in ["gate receipt", "0 need you", "0 needs you"] {
        assert!(!lower.contains(phrase), "{text}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn key_and_resize_sequences_keep_main_screens_readable(
        fixture in 0..fixtures::all().len(),
        steps in prop::collection::vec(events(), 1..48),
    ) {
        let mut app = App::default();
        app.fixture = fixture;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        for step in steps {
            match step {
                Event::Key(key) if app.handle_key(key) => break,
                Event::Key(_) => {}
                Event::Resize(w, h) => terminal.backend_mut().resize(w, h),
            }
            terminal.draw(|frame| render(frame, &app)).unwrap();
            let backend = terminal.backend();
            let text = if backend.buffer().area.width == 0 {
                String::new()
            } else {
                backend.to_string()
            };
            prop_assert!(app.selection < app.visible().len().max(1));
            if !app.expanded || app.preview || app.help {
                check_copy(&text);
            }
            let area = terminal.backend().buffer().area;
            if area.width >= 80 && area.height >= 3 && !app.expanded && !app.help && !app.preview {
                let summary = app.summary();
                let attention = match summary.needs_human {
                    0 => "✓ All clear".to_owned(),
                    1 => "! 1 needs you".to_owned(),
                    n => format!("! {n} need you"),
                };
                let header = format!("{attention} · {} working · {} waiting", summary.active, summary.waiting);
                prop_assert!(text.contains(&header), "{}", text);
            }
        }
    }
}
