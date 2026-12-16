use langspan_core::StateSummary;
use ratatui::{Terminal, backend::TestBackend};

use super::render;
use crate::tui::model::App;

const SIZES: [(u16, u16); 3] = [(80, 24), (120, 36), (160, 48)];

fn screen(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(|frame| render(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_owned()
        })
        .collect()
}

fn fixture(name: &str) -> App {
    let mut app = App::default();
    app.fixture = app
        .fixtures
        .iter()
        .position(|f| f.name == name)
        .expect("fixture exists");
    app
}

const STEADY_80: [&str; 6] = [
    " ╭ Progress ──────────────────────────────────────────────────────────────────╮",
    " │ Claimed 1 ━    Coding 1 ━     Review 1 ━     CI 1 ━         Queue 1 ━      │",
    " │ ● Claude Code  ● Codex        ● Grok Build   ● Antigravity  ● Cursor       │",
    " │ ▰▱▱▱▱ 1m       ▰▰▱▱▱ 5m       ▰▰▰▱▱ 3m       ▰▰▰▰▱ 2m       ▰▰▰▰▰ 1m       │",
    " │ core/clock.rs  cli/status.rs  graph/walk.rs  window…try.rs  queue/train.rs │",
    " ╰────────────────────────────────────────────────────────────────────────────╯",
];

const BAD_120: [&str; 18] = [
    " ╭ Needs you ─────────────────────────────────────────────────────────────────────────────────────────────────────────╮",
    " │ ! Cursor       Needs your OK · Sensitive change (changes how builds ship)                                          │",
    " │ ■ Claude Code  Stuck 18m · still using tokens                                                                      │",
    " │ ✗ Grok Build   Checks failed · Saved model changed when reopened                                                   │",
    " ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯",
    " ╭ Progress ──────────────────────────────────────────────────────────────────────────────────────────────────────────╮",
    " │ Claimed 3 ━━━          Coding 3 ━━━           Review 2 ━━            CI 2 ━━                Queue 2 ━━             │",
    " │ ◐ Codex                ● Claude Code          ● Codex                ■ Claude Code          ! Cursor               │",
    " │ ▰▱▱▱▱ 9m               ▰▰▱▱▱ 6m               ▰▰▰▱▱ 3m               ▰▰▰▰▱ 18m              ▰▰▰▰▰ 7m               │",
    " │ cli/status.rs          core/clock.rs          graph/index.rs         ci/checks.rs           queue/train.rs         │",
    " │ ◐ Grok Build           ◐ Antigravity          ● Antigravity          ✗ Grok Build           ◐ Codex                │",
    " │ ▰▱▱▱▱ 8m               Switching task owner   ▰▰▰▱▱ 1m               ▰▰▰▰▱ 4m               ▰▰▰▰▰ 2m               │",
    " │ core/clock.rs          windows/retry.rs       models/write.rs        models/read.rs         queue/train.rs         │",
    " │ ● Cursor               ● Claude Code                                                                               │",
    " │ ▰▱▱▱▱ 2m               ▰▰▱▱▱ 4m                                                                                    │",
    " │ windows/path.rs        graph/edges.rs                                                                              │",
    " ╰────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯",
    "   ▸ Codex · cli/status.rs · Safety check · Low risk (auto-ships when checks pass)",
];

#[test]
fn header_says_all_clear_only_when_no_one_needs_you() {
    let mut app = App::default();
    for index in 0..app.fixtures.len() {
        app.fixture = index;
        let needs = app.summary().needs_human;
        for (width, height) in SIZES {
            let rows = screen(&app, width, height);
            let headline = rows.get(1).expect("headline row");
            let text = rows.join("\n");
            assert!(!text.contains("! 0 "), "{headline}");
            assert_eq!(text.contains("All clear"), needs == 0, "{text}");
            let lead = match needs {
                0 => "✓ All clear · ".to_owned(),
                1 => "! 1 needs you · ".to_owned(),
                n => format!("! {n} need you · "),
            };
            assert!(headline.starts_with(&format!(" {lead}")), "{headline}");
        }
    }
}

#[test]
fn header_follows_the_live_summary_not_the_fixture() {
    let calm = fixture("steady-swarm").with_summary(StateSummary {
        active: 4,
        needs_human: 1,
        total: 5,
        ..StateSummary::default()
    });
    let rows = screen(&calm, 80, 24);
    assert!(rows[1].starts_with(" ! 1 needs you · 4 working · 0 waiting"));
    assert!(!rows.join("\n").contains("All clear"));
    assert!(rows[3].contains("╭ Needs you"), "{}", rows[3]);

    let busy = fixture("bad-day").with_summary(StateSummary {
        active: 5,
        ..StateSummary::default()
    });
    let rows = screen(&busy, 80, 24);
    assert!(rows[1].starts_with(" ✓ All clear · 5 working · 0 waiting"));
    assert!(!rows.join("\n").contains("Needs you"));
}

#[test]
fn needs_you_panel_is_pinned_above_progress() {
    let app = fixture("bad-day");
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        assert!(rows[3].starts_with(" ╭ Needs you "), "{}", rows[3]);
        let progress = rows.iter().position(|r| r.contains("╭ Progress"));
        assert_eq!(progress, Some(8), "{}", rows.join("\n"));
        assert!(rows[4].contains("! Cursor       Needs your OK"));
        assert!(rows[5].contains("■ Claude Code  Stuck 18m"));
        assert!(rows[6].contains("✗ Grok Build   Checks failed"));
    }
    let calm = screen(&fixture("steady-swarm"), 120, 36).join("\n");
    assert!(!calm.contains("Needs you"), "{calm}");
}

#[test]
fn progress_matches_the_locked_frames() {
    let steady = screen(&fixture("steady-swarm"), 80, 24);
    assert_eq!(steady[3..9], STEADY_80);
    assert!(
        steady[1].starts_with(" ✓ All clear · 5 working · 0 waiting    31k tok/min  42% usage")
    );
    assert_eq!(
        steady[2],
        " Today: 14 shipped · 3 conflicts prevented · 0 broken builds"
    );
    assert_eq!(steady[22], " s  3 settled · 1 snoozed");

    let bad = screen(&fixture("bad-day"), 120, 36);
    assert_eq!(bad[3..21], BAD_120);
    assert!(bad[0].starts_with(" ◆ LangSpan ") && bad[0].ends_with(" 1 Progress  2 Map ·4"));
    assert_eq!(
        bad[2],
        " Today: 5 shipped · 4 conflicts prevented · 1 broken build"
    );
}

#[test]
fn empty_and_tiny_screens_stay_honest() {
    let rows = screen(&fixture("empty"), 80, 24);
    let text = rows.join("\n");
    assert!(rows[1].starts_with(" ✓ All clear · 0 working · 0 waiting"));
    assert!(text.contains("No agents are working here yet"), "{text}");
    assert!(!text.contains("Progress ─") && !text.contains("settled"));

    let tiny = screen(&fixture("bad-day"), 50, 12).join("\n");
    assert!(tiny.contains("Terminal too small"), "{tiny}");
    assert!(!tiny.contains("All clear"));
}

#[test]
fn needs_you_panel_stays_pinned_on_the_map_tab() {
    let mut app = fixture("bad-day");
    app.handle_key(crossterm::event::KeyCode::Char('2'));
    let rows = screen(&app, 80, 24);
    assert!(rows[1].starts_with(" ! 3 need you · "), "{}", rows[1]);
    assert!(rows[3].starts_with(" ╭ Needs you "), "{}", rows.join("\n"));
    assert!(rows[4].contains("! Cursor       Needs your OK"));
    assert!(rows[5].contains("■ Claude Code  Stuck 18m"));
    assert!(rows[6].contains("✗ Grok Build   Checks failed"));
}

#[test]
fn needs_you_rows_never_disagree_with_the_header_count() {
    for (name, needs) in [("bad-day", 1), ("bad-day", 5), ("steady-swarm", 2)] {
        let app = fixture(name).with_summary(StateSummary {
            needs_human: needs,
            ..StateSummary::default()
        });
        let rows = screen(&app, 80, 24);
        let lead = if needs == 1 {
            "! 1 needs you".to_owned()
        } else {
            format!("! {needs} need you")
        };
        assert!(rows[1].starts_with(&format!(" {lead} · ")), "{}", rows[1]);
        assert!(rows[3].starts_with(" ╭ Needs you "), "{}", rows.join("\n"));
        assert!(rows[4].contains(&lead), "{}", rows.join("\n"));
        assert!(rows[5].starts_with(" ╰"), "{}", rows.join("\n"));
        let text = rows.join("\n");
        assert!(!text.contains("Needs your OK"), "{text}");
    }
}

#[test]
fn empty_claim_follows_the_live_count() {
    let app = fixture("empty").with_summary(StateSummary {
        active: 1,
        total: 1,
        ..StateSummary::default()
    });
    let text = screen(&app, 80, 24).join("\n");
    assert!(text.contains(" 1 working"), "{text}");
    assert!(!text.contains("No agents are working here yet"), "{text}");
    assert!(
        text.contains("Agent details are not available yet"),
        "{text}"
    );
}

#[test]
fn history_key_shows_which_way_it_is_toggled() {
    let mut app = fixture("steady-swarm");
    let rows = screen(&app, 120, 36);
    assert_eq!(rows[34], " s  3 settled · 1 snoozed");
    app.handle_key(crossterm::event::KeyCode::Char('s'));
    let rows = screen(&app, 120, 36);
    assert_eq!(rows[34], " s  ✓ 3 settled · ◷ 1 snoozed");
    assert!(rows[4].contains("Queue 5 ━━━━"), "{}", rows[4]);
    app.handle_key(crossterm::event::KeyCode::Char('s'));
    assert_eq!(screen(&app, 120, 36)[34], " s  3 settled · 1 snoozed");
}

#[test]
fn footer_offers_only_keys_this_screen_answers() {
    let mut app = fixture("empty");
    let rows = screen(&app, 120, 36);
    let footer = rows.last().expect("footer");
    assert_eq!(
        footer,
        " ↑↓ select  1 Progress  2 Map  n new swarm  ? keys  q quit"
    );
    app.handle_key(crossterm::event::KeyCode::Enter);
    let opened = screen(&app, 120, 36);
    let after = opened.last().expect("footer");
    assert_eq!(
        after,
        " ↑↓ select  1 Progress  2 Map  n new swarm  ? keys  q quit"
    );
}

#[test]
fn selectable_rows_offer_details_then_drawer_keys() {
    for name in ["steady-swarm", "bad-day"] {
        let mut app = fixture(name);
        let rows = screen(&app, 120, 36);
        let footer = rows.last().expect("footer");
        assert_eq!(
            footer,
            " ↑↓ select  ⏎ details  1 Progress  2 Map  n new swarm  ? keys  q quit"
        );
        app.handle_key(crossterm::event::KeyCode::Enter);
        let opened = screen(&app, 120, 36);
        let after = opened.last().expect("footer");
        assert_eq!(after, " ↑↓ select  PgUp/PgDn scroll  Esc close  q quit");
    }
}

#[test]
fn workspace_renders_at_58x14_and_rejects_smaller_sizes() {
    for (width, height) in [(58, 14), (59, 15)] {
        let text = screen(&fixture("steady-swarm"), width, height).join("\n");
        assert!(text.contains("1 Progress"), "{width}x{height}:\n{text}");
        assert!(text.contains("2 Map"), "{width}x{height}:\n{text}");
        assert!(
            !text.contains("Terminal too small"),
            "{width}x{height}:\n{text}"
        );
    }
    for (width, height) in [(57, 14), (58, 13)] {
        let text = screen(&fixture("steady-swarm"), width, height).join("\n");
        assert!(
            text.contains("Terminal too small · make it at least 58×14"),
            "{width}x{height}:\n{text}"
        );
        assert!(!text.contains("1 Progress"), "{width}x{height}:\n{text}");
    }
}

#[test]
fn question_mark_shows_keys_and_any_key_closes_them() {
    use crossterm::event::KeyCode;
    for (width, height) in [(58, 14), (80, 24), (120, 36)] {
        let mut app = fixture("steady-swarm");
        app.handle_key(KeyCode::Char('2'));
        assert!(!app.handle_key(KeyCode::Char('?')));
        let text = screen(&app, width, height).join("\n");
        for key in [
            "Keys",
            "↑↓  select",
            "⏎   details",
            "Esc close",
            "1   Progress",
            "2   Map",
            "n   new swarm",
            "s   show finished",
            "q   quit",
        ] {
            assert!(
                text.contains(key),
                "{width}x{height} missing {key:?}:\n{text}"
            );
        }
        assert!(!app.handle_key(KeyCode::Char('1')));
        assert_eq!(app.layout, 0, "1 after ? opens Progress");
        let closed = screen(&app, width, height).join("\n");
        assert!(!closed.contains("s   show finished"), "{closed}");
    }
}

#[test]
fn keys_close_on_esc_and_q_still_quits() {
    use crossterm::event::KeyCode;
    let mut app = fixture("steady-swarm");
    let before = screen(&app, 80, 24);
    app.handle_key(KeyCode::Char('?'));
    assert_ne!(screen(&app, 80, 24), before);
    assert!(!app.handle_key(KeyCode::Esc));
    assert_eq!(screen(&app, 80, 24), before);
    app.handle_key(KeyCode::Char('?'));
    assert!(app.handle_key(KeyCode::Char('q')));
}

#[test]
fn b_is_not_a_hidden_mode() {
    use crossterm::event::KeyCode;
    let mut app = fixture("steady-swarm");
    let before = screen(&app, 80, 24);
    assert!(!app.handle_key(KeyCode::Char('b')));
    assert_eq!(screen(&app, 80, 24), before);
    app.handle_key(KeyCode::Char('2'));
    assert_eq!(app.layout, 1, "2 after b opens the Map");
}

#[test]
fn hint_row_offers_keys_and_drops_them_first_when_narrow() {
    let rows = screen(&fixture("steady-swarm"), 80, 24);
    assert_eq!(
        rows.last().expect("footer"),
        " ↑↓ select  ⏎ details  1 Progress  2 Map  n new swarm  ? keys  q quit"
    );
    let rows = screen(&fixture("empty"), 80, 24);
    assert_eq!(
        rows.last().expect("footer"),
        " ↑↓ select  1 Progress  2 Map  n new swarm  ? keys  q quit"
    );
    let narrow = screen(&fixture("steady-swarm"), 60, 24);
    let footer = narrow.last().expect("footer");
    assert!(!footer.contains('?'), "{footer}");
    assert!(
        footer.starts_with(" ↑↓ select  ⏎ details  1 Progress"),
        "{footer}"
    );
}
