use super::{Destination, Live, Mode, Row, View, theme::focused};
use crossterm::event::KeyCode;
use langspan_core::{CLAUDE_CODE_HOST, MAX_SWARM};
use ratatui::{
    Frame,
    layout::Rect,
    widgets::{Clear, Paragraph, Wrap},
};
use std::{path::Path, process::Command, sync::LazyLock};

pub(super) const LABEL: &str = "Start a swarm";
pub(super) const GROUP: usize = super::SECTIONS.len();
pub(super) static ROW: LazyLock<Row> = LazyLock::new(|| Row::new("start".into(), LABEL.into()));

pub(super) fn overview_selection(data: &Live) -> usize {
    usize::from(cfg!(unix) && (!data.attention.is_empty() || !data.blocked_writes.is_empty()))
}

pub(super) fn remembered(state: &Path) -> usize {
    crate::swarm::load_choice(state)
        .filter(|choice| {
            choice.lead == CLAUDE_CODE_HOST
                && choice.with.len() < MAX_SWARM
                && choice.with.iter().all(|host| host == CLAUDE_CODE_HOST)
        })
        .map_or(1, |choice| choice.with.len())
}

pub(super) fn command(command: &mut Command, state: &Path, workers: usize) {
    command
        .arg("--state-dir")
        .arg(state)
        .args(["swarm", "start", "--lead", CLAUDE_CODE_HOST]);
    if workers > 0 {
        command
            .arg("--with")
            .arg(vec![CLAUDE_CODE_HOST; workers].join(","));
    }
}

impl View {
    pub(super) fn start_selected(&self) -> bool {
        cfg!(unix)
            && self.section == 0
            && self.filter.is_empty()
            && (self.quiet()
                || self
                    .rows()
                    .get(self.selection)
                    .is_some_and(|(group, _)| *group == GROUP))
    }

    pub(super) fn start_key(&mut self, workers: usize, code: KeyCode) -> bool {
        match code {
            KeyCode::Char('q') => return true,
            KeyCode::Esc => self.mode = Mode::Browse,
            KeyCode::Right | KeyCode::Char('+') => {
                self.mode = Mode::Start((workers + 1).min(MAX_SWARM - 1))
            }
            KeyCode::Left | KeyCode::Char('-') => {
                self.mode = Mode::Start(workers.saturating_sub(1))
            }
            KeyCode::Enter if self.tmux_error.is_none() => {
                self.destination = Some(Destination::Start(workers));
                return true;
            }
            _ => {}
        }
        false
    }

    pub(super) fn draw_start(&self, frame: &mut Frame<'_>, body: Rect, workers: usize) {
        let text = self.tmux_error.clone().unwrap_or_else(|| format!(
            "Lead: Claude Code\nOther Claude Code agents: {workers}\n\nHow far: until checks pass\nMode: Your settings"
        ));
        frame.render_widget(Clear, body);
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .block(focused(" Start a swarm ", &self.tones)),
            body,
        );
    }
}
