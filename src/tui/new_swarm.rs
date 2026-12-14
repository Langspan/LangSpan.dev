use crossterm::event::KeyCode;
use ratatui::{Frame, layout::Rect};

use super::motion::Palette;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Stay,
    Cancel,
    Launch,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NewSwarm {
    pub(crate) goal: String,
    pub(crate) agents: Vec<(usize, u8)>,
    pub(crate) selected: usize,
}

impl NewSwarm {
    pub fn new(_connected: [bool; 5]) -> Self {
        Self {
            goal: String::new(),
            agents: Vec::new(),
            selected: 0,
        }
    }

    pub fn key(&mut self, _key: KeyCode) -> Choice {
        Choice::Stay
    }
}

pub fn render(_frame: &mut Frame, _area: Rect, _swarm: &NewSwarm, _palette: Palette) {}

#[cfg(test)]
mod tests;
