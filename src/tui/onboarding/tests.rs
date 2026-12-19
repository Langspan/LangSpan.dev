use crossterm::event::KeyCode;

use super::{Onboarding, Outcome, Phase};
use crate::tui::model::SetupUpdate;
use crate::tui::motion::Palette;
use crate::tui::shell::{setup_lines, text};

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

pub(crate) fn assert_plain(text: &str) {
    let lower = text.to_lowercase();
    for word in PROTOCOL_WORDS {
        assert!(
            !lower.contains(word),
            "protocol word {word:?} on screen:\n{text}"
        );
    }
}

fn screen(setup: &Onboarding, choosing: bool) -> String {
    text(&setup_lines(setup, choosing, 80, Palette::no_color()), 80).join("\n")
}

const APPROVE: [&str; 8] = [
    "◆ Found Claude Code, Codex, Grok Build, Antigravity, and Legacy CLI",
    "╭──────────────────────────────────────────────────────────────────────────────╮",
    "│ Connect them?                                                                │",
    "│ ❯ 1. Yes, connect them                                                       │",
    "│   2. Let me choose                                                           │",
    "│   3. Not now                                                                 │",
    "│ ↑↓ move · number or Enter choose · Esc cancel                                │",
    "╰──────────────────────────────────────────────────────────────────────────────╯",
];

#[test]
fn one_question_asks_to_connect_every_detected_tool() {
    let text = screen(&Onboarding::new([true; 5]), false);
    assert_eq!(text, APPROVE.join("\n"), "\n{text}");
}

#[test]
fn the_chooser_lists_only_detected_tools_and_their_ticks() {
    let mut setup = Onboarding::new([true, false, true, false, false]);
    let text = screen(&setup, true);
    assert!(text.contains("❯ 1. [✓] Claude Code"), "{text}");
    assert!(text.contains("  2. [✓] Grok Build"), "{text}");
    assert!(
        !text.contains("Codex") && !text.contains("Legacy CLI"),
        "{text}"
    );
    setup.key(KeyCode::Down);
    setup.key(KeyCode::Char(' '));
    let text = screen(&setup, true);
    assert!(text.contains("❯ 2. [ ] Grok Build"), "{text}");
    assert_eq!(setup.chosen_ids(), [0]);
}

#[test]
fn unticking_every_tool_keeps_the_question_and_says_why() {
    let mut setup = Onboarding::new([false, true, false, false, false]);
    setup.key(KeyCode::Char(' '));
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Stay);
    assert_eq!(setup.phase, Phase::Approve);
    let text = screen(&setup, true);
    assert!(
        text.contains("Pick at least one tool to connect."),
        "{text}"
    );
}

#[test]
fn one_tap_connects_each_tool_then_opens_the_workspace() {
    let mut setup = Onboarding::new([true, true, false, false, false]);
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Stay);
    let text = screen(&setup, false);
    assert!(
        text.contains("◆ Connecting Claude Code and Codex"),
        "{text}"
    );
    assert!(text.contains("⎿  Codex ○ connected · ○ ready"), "{text}");
    setup.finish(&[(0, 2), (1, 2)], None);
    assert_eq!(setup.phase, Phase::Done);
    let text = screen(&setup, false);
    assert!(
        text.contains("⎿  Claude Code ✓ connected · ✓ ready"),
        "{text}"
    );
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Open);
}

#[test]
fn ticks_alone_never_report_a_tool_as_connected() {
    let mut setup = Onboarding::new([true; 5]);
    for key in [' ', 'j', 'j', ' ', 'j', ' ', 'j', ' '] {
        setup.key(KeyCode::Char(key));
    }
    assert_eq!(setup.chosen_ids(), [1]);
    setup.key(KeyCode::Enter);
    assert_eq!(setup.phase, Phase::Connecting);
    let text = screen(&setup, false);
    assert!(text.contains("◆ Connecting Codex"), "{text}");
    assert!(text.contains("Codex ○ connected · ○ ready"), "{text}");
    assert!(!text.contains('✓'), "{text}");
    setup.apply(SetupUpdate::Saved(vec![0, 1]));
    let text = screen(&setup, false);
    assert!(text.contains("Codex ✓ connected · ○ ready"), "{text}");
    assert_eq!(setup.phase, Phase::Connecting);
    setup.finish(&[(1, 2)], None);
    assert_eq!(setup.phase, Phase::Done);
    let text = screen(&setup, false);
    assert!(text.contains("Codex ✓ connected · ✓ ready"), "{text}");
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
    let text = screen(&setup, false);
    assert!(text.contains("◆ No AI coding tools found"), "{text}");
    assert!(
        text.contains("Install Claude Code, Codex, Grok Build, or Antigravity,"),
        "{text}"
    );
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Open);
}

#[test]
fn every_step_stays_in_plain_english() {
    for detected in [[true; 5], [false; 5], [true, false, false, false, false]] {
        for choosing in [false, true] {
            let mut setup = Onboarding::new(detected);
            for _ in 0..12 {
                assert_plain(&screen(&setup, choosing));
                setup.key(KeyCode::Enter);
                setup.apply(SetupUpdate::Saved((0..5).collect()));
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
    assert_eq!(setup.key(KeyCode::Enter), Outcome::Open);
}

#[test]
fn a_failed_install_returns_to_the_question_with_the_message() {
    let mut setup = Onboarding::new([true, false, false, false, false]);
    setup.key(KeyCode::Enter);
    setup.fail("Claude Code was not saved.".into());
    assert_eq!(setup.phase, Phase::Approve);
    let text = screen(&setup, false);
    assert!(text.contains("⎿  Claude Code was not saved."), "{text}");
    assert!(text.contains("Connect them?"), "{text}");
    assert_plain(&text);
}
