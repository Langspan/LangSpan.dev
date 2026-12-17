use crossterm::event::KeyCode;

use super::model::SetupUpdate;

pub(super) const TOOLS: [(&str, &str); 5] = [
    ("Claude Code", "claude"),
    ("Codex", "codex"),
    ("Grok Build", "grok"),
    ("Antigravity", "antigravity"),
    ("Legacy CLI", "cursor"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Phase {
    Approve,
    Connecting,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Outcome {
    Stay,
    Skip,
    Open,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Onboarding {
    pub(crate) tools: Vec<(usize, bool)>,
    pub(crate) selected: usize,
    pub(crate) reached: [u8; 5],
    pub(crate) phase: Phase,
    pub(crate) fault: Option<String>,
    pub(crate) settled: bool,
}

impl Onboarding {
    pub(crate) fn new(detected: [bool; 5]) -> Self {
        Self {
            tools: (0..TOOLS.len())
                .filter(|i| detected.get(*i).copied().unwrap_or(false))
                .map(|i| (i, true))
                .collect(),
            selected: 0,
            reached: [0; 5],
            phase: Phase::Approve,
            fault: None,
            settled: false,
        }
    }

    pub(crate) fn chosen_ids(&self) -> Vec<usize> {
        self.tools
            .iter()
            .filter(|(_, on)| *on)
            .map(|(i, _)| *i)
            .collect()
    }

    fn chosen(&self) -> Vec<&'static str> {
        self.chosen_ids()
            .into_iter()
            .filter_map(|i| TOOLS.get(i).map(|t| t.0))
            .collect()
    }

    pub(crate) fn key(&mut self, key: KeyCode) -> Outcome {
        let last = self.tools.len().saturating_sub(1);
        match (self.phase, key) {
            (Phase::Done, KeyCode::Enter | KeyCode::Esc) => return Outcome::Open,
            (Phase::Connecting, KeyCode::Enter) if self.settled => return Outcome::Open,
            (_, KeyCode::Esc) => return Outcome::Skip,
            (Phase::Approve, KeyCode::Enter) if self.tools.is_empty() => return Outcome::Open,
            (Phase::Approve, KeyCode::Enter) if !self.chosen().is_empty() => {
                self.phase = Phase::Connecting;
                self.reached = [0; 5];
                self.fault = None;
            }
            (Phase::Approve, KeyCode::Up | KeyCode::Char('k')) => {
                self.selected = self.selected.saturating_sub(1);
            }
            (Phase::Approve, KeyCode::Down | KeyCode::Char('j')) => {
                self.selected = (self.selected + 1).min(last);
            }
            (Phase::Approve, KeyCode::Char(' ')) => {
                if let Some((_, on)) = self.tools.get_mut(self.selected) {
                    *on = !*on;
                }
            }
            _ => {}
        }
        Outcome::Stay
    }

    pub(crate) fn finish(&mut self, steps: &[(usize, u8)], note: Option<String>) {
        self.fault = note;
        self.settled = true;
        for (tool, step) in steps {
            if let Some(slot) = self.reached.get_mut(*tool) {
                *slot = (*step).min(2);
            }
        }
        if self
            .chosen_ids()
            .iter()
            .all(|i| self.reached.get(*i).is_some_and(|s| *s == 2))
        {
            self.phase = Phase::Done;
        }
    }

    pub(crate) fn fail(&mut self, message: String) {
        self.phase = Phase::Approve;
        self.fault = Some(message);
        self.settled = false;
    }

    pub(crate) fn apply(&mut self, update: SetupUpdate) {
        match update {
            SetupUpdate::Saved(tools) => {
                let chosen = self.chosen_ids();
                for tool in tools.into_iter().filter(|tool| chosen.contains(tool)) {
                    if self.phase == Phase::Connecting
                        && let Some(step) = self.reached.get_mut(tool)
                    {
                        *step = 1;
                    }
                }
            }
            SetupUpdate::Output(_) => {}
            SetupUpdate::Finished(steps, note) => self.finish(&steps, note),
            SetupUpdate::Failed(message) => self.fail(message),
        }
    }
}

pub(super) fn joined(mut names: Vec<&str>) -> String {
    match names.pop() {
        None => String::new(),
        Some(last) if names.is_empty() => last.into(),
        Some(last) if names.len() == 1 => format!("{} and {last}", names.join("")),
        Some(last) => format!("{}, and {last}", names.join(", ")),
    }
}

#[cfg(test)]
pub(crate) mod tests;
