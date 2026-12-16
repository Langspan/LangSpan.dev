use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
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
pub struct NewSwarm {
    pub(crate) goal: String,
    pub(crate) agents: Vec<(usize, u8)>,
    pub(crate) selected: usize,
    pub(crate) on_goal: bool,
    pub(crate) starting: bool,
    pub(crate) locked: bool,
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
            on_goal: true,
            starting: false,
            locked: false,
        }
    }

    fn tab(&mut self) {
        if self.on_goal && !self.agents.is_empty() {
            self.on_goal = false;
            self.selected = 0;
        } else if !self.on_goal && self.selected + 1 < self.agents.len() {
            self.selected += 1;
        } else {
            self.on_goal = true;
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
            KeyCode::Tab if !self.locked => self.tab(),
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right if self.locked => {}
            KeyCode::Up => {
                self.on_goal = false;
                self.selected = self.selected.saturating_sub(1);
            }
            KeyCode::Down => {
                self.on_goal = false;
                self.selected = (self.selected + 1).min(self.agents.len().saturating_sub(1));
            }
            KeyCode::Left | KeyCode::Right => {
                self.on_goal = false;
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
            _ if self.starting => Line::from(format!("Starting {agents}…")).dim(),
            _ if self.locked => action(palette, "Send the goal again", ""),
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

fn wrap(text: &str, room: usize) -> Vec<String> {
    let mut rows = vec![String::new()];
    for word in text.split_whitespace() {
        let full = rows.last().is_some_and(|row| {
            !row.is_empty() && Line::from(format!("{row} {word}")).width() > room
        });
        if full {
            rows.push(String::new());
        }
        if let Some(row) = rows.last_mut() {
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
        }
    }
    rows
}

fn tool_rows(swarm: &NewSwarm) -> Vec<Line<'static>> {
    let mut rows: Vec<Line<'static>> = swarm
        .agents
        .iter()
        .enumerate()
        .map(|(row, (tool, count))| {
            let name = TOOLS.get(*tool).map_or("", |t| t.0);
            let mark = if *count > 0 { "[x]" } else { "[ ]" };
            let agents = plural(usize::from(*count), "agent", "agents");
            let line = Line::from(format!("{mark} {name:<13}{agents}"));
            match !swarm.on_goal && row == swarm.selected {
                true => line.reversed(),
                false => line,
            }
        })
        .collect();
    for (tool, (name, _)) in TOOLS.iter().enumerate() {
        if swarm.agents.iter().any(|(offered, _)| *offered == tool) {
            continue;
        }
        let why = match super::model::tool_can_launch(tool) {
            true => "not connected · run langspan setup",
            false => "can't join a swarm yet",
        };
        rows.push(Line::from(format!("    {name:<13}{why}")).dim());
    }
    rows
}

pub(crate) fn render(frame: &mut Frame, area: Rect, swarm: &NewSwarm, palette: Palette) {
    render_with(frame, area, swarm, palette, None);
}

pub(crate) fn render_with(
    frame: &mut Frame,
    area: Rect,
    swarm: &NewSwarm,
    palette: Palette,
    error: Option<&str>,
) {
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
        Line::from("Tools   only the ones connected here").dim(),
    ];
    let problem: Vec<Line> = error
        .map(|text| wrap(&format!("! {text}"), room))
        .unwrap_or_default()
        .into_iter()
        .map(|row| Line::from(row).style(palette.ink(Some(Color::Red))))
        .collect();
    let rows = tool_rows(swarm);
    let spare = usize::from(area.height.saturating_sub(7)).saturating_sub(problem.len());
    let shown = spare.clamp(1, rows.len().max(1));
    let first = swarm
        .selected
        .saturating_sub(shown - 1)
        .min(rows.len().saturating_sub(shown));
    lines.extend(rows.into_iter().skip(first).take(shown));
    lines.push(Line::default());
    lines.push(swarm.status(palette));
    lines.extend(problem);
    lines.push(
        Line::from(match swarm.starting {
            true => "Starting · the agents appear on 1 Progress",
            false => "⏎ start    Tab next field    Esc cancel",
        })
        .dim(),
    );
    card(frame, area, palette, "New swarm", lines);
}

#[cfg(test)]
mod tests;
