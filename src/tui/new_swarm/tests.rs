use crossterm::event::KeyCode;
use ratatui::layout::Rect;

use super::{Choice, NewSwarm, render};
use crate::tui::{
    motion::Palette,
    onboarding::tests::{assert_plain, draw},
};

fn screen(swarm: &NewSwarm, width: u16, height: u16) -> String {
    draw(width, height, |frame| {
        let area = frame.area();
        render(frame, area, swarm, Palette::no_color());
    })
}

fn every() -> [bool; 5] {
    [const { 1 == 1 }; 5]
}

fn none() -> [bool; 5] {
    [const { 1 == 0 }; 5]
}

fn cursor_only() -> [bool; 5] {
    let mut hosts = none();
    hosts[4] = 1 == 1;
    hosts
}

fn connected() -> [bool; 5] {
    let mut hosts = [const { 1 == 0 }; 5];
    hosts[0] = 1 == 1;
    hosts[1] = 1 == 1;
    hosts
}

#[test]
fn the_dialog_names_the_lead_how_far_and_the_mode() {
    let swarm = NewSwarm::new(every());
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("Lead: Claude Code"), "{text}");
    assert!(text.contains("How far: until checks pass"), "{text}");
    assert!(text.contains("Mode: Your settings"), "{text}");
    assert!(text.contains("Start 1 agent"), "{text}");
    assert!(!text.contains("Goal"), "{text}");
    assert!(!text.contains("What should the agents do?"), "{text}");
    assert_eq!(swarm.key_clone_enter(), Choice::Launch);
    assert_plain(&text);
}

#[test]
fn an_empty_roster_cannot_launch() {
    let mut swarm = NewSwarm::new(none());
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("Connect an AI tool first."), "{text}");
    assert_eq!(swarm.key(KeyCode::Enter), Choice::Stay);
    assert_eq!(swarm.key(KeyCode::Esc), Choice::Cancel);
}

#[test]
fn arrows_add_a_member_and_space_changes_its_host() {
    let mut swarm = NewSwarm::new(connected());
    assert_eq!(swarm.roster, vec![0]);
    swarm.key(KeyCode::Right);
    assert_eq!(swarm.roster, vec![0, 0]);
    swarm.key(KeyCode::Char(' '));
    assert_eq!(swarm.roster, vec![0, 1]);
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("Member 1: Codex"), "{text}");
    assert!(text.contains("Start the swarm"), "{text}");
    swarm.key(KeyCode::Left);
    assert_eq!(swarm.roster, vec![0]);
    assert_eq!(swarm.key(KeyCode::Enter), Choice::Launch);
}

#[test]
fn the_roster_stops_at_four_agents() {
    let mut swarm = NewSwarm::new(connected());
    for _ in 0..6 {
        swarm.key(KeyCode::Right);
    }
    assert_eq!(swarm.roster.len(), 4);
    let text = screen(&swarm, 60, 16);
    assert!(text.contains("How far: until checks pass"), "{text}");
    assert!(text.contains('╭') && text.contains('╰'), "{text}");
    assert_plain(&text);
}

#[test]
fn cursor_alone_is_not_a_launchable_lead() {
    let swarm = NewSwarm::new(cursor_only());
    assert!(swarm.roster.is_empty());
    let text = screen(&swarm, 80, 24);
    assert!(text.contains("Connect an AI tool first."), "{text}");
}

#[test]
fn a_compact_overlay_keeps_the_lead_and_the_actions() {
    let swarm = NewSwarm::new(connected());
    let text = draw(60, 16, |frame| {
        render(frame, Rect::new(0, 3, 60, 12), &swarm, Palette::no_color());
    });
    for want in [
        "Lead: Claude Code",
        "How far: until checks pass",
        "Mode: Your settings",
        "Esc cancel",
    ] {
        assert!(text.contains(want), "{want} missing\n{text}");
    }
}

trait Enter {
    fn key_clone_enter(&self) -> Choice;
}

impl Enter for NewSwarm {
    fn key_clone_enter(&self) -> Choice {
        let mut swarm = self.clone();
        swarm.key(KeyCode::Enter)
    }
}
