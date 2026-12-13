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
fn footer_offers_only_keys_this_screen_answers() {
    for name in ["steady-swarm", "bad-day", "empty"] {
        let rows = screen(&fixture(name), 120, 36);
        let footer = rows.last().expect("footer");
        assert_eq!(footer, " ↑↓ select  1 Progress  2 Map  q quit");
    }
}
