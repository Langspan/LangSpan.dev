use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
};

use super::{
    motion::Palette,
    onboarding::{TOOLS, action, card, joined, plural},
};

const MAX_AGENTS: u8 = 4;
const MAX_GOAL: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Choice {
    Stay,
    Cancel,
    Launch,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct NewSwarm {
    pub(crate) goal: String,
    pub(crate) agents: Vec<(usize, u8)>,
    pub(crate) selected: usize,
}

impl NewSwarm {
    pub(crate) fn new(connected: [bool; 5]) -> Self {
        Self {
            goal: String::new(),
            agents: (0..TOOLS.len())
                .filter(|i| connected.get(*i).copied().unwrap_or(false))
                .map(|i| (i, 1))
                .collect(),
            selected: 0,
        }
    }

    fn total(&self) -> usize {
        self.agents.iter().map(|(_, n)| usize::from(*n)).sum()
    }

    pub(crate) fn key(&mut self, key: KeyCode) -> Choice {
        match key {
            KeyCode::Esc => return Choice::Cancel,
            KeyCode::Enter if !self.goal.trim().is_empty() && self.total() > 0 => {
                return Choice::Launch;
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                self.selected = (self.selected + 1).min(self.agents.len().saturating_sub(1));
            }
            KeyCode::Left | KeyCode::Right => {
                if let Some((_, n)) = self.agents.get_mut(self.selected) {
                    *n = match key {
                        KeyCode::Left => n.saturating_sub(1),
                        _ => (*n + 1).min(MAX_AGENTS),
                    };
                }
            }
            KeyCode::Backspace => {
                self.goal.pop();
            }
            KeyCode::Char(c) if !c.is_control() && self.goal.chars().count() < MAX_GOAL => {
                self.goal.push(c);
            }
            _ => {}
        }
        Choice::Stay
    }

    fn status(&self, palette: Palette) -> Line<'static> {
        let picked: Vec<&str> = self
            .agents
            .iter()
            .filter(|(_, n)| *n > 0)
            .filter_map(|(i, _)| TOOLS.get(*i).map(|t| t.0))
            .collect();
        let agents = plural(self.total(), "agent", "agents");
        match (self.goal.trim().is_empty(), picked.len()) {
            _ if self.agents.is_empty() => Line::from("Connect an AI tool first.").dim(),
            (true, _) => Line::from("Type a goal to launch.").dim(),
            (false, 0) => Line::from("Add an agent with → to launch.").dim(),
            (false, 1) => action(
                palette,
                &format!("Launch {agents} with {}", joined(picked)),
                "",
            ),
            (false, n) => action(palette, &format!("Launch {agents} across {n} tools"), ""),
        }
    }
}

fn tail(text: &str, room: usize) -> String {
    if Line::from(text).width() <= room {
        return text.into();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 1;
    for c in text.chars().rev() {
        used += Line::from(c.to_string()).width();
        if used > room {
            break;
        }
        kept.push(c);
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

pub(crate) fn render(frame: &mut Frame, area: Rect, swarm: &NewSwarm, palette: Palette) {
    frame.buffer_mut().set_style(area, Style::default().dim());
    let room = usize::from(area.width.saturating_sub(8)).min(56);
    let cursor = Span::styled("▏", palette.accent());
    let goal = match swarm.goal.is_empty() {
        true => Line::from(vec![cursor, Span::raw("What should the agents do?").dim()]),
        false => Line::from(vec![
            Span::raw(tail(&swarm.goal, room.saturating_sub(1))),
            cursor,
        ]),
    };
    let mut lines = vec![
        Line::from(format!("{:<room$}", "Goal")).dim(),
        goal,
        Line::default(),
        Line::from("Agents").dim(),
    ];
    let shown = usize::from(area.height.saturating_sub(7)).clamp(1, swarm.agents.len().max(1));
    let first = swarm
        .selected
        .saturating_sub(shown - 1)
        .min(swarm.agents.len().saturating_sub(shown));
    for (row, (tool, count)) in swarm.agents.iter().enumerate().skip(first).take(shown) {
        let name = TOOLS.get(*tool).map_or("", |t| t.0);
        let line = Line::from(format!("{name:<14}{count:>2}"));
        lines.push(match row == swarm.selected {
            true => line.reversed(),
            false => line,
        });
    }
    lines.push(Line::default());
    lines.push(swarm.status(palette));
    lines.push(Line::from("↑↓ tool  ←→ agents  Esc cancel").dim());
    card(frame, area, palette, "New swarm", lines);
}

#[cfg(test)]
mod tests;
