use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
    text::Line,
};

use super::{
    model::tool_can_launch,
    motion::Palette,
    onboarding::{TOOLS, action, card},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Choice {
    Stay,
    Cancel,
    Launch,
}

/// The start screen from swarm control: a lead, the other agents, how far,
/// and the autonomy mode. The task is typed in the lead's pane.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NewSwarm {
    hosts: Vec<usize>,
    pub(crate) roster: Vec<usize>,
    pub(crate) selected: usize,
}

impl NewSwarm {
    pub(crate) fn new(connected: [bool; 5]) -> Self {
        let hosts: Vec<usize> = (0..TOOLS.len())
            .filter(|tool| {
                connected.get(*tool).copied().unwrap_or_default() && tool_can_launch(*tool)
            })
            .collect();
        let roster = hosts.first().copied().into_iter().collect();
        Self {
            hosts,
            roster,
            selected: 0,
        }
    }

    pub(crate) fn key(&mut self, key: KeyCode) -> Choice {
        match key {
            KeyCode::Esc => return Choice::Cancel,
            KeyCode::Enter if !self.roster.is_empty() => return Choice::Launch,
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                self.selected = (self.selected + 1).min(self.roster.len().saturating_sub(1));
            }
            KeyCode::Right | KeyCode::Char('+')
                if !self.hosts.is_empty() && self.roster.len() < langspan_core::MAX_SWARM =>
            {
                let host = self.roster.first().copied().unwrap_or(self.hosts[0]);
                self.roster.push(host);
                self.selected = self.roster.len() - 1;
            }
            KeyCode::Left | KeyCode::Char('-') if self.roster.len() > 1 => {
                self.roster.pop();
                self.selected = self.selected.min(self.roster.len().saturating_sub(1));
            }
            KeyCode::Char(' ') => self.cycle(),
            _ => {}
        }
        Choice::Stay
    }

    fn cycle(&mut self) {
        let Some(slot) = self.roster.get_mut(self.selected) else {
            return;
        };
        let Some(pos) = self.hosts.iter().position(|host| host == slot) else {
            return;
        };
        let next = (pos + 1) % self.hosts.len();
        if let Some(host) = self.hosts.get(next) {
            *slot = *host;
        }
    }

    fn status(&self, palette: Palette) -> Line<'static> {
        if self.hosts.is_empty() {
            Line::from("Connect an AI tool first.").dim()
        } else if self.roster.is_empty() {
            Line::from("Pick a lead to start.").dim()
        } else {
            let agents = if self.roster.len() == 1 {
                "1 agent"
            } else {
                "the swarm"
            };
            action(palette, &format!("Start {agents}"), "")
        }
    }
}

fn tool_name(tool: usize) -> &'static str {
    TOOLS.get(tool).map_or("Agent", |tool| tool.0)
}

pub(crate) fn render(frame: &mut Frame, area: Rect, swarm: &NewSwarm, palette: Palette) {
    frame.buffer_mut().set_style(area, Style::default().dim());
    let mut lines = Vec::new();
    if swarm.roster.is_empty() {
        lines.push(Line::from("No launchable tool is connected.").dim());
    }
    for (row, tool) in swarm.roster.iter().enumerate() {
        let role = if row == 0 {
            "Lead".to_owned()
        } else {
            format!("Member {row}")
        };
        let cursor = if row == swarm.selected { "›" } else { " " };
        let line = Line::from(format!("{cursor} {role}: {}", tool_name(*tool)));
        lines.push(if row == swarm.selected {
            line.reversed()
        } else {
            line
        });
    }
    lines.push(Line::default());
    lines.push(Line::from("How far: until checks pass").dim());
    lines.push(Line::from("Mode: Your settings").dim());
    lines.push(Line::default());
    lines.push(swarm.status(palette));
    lines.push(Line::from("↑↓ role  Space host  ←→ members  Esc cancel").dim());
    card(frame, area, palette, "Start a swarm", lines);
}

#[cfg(test)]
mod tests;
