use crossterm::event::KeyCode;
use ratatui::{Frame, Terminal, backend::TestBackend};

use super::{Onboarding, Outcome, Phase, render};
use crate::tui::motion::Palette;

pub(crate) const PROTOCOL_WORDS: [&str; 10] = [
    "session",
    "lease",
    "handoff",
    "receipt",
    " oid",
    "one-way",
    "two-way",
    "coordinator",
    "hook",
    "mcp",
];

pub(crate) fn draw(width: u16, height: u16, paint: impl FnOnce(&mut Frame)) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(paint).expect("draw frame");
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn assert_plain(text: &str) {
    let lower = text.to_lowercase();
    for word in PROTOCOL_WORDS {
        assert!(
            !lower.contains(word),
            "protocol word {word:?} on screen:\n{text}"
        );
    }
}

fn screen(setup: &Onboarding, width: u16, height: u16) -> String {
    draw(width, height, |f| render(f, setup, Palette::no_color()))
}

const APPROVE_80X24: [&str; 24] = [
    " ◆ LangSpan",
    "",
    "",
    "",
    " ╭ Found your AI tools ───────────────────────────────────────────────────────╮",
    " │                                                                            │",
    " │  Run AI coding tools together without file conflicts—and check their work  │",
    " │  before it ships.                                                          │",
    " │                                                                            │",
    " │  Connect Claude Code, Codex, Grok Build, Antigravity, and Cursor?          │",
    " │                                                                            │",
    " │  [✓]  Claude Code   claude                                                 │",
    " │  [✓]  Codex         codex                                                  │",
    " │  [✓]  Grok Build    grok                                                   │",
    " │  [✓]  Antigravity   antigravity                                            │",
    " │  [✓]  Cursor        cursor                                                 │",
    " │                                                                            │",
    " │  ⏎ Connect    Space toggle  ↑↓ select                                      │",
    " │                                                                            │",
    " ╰────────────────────────────────────────────────────────────────────────────╯",
    "",
    "",
    "",
    " Esc skip setup",
];

#[test]
fn one_screen_greets_and_asks_to_connect_every_detected_tool() {
    let text = screen(&Onboarding::new([true; 5]), 80, 24);
    assert_eq!(text, APPROVE_80X24.join("\n"), "\n{text}");
}

#[test]
fn the_question_names_only_detected_and_ticked_tools() {
    let mut setup = Onboarding::new([true, false, true, false, false]);
    let text = screen(&setup, 80, 24);
    assert!(
        text.contains("Connect Claude Code and Grok Build?"),
        "{text}"
    );
    assert!(
        !text.contains("Codex") && !text.contains("Cursor"),
        "{text}"
    );
    setup.key(KeyCode::Down);
    setup.key(KeyCode::Char(' '));
    let text = screen(&setup, 80, 24);
    assert!(text.contains("Connect Claude Code?"), "{text}");
    assert!(text.contains("[ ]  Grok Build"), "{text}");
}

#[test]
fn unticking_every_tool_keeps_the_screen_and_says_why() {
    let mut setup = Onboarding::new([false, true, false, false, false]);
    setup.key(KeyCode::Char(' '));
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Stay);
    assert_eq!(setup.phase, Phase::Approve);
    let text = screen(&setup, 80, 24);
    assert!(
        text.contains("Pick at least one tool to connect."),
        "{text}"
    );
    assert!(!text.contains("⏎ Connect"), "{text}");
}

#[test]
fn one_tap_connects_each_tool_then_opens_the_workspace() {
    let mut setup = Onboarding::new([true, true, false, false, false]);
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Stay);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("╭ Setting up"), "{text}");
    assert!(text.contains("Connecting 2 tools"), "{text}");
    assert!(
        text.contains("Codex          ○ Connected  ○ Ready"),
        "{text}"
    );
    for tool in [0, 0, 1, 1] {
        setup.confirm(tool);
    }
    assert_eq!(setup.phase, Phase::Done);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("╭ Setup complete"), "{text}");
    assert!(text.contains("✓ 2 tools connected"), "{text}");
    assert!(
        text.contains("Claude Code    ✓ Connected  ✓ Ready"),
        "{text}"
    );
    assert!(text.contains("⏎ Open workspace"), "{text}");
    assert!(!text.contains("Esc skip setup"), "{text}");
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Open);
}

#[test]
fn one_connected_tool_reads_in_the_singular() {
    let mut setup = Onboarding::new([false, false, false, true, false]);
    setup.key(KeyCode::Enter);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("Connecting 1 tool\n") || text.contains("Connecting 1 tool "));
    setup.confirm(3);
    assert_eq!(setup.phase, Phase::Connecting);
    setup.confirm(3);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("✓ 1 tool connected"), "{text}");
}

#[test]
fn ticks_alone_never_report_a_tool_as_connected() {
    let mut setup = Onboarding::new([true; 5]);
    for key in [' ', 'j', 'j', ' ', 'j', ' ', 'j', ' '] {
        setup.key(KeyCode::Char(key));
    }
    assert!(screen(&setup, 80, 24).contains("Connect Codex?"));
    setup.key(KeyCode::Enter);
    for _ in 0..20 {
        setup.on_tick();
    }
    assert_eq!(setup.phase, Phase::Connecting);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("Connecting 1 tool"), "{text}");
    assert!(
        text.contains("Codex          ○ Connected  ○ Ready"),
        "{text}"
    );
    assert!(!text.contains('✓'), "{text}");
    setup.confirm(0);
    setup.confirm(1);
    let text = screen(&setup, 80, 24);
    assert!(
        text.contains("Codex          ✓ Connected  ○ Ready"),
        "{text}"
    );
    assert_eq!(setup.phase, Phase::Connecting);
    setup.confirm(1);
    assert_eq!(setup.phase, Phase::Done);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("✓ 1 tool connected"), "{text}");
    assert!(
        text.contains("Codex          ✓ Connected  ✓ Ready"),
        "{text}"
    );
}

#[test]
fn compact_screen_keeps_the_connect_action_and_hints() {
    let text = screen(&Onboarding::new([true; 5]), 60, 16);
    assert!(text.contains("before it ships."), "{text}");
    assert!(text.contains("Cursor"), "{text}");
    assert!(text.contains("⏎ Connect"), "{text}");
    assert!(text.contains("Space toggle  ↑↓ select"), "{text}");
    assert!(text.contains("Esc skip setup"), "{text}");
}

#[test]
fn escape_skips_setup_before_it_finishes() {
    let mut setup = Onboarding::new([true; 5]);
    assert_eq!(setup.key(KeyCode::Esc), Outcome::Skip);
    setup.key(KeyCode::Enter);
    assert_eq!(setup.key(KeyCode::Esc), Outcome::Skip);
}

#[test]
fn no_detected_tools_explains_what_to_install() {
    let mut setup = Onboarding::new([false; 5]);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("╭ Welcome"), "{text}");
    assert!(text.contains("No AI coding tools found."), "{text}");
    assert!(text.contains("Antigravity, or Cursor"), "{text}");
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Open);
}

#[test]
fn every_step_fits_and_stays_in_plain_english() {
    for detected in [[true; 5], [false; 5], [true, false, false, false, false]] {
        for (width, height) in [(60, 16), (80, 24), (120, 36)] {
            let mut setup = Onboarding::new(detected);
            for _ in 0..12 {
                let text = screen(&setup, width, height);
                assert_plain(&text);
                assert!(text.contains('╭') && text.contains('╰'), "{text}");
                assert!(text.contains("before it ships.") || setup.phase != Phase::Approve);
                setup.key(KeyCode::Enter);
                (0..5).for_each(|tool| setup.confirm(tool));
            }
        }
    }
}

#[test]
fn a_finished_install_stays_openable_until_every_tool_is_ready() {
    let mut setup = Onboarding::new([true, false, false, false, false]);
    setup.key(KeyCode::Enter);
    setup.finish(
        &[(0, 1)],
        Some("Background sync is turned off, so these tools are not ready.".into()),
    );
    assert_ne!(setup.phase, Phase::Done);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("Open workspace"), "{text}");
    assert!(text.contains("Background sync is turned off"), "{text}");
    assert_plain(&text);
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Open);
}

#[test]
fn a_failed_install_returns_to_approval_with_the_message() {
    let mut setup = Onboarding::new([true, false, false, false, false]);
    setup.key(KeyCode::Enter);
    setup.fail("Claude Code was not saved.".into());
    assert_eq!(setup.phase, Phase::Approve);
    let text = screen(&setup, 80, 24);
    assert!(text.contains("Claude Code was not saved."), "{text}");
    assert!(text.contains("Found your AI tools"), "{text}");
    assert_plain(&text);
}
