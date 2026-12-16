use crossterm::event::KeyCode;
use ratatui::layout::Rect;

use super::{Choice, NewSwarm, render};
use crate::tui::{
    motion::Palette,
    onboarding::tests::{assert_plain, draw},
};

fn screen(swarm: &NewSwarm, width: u16, height: u16) -> String {
    draw(width, height, |f| {
        let area = f.area();
        render(f, area, swarm, Palette::no_color());
    })
}

fn typed(swarm: &mut NewSwarm, text: &str) {
    for c in text.chars() {
        assert_eq!(swarm.key(KeyCode::Char(c)), Choice::Stay);
    }
}

const READY_80X24: [&str; 24] = [
    "",
    "",
    "",
    "",
    "         ╭ New swarm ─────────────────────────────────────────────────╮",
    "         │                                                            │",
    "         │  Goal                                                      │",
    "         │  Speed up build checks▏                                    │",
    "         │                                                            │",
    "         │  Tools   only the ones connected here                      │",
    "         │  [x] Claude Code  1 agent                                  │",
    "         │  [x] Codex        1 agent                                  │",
    "         │  [x] Grok Build   1 agent                                  │",
    "         │  [x] Antigravity  1 agent                                  │",
    "         │  [x] Cursor       1 agent                                  │",
    "         │                                                            │",
    "         │  ⏎ Launch 5 agents across 5 tools                          │",
    "         │  ⏎ start    Tab next field    Esc cancel                   │",
    "         │                                                            │",
    "         ╰────────────────────────────────────────────────────────────╯",
    "",
    "",
    "",
    "",
];

#[test]
fn the_dialog_shows_the_goal_each_tool_and_an_honest_launch_count() {
    let mut swarm = NewSwarm::new([true; 5]);
    typed(&mut swarm, "Speed up build checks");
    let text = screen(&swarm, 80, 24);
    assert_eq!(text, READY_80X24.join("\n"), "\n{text}");
    assert_eq!(swarm.key(KeyCode::Enter), Choice::Launch);
}

#[test]
fn an_empty_goal_cannot_launch() {
    let mut swarm = NewSwarm::new([true; 5]);
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("▏What should the agents do?"), "{text}");
    assert!(text.contains("Type a goal to launch."), "{text}");
    typed(&mut swarm, "   ");
    assert_eq!(swarm.key(KeyCode::Enter), Choice::Stay);
}

#[test]
fn plus_and_minus_are_part_of_the_goal_not_agent_keys() {
    let mut swarm = NewSwarm::new([true, true, false, false, false]);
    typed(&mut swarm, "fix lint-errors +1 q");
    assert_eq!(swarm.goal, "fix lint-errors +1 q");
    assert_eq!(swarm.agents, vec![(0, 1), (1, 1)]);
    swarm.key(KeyCode::Backspace);
    assert_eq!(swarm.goal, "fix lint-errors +1 ");
}

#[test]
fn arrows_pick_a_tool_and_change_its_agents_within_bounds() {
    let mut swarm = NewSwarm::new([true, true, false, false, false]);
    typed(&mut swarm, "Ship it");
    swarm.key(KeyCode::Down);
    for _ in 0..9 {
        swarm.key(KeyCode::Right);
    }
    assert_eq!(swarm.agents, vec![(0, 1), (1, 4)]);
    assert!(screen(&swarm, 80, 24).contains("⏎ Launch 5 agents across 2 tools"));
    swarm.key(KeyCode::Up);
    swarm.key(KeyCode::Left);
    swarm.key(KeyCode::Left);
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("⏎ Launch 4 agents with Codex"), "{text}");
    swarm.key(KeyCode::Down);
    for _ in 0..4 {
        swarm.key(KeyCode::Left);
    }
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("Add an agent with → to launch."), "{text}");
    assert_eq!(swarm.key(KeyCode::Enter), Choice::Stay);
}

#[test]
fn one_agent_reads_in_the_singular() {
    let mut swarm = NewSwarm::new([false, true, false, false, false]);
    typed(&mut swarm, "Tidy docs");
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("⏎ Launch 1 agent with Codex"), "{text}");
}

#[test]
fn a_long_goal_keeps_its_end_and_the_cursor_in_view() {
    let mut swarm = NewSwarm::new([true; 5]);
    typed(&mut swarm, &"make the build faster ".repeat(6));
    typed(&mut swarm, "END");
    for (width, height) in [(60, 16), (80, 24), (120, 36)] {
        let text = screen(&swarm, width, height);
        let row = text.lines().find(|l| l.contains('▏')).unwrap_or_default();
        assert!(row.contains("…") && row.contains("END▏"), "{text}");
        assert!(text.contains('╭') && text.contains('╰'), "{text}");
        assert_plain(&text);
    }
}

#[test]
fn a_compact_overlay_keeps_the_goal_the_selected_tool_and_the_actions() {
    let mut swarm = NewSwarm::new([true; 5]);
    typed(&mut swarm, "Speed up build checks");
    for _ in 0..4 {
        swarm.key(KeyCode::Down);
    }
    for body in [11, 12] {
        let text = draw(60, 16, |f| {
            render(f, Rect::new(0, 3, 60, body), &swarm, Palette::no_color());
        });
        for want in [
            "Goal",
            "Speed up build checks▏",
            "Cursor",
            "⏎ Launch 5 agents across 5 tools",
            "Esc cancel",
        ] {
            assert!(text.contains(want), "{want} missing at body {body}\n{text}");
        }
    }
}

#[test]
fn no_connected_tool_says_so_and_escape_cancels() {
    let mut swarm = NewSwarm::new([false; 5]);
    typed(&mut swarm, "Anything");
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("Connect an AI tool first."), "{text}");
    assert_eq!(swarm.key(KeyCode::Enter), Choice::Stay);
    assert_eq!(swarm.key(KeyCode::Esc), Choice::Cancel);
}
