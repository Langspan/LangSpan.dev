use crossterm::event::KeyCode;
use ratatui::Frame;

use super::motion::Palette;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Approve,
    Connecting,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Stay,
    Skip,
    Open,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Onboarding {
    pub(crate) tools: Vec<(usize, bool)>,
    pub(crate) selected: usize,
    pub(crate) progress: usize,
    pub(crate) phase: Phase,
}

impl Onboarding {
    pub fn new(_detected: [bool; 5]) -> Self {
        Self {
            tools: Vec::new(),
            selected: 0,
            progress: 0,
            phase: Phase::Approve,
        }
    }

    pub fn key(&mut self, _key: KeyCode) -> Outcome {
        Outcome::Stay
    }

    pub fn on_tick(&mut self) {}
}

pub fn render(_frame: &mut Frame, _setup: &Onboarding, _palette: Palette) {}

#[cfg(test)]
pub(crate) mod tests;
