use super::{Destination, Live, Mode, Row, View, theme::focused};
use crate::swarm::Choice;
use crossterm::event::KeyCode;
use langspan_core::MAX_SWARM;
use ratatui::{
    Frame,
    layout::Rect,
    widgets::{Clear, Paragraph, Wrap},
};
use std::{
    path::Path,
    process::Command,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) const LABEL: &str = "Start a swarm";
pub(super) const GROUP: usize = super::SECTIONS.len();
pub(super) static ROW: LazyLock<Row> = LazyLock::new(|| Row::new("start".into(), LABEL.into()));
static SWARM_HOSTS: LazyLock<Vec<&str>> = LazyLock::new(crate::swarm::start_hosts);

pub(super) fn overview_selection(data: &Live) -> usize {
    usize::from(cfg!(unix) && (!data.attention.is_empty() || !data.blocked_writes.is_empty()))
}

pub(super) fn remembered(state: &Path) -> Choice {
    crate::swarm::load_choice(state)
        .filter(|choice| {
            SWARM_HOSTS.contains(&choice.lead.as_str())
                && choice.with.len() < MAX_SWARM
                && choice
                    .with
                    .iter()
                    .all(|host| SWARM_HOSTS.contains(&host.as_str()))
        })
        .unwrap_or_default()
}

pub(super) fn command(command: &mut Command, state: &Path, choice: &Choice) {
    command
        .arg("--state-dir")
        .arg(state)
        .args(["swarm", "start", "--lead", &choice.lead]);
    if !choice.with.is_empty() {
        command.arg("--with").arg(choice.with.join(","));
    }
}

#[derive(Default)]
pub(super) struct VersionProbe {
    result: Arc<OnceLock<Vec<String>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for VersionProbe {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl View {
    #[cfg(unix)]
    pub(super) fn probe_start_versions(&mut self) {
        let Mode::Start(choice, _) = &self.mode else {
            self.versions.clear();
            return;
        };
        for id in std::iter::once(&choice.lead).chain(&choice.with) {
            self.versions.entry(id.clone()).or_insert_with(|| {
                let probe = VersionProbe::default();
                let result = probe.result.clone();
                let cancel = probe.cancel.clone();
                let host = id.clone();
                std::thread::spawn(move || {
                    result.get_or_init(|| crate::swarm::installed_notices(&host, &cancel));
                });
                probe
            });
        }
    }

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

    pub(super) fn start_key(&mut self, code: KeyCode) -> bool {
        let Mode::Start(choice, selected) = &mut self.mode else {
            return false;
        };
        match code {
            KeyCode::Char('q') => return true,
            KeyCode::Esc => self.mode = Mode::Browse,
            KeyCode::Right | KeyCode::Char('+') if choice.with.len() + 1 < MAX_SWARM => {
                choice.with.push(choice.lead.clone())
            }
            KeyCode::Left | KeyCode::Char('-') => {
                choice.with.pop();
                *selected = (*selected).min(choice.with.len());
            }
            KeyCode::Up => *selected = selected.saturating_sub(1),
            KeyCode::Down => *selected = (*selected + 1).min(choice.with.len()),
            KeyCode::Char(' ') => {
                if let Some(host) = std::iter::once(&mut choice.lead)
                    .chain(&mut choice.with)
                    .nth(*selected)
                {
                    let next = SWARM_HOSTS
                        .iter()
                        .position(|id| id == host)
                        .map_or(0, |i| i + 1);
                    if let Some(id) = SWARM_HOSTS.get(next).or_else(|| SWARM_HOSTS.first()) {
                        *host = (*id).into();
                    }
                }
            }
            KeyCode::Enter if self.tmux_error.is_none() => {
                self.destination = Some(Destination::Start(choice.clone()));
                return true;
            }
            _ => {}
        }
        false
    }

    pub(super) fn draw_start(
        &self,
        frame: &mut Frame<'_>,
        body: Rect,
        choice: &Choice,
        selected: usize,
    ) {
        let text = self.tmux_error.clone().unwrap_or_else(|| {
            let mut rows = Vec::new();
            let mut notices = Vec::new();
            for (i, host) in std::iter::once(&choice.lead)
                .chain(&choice.with)
                .enumerate()
            {
                let role = if i == 0 {
                    "Lead".into()
                } else {
                    format!("Member {i}")
                };
                let name = crate::hosts::display_name(host);
                if let Some(messages) = self.versions.get(host).and_then(|v| v.result.get()) {
                    for notice in messages {
                        if !notices.contains(&notice.as_str()) {
                            notices.push(notice.as_str());
                        }
                    }
                }
                let cursor = if i == selected { "›" } else { " " };
                rows.push(format!("{cursor} {role}: {name}"));
            }
            notices.extend(crate::swarm::lead_notice(&choice.lead));
            rows.extend(notices.into_iter().map(str::to_owned));
            format!(
                "{}\n\nHow far: until checks pass\nMode: Your settings",
                rows.join("\n")
            )
        });
        frame.render_widget(Clear, body);
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .block(focused(" Start a swarm ", &self.tones)),
            body,
        );
    }
}
