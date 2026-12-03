//! Read-only terminal view of the local coordinator.
mod chart;
mod value;
mod value_detail;

use crate::dashboard::terminal::{Live, Reader, Row};
use crossterm::{
    cursor::{Hide, Show},
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, List, ListItem, ListState, Padding, Paragraph},
};
use std::{
    collections::{HashMap, HashSet},
    io::{self, IsTerminal},
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const REFRESH: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_secs(6);
/// How often the Value section reads its figures again while it is open.
const VALUE_REFRESH: Duration = Duration::from_secs(60);
const SECTIONS: [&str; 8] = [
    "Overview",
    "Refusals",
    "Queue",
    "Active holds",
    "Agents",
    "Workspaces",
    "Activity",
    "Value",
];
/// The section of delivery figures, drawn as text instead of a list.
const VALUE: usize = 7;
const EMPTY: [&str; 8] = [
    "No recent activity",
    "No recent write refusals",
    "Landing queue is empty",
    "No active write holds",
    "No agents",
    "No workspaces",
    "No recent activity",
    "",
];
const CORAL: Color = Color::Rgb(216, 120, 89);
const SLATE: Color = Color::Rgb(161, 161, 170);
/// Where the section rail starts: wide enough for a rail and a readable list.
const RAIL: u16 = 100;
/// Section names short enough for one row of tabs at 80 columns.
const TABS: [&str; 8] = [
    "Overview",
    "Refusals",
    "Queue",
    "Holds",
    "Agents",
    "Workspaces",
    "Activity",
    "Value",
];
const HEADINGS: [&str; 8] = [
    "",
    "Recent write refusals",
    "Landing queue",
    "Active write holders",
    "Agents",
    "Workspaces",
    "Recent activity",
    "",
];

fn sections(live: &Live) -> [&[Row]; 6] {
    [
        &live.blocked_writes,
        &live.landing_queue,
        &live.held_writes,
        &live.agents,
        &live.workspaces,
        &live.activity,
    ]
}

enum Destination {
    Setup,
    Web,
}

#[derive(Default)]
enum Mode {
    #[default]
    Browse,
    Filter,
    Details(String),
    Help,
}

#[derive(Default)]
struct View {
    data: Option<Live>,
    updated: Option<Instant>,
    error: Option<String>,
    section: usize,
    destination: Option<Destination>,
    colors: bool,
    animate: bool,
    changed: HashSet<(usize, String)>,
    selection: usize,
    list: ListState,
    filter: String,
    mode: Mode,
    scroll: u16,
    page: usize,
    /// The Value section's last answer, and when it was asked for.
    value: Option<serde_json::Value>,
    value_asked: Option<Instant>,
    /// The Value section's tables and folded charts are shown.
    value_open: bool,
    /// The line each Value section's heading is on, as last drawn.
    value_marks: Vec<usize>,
}

impl View {
    fn rows(&self) -> Vec<(usize, &Row)> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let needle = self.filter.to_lowercase();
        let mut result = Vec::new();
        // An 80×24 overview can hold five groups with these limits, including their headings.
        let limits = [2, 2, 1, 3, usize::from(data.agents.is_empty()), 4];
        for (source, rows) in sections(data).into_iter().enumerate() {
            let group = source + 1;
            if self.section != 0 && self.section != group {
                continue;
            }
            let limit = if self.section == 0 {
                limits[source]
            } else {
                usize::MAX
            };
            result.extend(
                rows.iter()
                    .filter(|row| needle.is_empty() || row.label.to_lowercase().contains(&needle))
                    .take(limit)
                    .map(|r| (group, r)),
            );
        }
        result
    }

    fn update(&mut self, result: Result<Live, crate::Error>) {
        match result {
            Ok(data) => {
                self.changed.clear();
                if let Some(old) = &self.data
                    && self.animate
                {
                    for (i, (before, after)) in
                        sections(old).into_iter().zip(sections(&data)).enumerate()
                    {
                        let labels: HashMap<_, _> =
                            before.iter().map(|r| (&r.key, &r.label)).collect();
                        self.changed.extend(
                            after
                                .iter()
                                .filter(|r| labels.get(&r.key) != Some(&&r.label))
                                .map(|r| (i + 1, r.key.clone())),
                        );
                    }
                }
                let selected = self
                    .rows()
                    .get(self.selection)
                    .map(|(group, row)| (*group, row.key.clone()));
                self.data = Some(data);
                self.selection = {
                    let rows = self.rows();
                    selected
                        .as_ref()
                        .and_then(|(group, key)| {
                            rows.iter().position(|(g, r)| g == group && &r.key == key)
                        })
                        .unwrap_or_else(|| self.selection.min(rows.len().saturating_sub(1)))
                };
                self.error = None;
                self.updated = Some(Instant::now());
            }
            Err(error) => {
                self.error = Some(
                    error
                        .to_string()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(240)
                        .collect(),
                )
            }
        }
    }

    fn status(&self, now: Instant) -> String {
        match (self.updated, &self.error) {
            (None, Some(e)) => format!("Coordinator unavailable · {e}"),
            (None, None) => "Connecting to coordinator…".into(),
            (Some(at), error) => {
                let elapsed = now.saturating_duration_since(at);
                if elapsed >= STALE || error.is_some() {
                    let reason = error
                        .as_ref()
                        .map(|e| format!(" · {e}"))
                        .unwrap_or_default();
                    format!("Stale · last updated {}s ago{reason}", elapsed.as_secs())
                } else {
                    "Live".into()
                }
            }
        }
    }

    fn switch(&mut self, section: usize) {
        self.section = section;
        self.scroll = 0;
        self.selection = 0;
        self.list = ListState::default();
    }

    // Return true to leave the alternate screen.
    fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return true;
        }
        if matches!(self.mode, Mode::Filter) {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.mode = Mode::Browse,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) if !c.is_control() => self.filter.push(c),
                _ => {}
            }
            self.selection = 0;
            return false;
        }
        if key.code == KeyCode::Char('q') {
            return true;
        }
        if matches!(self.mode, Mode::Help) {
            let destination = match key.code {
                KeyCode::Char('s' | 'S') => Some(Destination::Setup),
                KeyCode::Char('w' | 'W') => Some(Destination::Web),
                _ => None,
            };
            if destination.is_some() {
                self.destination = destination;
                return true;
            }
        }
        if matches!(self.mode, Mode::Details(_) | Mode::Help) {
            let page = self.page.max(1).min(u16::MAX as usize) as u16;
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') => self.mode = Mode::Browse,
                KeyCode::Down | KeyCode::Char('j') => self.scroll = self.scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::PageDown => self.scroll = self.scroll.saturating_add(page),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(page),
                KeyCode::Home => self.scroll = 0,
                _ => {}
            }
            return false;
        }
        if self.section == VALUE {
            let page = self.page.max(1).min(u16::MAX as usize) as u16;
            match key.code {
                KeyCode::Down | KeyCode::Char('j') => self.scroll = self.scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::PageDown => self.scroll = self.scroll.saturating_add(page),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(page),
                KeyCode::Home => self.scroll = 0,
                KeyCode::Char('r') => self.value_asked = None,
                KeyCode::Char('t') => self.value_open = !self.value_open,
                KeyCode::Char(']') => {
                    let at = usize::from(self.scroll);
                    if let Some(next) = self.value_marks.iter().find(|m| **m > at) {
                        self.scroll = u16::try_from(*next).unwrap_or(u16::MAX);
                    }
                }
                KeyCode::Char('[') => {
                    let at = usize::from(self.scroll);
                    let back = self.value_marks.iter().rev().find(|m| **m < at);
                    self.scroll = back.map_or(0, |m| u16::try_from(*m).unwrap_or(u16::MAX));
                }
                KeyCode::Enter | KeyCode::Char('/') => {}
                _ => return self.browse(key),
            }
            return false;
        }
        self.browse(key)
    }

    /// The keys of a section's list, and the keys every section shares.
    fn browse(&mut self, key: KeyEvent) -> bool {
        let last = self.rows().len().saturating_sub(1);
        match key.code {
            KeyCode::Tab | KeyCode::Right => self.switch((self.section + 1) % SECTIONS.len()),
            KeyCode::BackTab | KeyCode::Left => {
                self.switch((self.section + SECTIONS.len() - 1) % SECTIONS.len())
            }
            KeyCode::Char(c @ '0'..='7') => self.switch((c as u8 - b'0') as usize),
            KeyCode::Up | KeyCode::Char('k') => self.selection = self.selection.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.selection = self.selection.saturating_add(1).min(last)
            }
            KeyCode::Home => self.selection = 0,
            KeyCode::End => self.selection = last,
            KeyCode::PageDown => {
                self.selection = self.selection.saturating_add(self.page.max(1)).min(last)
            }
            KeyCode::PageUp => self.selection = self.selection.saturating_sub(self.page.max(1)),
            KeyCode::Char('/') => self.mode = Mode::Filter,
            KeyCode::Esc => {
                self.filter.clear();
                self.selection = 0;
            }
            KeyCode::Char('?') => {
                self.scroll = 0;
                self.mode = Mode::Help;
            }
            KeyCode::Enter => {
                if let Some((_, row)) = self.rows().get(self.selection) {
                    self.mode = Mode::Details(row.label.clone());
                    self.scroll = 0;
                }
            }
            _ => {}
        }
        false
    }

    fn tones(&self) -> Tones {
        let paint = |color: Color| {
            if self.colors {
                Style::new().fg(color)
            } else {
                Style::new()
            }
        };
        Tones {
            accent: paint(CORAL),
            muted: if self.colors {
                Style::new().fg(SLATE)
            } else {
                Style::new()
            },
            good: paint(Color::Green),
            warn: paint(Color::Yellow),
            bad: paint(Color::Red),
        }
    }

    /// The count a section shows in the rail and tabs.
    fn count(&self, section: usize) -> Option<usize> {
        let data = self.data.as_ref()?;
        if section == VALUE {
            return None;
        }
        Some(if section == 0 {
            data.blocked_writes.len() + data.held_writes.len() + data.landing_queue.len()
        } else {
            sections(data)[section - 1].len()
        })
    }

    fn draw(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.width < 18 || area.height < 5 {
            frame.render_widget(Paragraph::new("LangSpan Live\nResize · q quits"), area);
            return;
        }
        let t = self.tones();
        let rail = area.width >= RAIL;
        let [header, tabs, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(if rail { 0 } else { 1 }),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(area);
        self.draw_header(frame, header, &t);
        let body = if rail {
            let [side, main] =
                Layout::horizontal([Constraint::Length(24), Constraint::Min(1)]).areas(body);
            self.draw_rail(frame, side, &t);
            main
        } else {
            self.draw_tabs(frame, tabs, &t);
            body
        };
        self.page = usize::from(body.height.saturating_sub(2).max(1));
        let hints: &[(&str, &str)] = match &self.mode {
            Mode::Help => {
                // Keys in an aligned column, so the list scans like a table.
                let width = HELP
                    .lines()
                    .filter_map(|l| l.split_once("  "))
                    .map(|(k, _)| k.chars().count())
                    .max()
                    .unwrap_or(0);
                let table = HELP
                    .lines()
                    .map(|l| match l.split_once("  ") {
                        Some((key, what)) => format!("{key:<width$}   {what}"),
                        None => l.to_owned(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                self.reading(frame, body, "Keys", &table);
                &[("esc", "back"), ("↑↓", "scroll"), ("q", "quit")]
            }
            Mode::Details(detail) => {
                let detail = detail.replace(" · ", "\n");
                self.reading(frame, body, SECTIONS[self.section], &detail);
                &[("esc", "back"), ("↑↓", "scroll"), ("q", "quit")]
            }
            Mode::Browse | Mode::Filter if self.section == VALUE => {
                self.draw_value(frame, body, &t);
                if area.width < 54 {
                    &[("tab", "section"), ("?", "keys"), ("q", "quit")]
                } else {
                    &[
                        ("0-7", "section"),
                        ("↑↓", "scroll"),
                        ("[ ]", "section"),
                        (
                            "t",
                            if self.value_open {
                                "hide tables"
                            } else {
                                "tables"
                            },
                        ),
                        ("r", "read again"),
                        ("?", "keys"),
                        ("q", "quit"),
                    ]
                }
            }
            Mode::Browse | Mode::Filter => {
                if body.width >= 88 && !self.rows().is_empty() {
                    let [list, detail] = Layout::horizontal([
                        Constraint::Percentage(58),
                        Constraint::Percentage(42),
                    ])
                    .spacing(1)
                    .areas(body);
                    self.draw_list(frame, list, &t);
                    if let Some((_, row)) = self.rows().get(self.selection) {
                        let block = panel(" Details ", &t);
                        let width = block.inner(detail).width.max(1);
                        let lines = wrap_details(&row.label.replace(" · ", "\n"), width);
                        frame.render_widget(Paragraph::new(lines).block(block), detail);
                    }
                } else {
                    self.draw_list(frame, body, &t);
                }
                if matches!(self.mode, Mode::Filter) {
                    &[("type", "to filter"), ("enter", "keep"), ("esc", "clear")]
                } else if area.width < 54 {
                    &[("tab", "section"), ("?", "keys"), ("q", "quit")]
                } else {
                    &[
                        ("0-7", "section"),
                        ("↑↓", "select"),
                        ("enter", "details"),
                        ("/", "filter"),
                        ("?", "keys"),
                        ("q", "quit"),
                    ]
                }
            }
        };
        let mut spans = vec![Span::raw(" ")];
        for (key, what) in hints {
            spans.push(Span::styled(*key, Style::new().bold()));
            spans.push(Span::styled(format!(" {what}   "), t.muted));
        }
        if matches!(self.mode, Mode::Filter) {
            spans.push(Span::styled(format!("/{}▏", self.filter), t.accent));
        }
        frame.render_widget(Line::from(spans), footer);
    }

    fn draw_header(&self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        frame.render_widget(
            Line::from(vec![
                Span::styled(" ◆ ", t.accent),
                Span::styled("LangSpan Live", Style::new().bold()),
            ]),
            area,
        );
        let status = self.status(Instant::now());
        let (mark, tone) = if status == "Live" {
            ("●", t.good)
        } else if self.updated.is_none() && self.error.is_some() {
            ("✗", t.bad)
        } else {
            ("◌", t.warn)
        };
        // The title keeps its place: a long reason is cut, and the body says it whole.
        let room = usize::from(area.width).saturating_sub(22);
        let mut said: String = status.to_lowercase().chars().take(room).collect();
        if said.chars().count() < status.chars().count() {
            said.pop();
            said.push('…');
        }
        let mut right = vec![
            Span::styled(format!("{mark} "), tone),
            Span::styled(said, tone),
        ];
        if let Some(data) = &self.data
            && area.width >= 60
        {
            right.push(Span::styled(
                format!(
                    "  ·  {} agents  ·  {} holds  ·  queue {} ",
                    data.active_agents,
                    data.held_writes.len(),
                    data.landing_queue.len()
                ),
                t.muted,
            ));
        }
        if area.width >= 40 {
            frame.render_widget(Line::from(right).right_aligned(), area);
        }
    }

    fn draw_rail(&self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let mut lines = vec![Line::raw("")];
        for (index, name) in SECTIONS.iter().enumerate() {
            if index == 1 {
                lines.push(Line::raw(""));
                lines.push(Line::styled("  Needs attention", t.muted));
            } else if index == 4 {
                lines.push(Line::raw(""));
                lines.push(Line::styled("  Work", t.muted));
            } else if index == VALUE {
                lines.push(Line::raw(""));
                lines.push(Line::styled("  Outcomes", t.muted));
            }
            let current = index == self.section;
            let count = self
                .count(index)
                .filter(|n| *n > 0)
                .map(|n| n.to_string())
                .unwrap_or_default();
            let pointer = if current { "›" } else { " " };
            let style = if current {
                t.accent.bold()
            } else {
                Style::new()
            };
            lines.push(Line::from(vec![
                Span::styled(format!(" {pointer} "), t.accent),
                Span::styled(format!("{index} "), t.muted),
                Span::styled(format!("{name:<14}"), style),
                Span::styled(format!("{count:>3}"), if current { style } else { t.muted }),
            ]));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn draw_tabs(&self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let mut labels = Vec::new();
        if area.width < 70 {
            labels.push(Span::styled(
                format!(" ‹ {} {} ›", self.section, SECTIONS[self.section]),
                t.accent.bold(),
            ));
        } else {
            labels.push(Span::raw(" "));
            for (index, name) in TABS.iter().enumerate() {
                let label = match self.count(index).filter(|n| *n > 0 && index > 0) {
                    Some(n) if area.width >= 96 => format!("{index} {name} {n}"),
                    _ if area.width >= 90 => format!("{index} {name}"),
                    _ => (*name).to_owned(),
                };
                let style = if index == self.section {
                    t.accent.bold().underlined()
                } else {
                    t.muted
                };
                labels.push(Span::styled(label, style));
                labels.push(Span::raw("  "));
            }
        }
        frame.render_widget(Line::from(labels), area);
    }

    /// The Value section: the delivery figures, or why there are none yet.
    fn draw_value(&mut self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let block = panel(" Value delivery ", t);
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let (lines, marks) = match &self.value {
            Some(answer) => value::lines(answer, t, inside.width, self.value_open),
            None => (
                vec![
                    Line::raw(""),
                    Line::styled(
                        "◌ Reading releases, the work mix and the coordinator's log…",
                        t.muted,
                    ),
                ],
                Vec::new(),
            ),
        };
        self.value_marks = marks;
        let max = lines.len().saturating_sub(usize::from(inside.height));
        self.scroll = self.scroll.min(u16::try_from(max).unwrap_or(u16::MAX));
        // Prose is wrapped already; a chart or table wider than the panel is cut, not broken.
        let paragraph = Paragraph::new(lines);
        frame.render_widget(paragraph.scroll((self.scroll, 0)), inside);
    }

    fn reading(&mut self, frame: &mut Frame<'_>, area: Rect, label: &str, text: &str) {
        let t = self.tones();
        let block = panel(&format!(" {label} "), &t);
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let lines = wrap_details(text, inside.width.max(1));
        let max = lines.len().saturating_sub(usize::from(inside.height));
        self.scroll = self.scroll.min(u16::try_from(max).unwrap_or(u16::MAX));
        let paragraph = Paragraph::new(lines);
        frame.render_widget(paragraph.scroll((self.scroll, 0)), inside);
    }

    fn draw_list(&mut self, frame: &mut Frame<'_>, body: Rect, t: &Tones) {
        let mut state = std::mem::take(&mut self.list);
        let rows = self.rows();
        let title = if self.filter.is_empty() {
            format!(" {} ", SECTIONS[self.section])
        } else {
            format!(
                " {} · {} matching “{}” ",
                SECTIONS[self.section],
                rows.len(),
                self.filter
            )
        };
        let block = panel(&title, t);
        if rows.is_empty() {
            let mut lines = vec![Line::raw("")];
            if let (None, Some(error)) = (&self.data, &self.error) {
                lines.push(Line::styled(" ✗ The coordinator is not reachable.", t.bad));
                lines.push(Line::styled(format!("   {error}"), t.muted));
                lines.push(Line::raw(""));
                lines.push(Line::raw("   Start it:     langspan daemon"));
                lines.push(Line::raw("   Find out why: langspan doctor"));
            } else if self.data.is_none() {
                lines.push(Line::styled(" ◌ Waiting for coordinator data", t.muted));
            } else if self.filter.is_empty() {
                lines.push(Line::raw(format!(" {}", EMPTY[self.section])));
                lines.push(Line::styled(format!(" {}", TEACH[self.section]), t.muted));
            } else {
                lines.push(Line::raw(" No matches"));
            }
            frame.render_widget(Paragraph::new(lines).block(block), body);
        } else {
            let flash = self.animate
                && self
                    .updated
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(750));
            let mut items = Vec::new();
            let mut previous_group = 0;
            for (i, (group, row)) in rows.into_iter().enumerate() {
                if self.section == 0 && previous_group != group {
                    if previous_group != 0 {
                        items.push(ListItem::new(""));
                    }
                    let count = self.count(group).unwrap_or(0);
                    items.push(ListItem::new(Line::from(vec![
                        Span::styled(HEADINGS[group], t.accent.bold()),
                        Span::styled(format!("  {count}"), t.muted),
                    ])));
                }
                previous_group = group;
                if i == self.selection {
                    state.select(Some(items.len()));
                }
                // The subject on the first line, the details dimmed under it.
                let item = match row.label.split_once(" · ") {
                    Some((subject, rest)) => ListItem::new(Text::from(vec![
                        Line::raw(subject.to_owned()),
                        Line::styled(format!("  {rest}"), t.muted),
                    ])),
                    None => ListItem::new(row.label.as_str()),
                };
                items.push(
                    if flash && self.changed.contains(&(group, row.key.clone())) {
                        item.style(t.accent.bold())
                    } else {
                        item
                    },
                );
            }
            let highlight = if self.colors {
                Style::new().bold()
            } else {
                Style::new().add_modifier(Modifier::REVERSED)
            };
            let list = List::new(items)
                .block(block)
                .highlight_symbol(Span::styled("› ", t.accent))
                .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
                .highlight_style(highlight);
            frame.render_stateful_widget(list, body, &mut state);
        }
        self.list = state;
    }
}

struct Tones {
    accent: Style,
    muted: Style,
    good: Style,
    warn: Style,
    bad: Style,
}

/// A rounded panel with a quiet border, so content carries the weight.
fn panel<'a>(title: &str, t: &Tones) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.muted)
        .padding(Padding::horizontal(1))
        .title(Span::styled(title.to_owned(), Style::new().bold()))
}

/// One line under each empty section: what would appear there, and when.
const TEACH: [&str; 8] = [
    "Refusals, holds and landings appear here as agents work.",
    "When two agents edit the same lines, the second is refused here with the name of the first.",
    "Commits waiting for their turn to land on the integration branch appear here.",
    "A file appears here while an agent holds it for an edit it has not saved.",
    "Agent sessions appear after their first hook in this checkout.",
    "A checkout appears after an agent starts a session in it.",
    "Edits, briefings and landings appear here as they happen.",
    "",
];

fn wrap_details(text: &str, width: u16) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for source in text.split('\n') {
        let mut line = String::new();
        let mut columns = 0;
        for glyph in Span::raw(source).styled_graphemes(Style::default()) {
            let size = Span::raw(glyph.symbol).width();
            if columns + size > usize::from(width) && !line.is_empty() {
                lines.push(Line::from(std::mem::take(&mut line)));
                columns = 0;
            }
            line.push_str(glyph.symbol);
            columns += size;
        }
        lines.push(Line::from(line));
    }
    lines
}

const HELP: &str = "Tab / Shift-Tab or ← / →  Switch section\n0  Overview\n1–7  Open a section (7 is Value)\n↑ / ↓ or k / j  Select a row\nPgUp / PgDn  Move a page\nHome / End  First or last row\nr  Read the Value figures again\n[ / ]  Previous or next part of Value\nt  Show or hide Value's tables and charts by window\nEnter  Show the full selected row\n/  Filter the current list as you type\nEnter / Esc  Finish typing a filter\nEsc in the list  Clear the filter\n?  Show keys\nS  Leave Live and open setup\nW  Leave Live and open the web dashboard\nq or Ctrl-C  Quit";

struct Screen;

/// While Live draws, standard error goes to `live.log` in the state
/// directory, owner-only and rewritten by each run, so a log line of the
/// Value reader, or anything Git or `gh` writes there, never lands on the
/// screen. Dropping it puts standard error back.
#[cfg(unix)]
struct Quiet(std::os::fd::OwnedFd);

#[cfg(unix)]
impl Quiet {
    fn start(state: &Path) -> Result<Self, crate::Error> {
        use std::os::{fd::AsFd, unix::fs::OpenOptionsExt};
        let saved = rustix::io::dup(io::stderr().as_fd()).map_err(io::Error::from)?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(state.join("live.log"))?;
        rustix::stdio::dup2_stderr(&log).map_err(io::Error::from)?;
        Ok(Self(saved))
    }
}

#[cfg(unix)]
impl Drop for Quiet {
    fn drop(&mut self) {
        let _ = rustix::stdio::dup2_stderr(&self.0);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
    }
}

pub fn run(state: &Path) -> Result<u8, crate::Error> {
    let Some(destination) = interactive(state)? else {
        return Ok(0);
    };
    let mut command = Command::new(std::env::current_exe()?);
    match destination {
        Destination::Setup => {
            command
                .env("LANGSPAN_STATE_DIR", state)
                .args(["setup", "--interactive"]);
        }
        Destination::Web => {
            command
                .arg("--state-dir")
                .arg(state)
                .args(["dashboard", "--open"]);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // interactive() has already restored the screen and dropped the reader channels.
        Err(command.exec().into())
    }
    #[cfg(not(unix))]
    {
        Ok(command
            .status()?
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1))
    }
}

fn interactive(state: &Path) -> Result<Option<Destination>, crate::Error> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("LangSpan Live needs an interactive terminal.".into());
    }
    #[cfg(unix)]
    let signals = crate::cli::exit_signals::ExitSignals::install()?;
    enable_raw_mode()?;
    let _screen = Screen;
    #[cfg(unix)]
    let _quiet = Quiet::start(state)?;
    execute!(io::stdout(), EnterAlternateScreen, Hide)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    let state = state.to_owned();
    let values = value_reader(&state)?;
    let (refresh, requests) = mpsc::channel();
    let (send, updates) = mpsc::channel();
    thread::Builder::new()
        .name("langspan-live-reader".into())
        .spawn(move || {
            let mut reader = Reader::default();
            while requests.recv().is_ok() {
                if send.send(reader.read(&state)).is_err() {
                    break;
                }
            }
        })?;
    let colors = std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM")
            .map(|term| term != "dumb")
            .unwrap_or(false);
    let mut view = View {
        colors,
        animate: colors && std::env::var_os("LANGSPAN_NO_ANIMATION").is_none(),
        ..View::default()
    };
    refresh.send(())?;
    let mut next = None;
    loop {
        #[cfg(unix)]
        if signals.requested() {
            return Ok(None);
        }
        match updates.try_recv() {
            Ok(result) => {
                view.update(result);
                next = Some(Instant::now() + REFRESH);
            }
            Err(mpsc::TryRecvError::Disconnected) => return Err("Live reader stopped.".into()),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if let Ok(answer) = values.1.try_recv() {
            view.value = Some(answer);
        }
        if view.section == VALUE
            && view
                .value_asked
                .is_none_or(|at| at.elapsed() >= VALUE_REFRESH)
        {
            view.value_asked = Some(Instant::now());
            values.0.send(())?;
        }
        if next.is_some_and(|deadline| Instant::now() >= deadline) {
            refresh.send(())?;
            next = None;
        }
        terminal.draw(|f| view.draw(f))?;
        if event::poll(Duration::from_millis(150))?
            && let Event::Key(key) = event::read()?
            && view.key(key)
        {
            return Ok(view.destination);
        }
    }
}

/// The Value section's reader: on each request, the figures `/api/value`
/// gives for the repository Live was started in, with the coordinator's log
/// folded on from the last request. It runs Git and, once turned on, `gh`,
/// so it reads only while the section is open.
fn value_reader(
    state: &Path,
) -> Result<(mpsc::Sender<()>, mpsc::Receiver<serde_json::Value>), crate::Error> {
    let (ask, requests) = mpsc::channel::<()>();
    let (send, answers) = mpsc::channel();
    let sources = crate::value::Sources {
        state_dir: state.to_owned(),
        root: std::env::current_dir()?,
        onto: None,
        claude_dir: crate::install::detect::UserHome::new(None)
            .map(|home| home.files(crate::install::Vendor::ClaudeCode).config_dir)
            .map_err(|error| error.to_string()),
        github: Default::default(),
    };
    thread::Builder::new()
        .name("langspan-live-value".into())
        .spawn(move || {
            let mut log = crate::value::Log::default();
            while requests.recv().is_ok() {
                let answer = crate::dashboard::value_answer(&sources.state_dir, &sources, &mut log);
                if send.send(answer).is_err() {
                    break;
                }
            }
        })?;
    Ok((ask, answers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn snapshot(holders: &[(&str, &str)]) -> Live {
        Live {
            active_agents: 2,
            agents: vec![],
            workspaces: vec![],
            landing_queue: vec![],
            activity: vec![],
            blocked_writes: vec![],
            held_writes: holders
                .iter()
                .map(|(key, label)| Row {
                    key: (*key).to_owned(),
                    label: (*label).to_owned(),
                })
                .collect(),
        }
    }

    fn press(view: &mut View, key: KeyCode) -> bool {
        view.key(KeyEvent::new(key, KeyModifiers::NONE))
    }

    #[test]
    fn selection_tracks_the_holder_key_across_updates_and_failures() {
        let mut view = View::default();
        view.update(Ok(snapshot(&[("one", "first"), ("two", "second")])));
        press(&mut view, KeyCode::Char('3'));
        press(&mut view, KeyCode::Down);
        view.update(Ok(snapshot(&[("two", "second updated"), ("one", "first")])));
        assert_eq!(view.selection, 0);
        view.update(Err("read failed".into()));
        assert!(view.status(Instant::now()).contains("Stale"));
        press(&mut view, KeyCode::Enter);
        assert!(matches!(view.mode, Mode::Details(ref s) if s == "second updated"));
        press(&mut view, KeyCode::Esc);
        press(&mut view, KeyCode::Char('/'));
        press(&mut view, KeyCode::Char('Q'));
        assert!(view.rows().is_empty());
        press(&mut view, KeyCode::Enter);
        press(&mut view, KeyCode::Esc);
        assert_eq!(view.rows().len(), 2);
        assert!(press(&mut view, KeyCode::Char('q')));
    }

    #[test]
    fn overview_shows_mixed_attention_agents_and_recent_rows_at_eighty_columns() {
        let mut data = snapshot(&[("writer", "guide.txt held by writer")]);
        let row = |key: &str, label: &str| Row {
            key: key.into(),
            label: label.into(),
        };
        data.landing_queue.push(row("ticket", "Queued change"));
        data.blocked_writes.push(row(
            "refusal",
            "guide.txt · held by writer · reviewer refused",
        ));
        data.agents.push(row("writer", "writer · updating guide"));
        data.activity.push(row("recent", "Session started"));
        let mut view = View::default();
        view.update(Ok(data));
        assert_eq!(SECTIONS[view.section], "Overview");
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| view.draw(f)).unwrap();
        let buf = terminal.backend().buffer();
        let screen: String = buf.content().iter().map(|c| c.symbol()).collect();
        for text in [
            "Recent write refusals",
            "held by writer · reviewer refused",
            "Landing queue",
            "Queued change",
            "Agents",
            "updating guide",
            "Recent activity",
            "Session started",
        ] {
            assert!(screen.contains(text), "missing {text}");
        }
        press(&mut view, KeyCode::Down);
        press(&mut view, KeyCode::Enter);
        assert!(matches!(view.mode, Mode::Details(ref s) if s == "Queued change"));
        press(&mut view, KeyCode::Esc);
        press(&mut view, KeyCode::Char('3'));
        assert_eq!(SECTIONS[view.section], "Active holds");
        press(&mut view, KeyCode::Char('0'));
        assert_eq!(SECTIONS[view.section], "Overview");
        press(&mut view, KeyCode::Char('?'));
        assert!(press(&mut view, KeyCode::Char('s')));
        assert!(matches!(view.destination, Some(Destination::Setup)));
    }

    #[test]
    fn small_layout_and_grapheme_wrapping_keep_details_accessible() {
        let mut view = View::default();
        view.update(Ok(snapshot(&[("hold", "writer holds src/lib.rs")])));
        for (width, height) in [(12, 3), (26, 7), (80, 24), (112, 24)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| view.draw(f)).unwrap();
            if width >= 26 {
                let buf = terminal.backend().buffer();
                let screen: String = buf.content().iter().map(|c| c.symbol()).collect();
                assert!(screen.contains("writer holds"));
                if width >= 110 {
                    assert!(screen.contains("Details"));
                }
            }
        }
        assert_eq!(
            wrap_details("a界b\ne\u{301}x", 3)
                .iter()
                .map(Line::to_string)
                .collect::<Vec<_>>(),
            ["a界", "b", "e\u{301}x"]
        );
    }

    #[test]
    fn value_section_draws_the_figures_scrolls_and_asks_again_on_r() {
        let mut view = View::default();
        view.update(Ok(snapshot(&[])));
        press(&mut view, KeyCode::Char('7'));
        assert_eq!(SECTIONS[view.section], "Value");
        let draw = |view: &mut View, width, height| {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|f| view.draw(f)).unwrap();
            let buf = terminal.backend().buffer();
            buf.content().iter().map(|c| c.symbol()).collect::<String>()
        };
        assert!(draw(&mut view, 80, 24).contains("Reading releases"));
        view.value = Some(value::tests::answer());
        let narrow = draw(&mut view, 80, 24);
        for text in [
            "Value delivery",
            "Value delivered",
            "v0.41.0",
            "Overview  Refusals",
            "read again",
        ] {
            assert!(narrow.contains(text), "missing {text:?}");
        }
        let wide = draw(&mut view, 120, 200);
        for text in [
            "Outcomes",
            "Delivery performance",
            "Work mix",
            "Coordination",
        ] {
            assert!(wide.contains(text), "missing {text:?}");
        }
        press(&mut view, KeyCode::Down);
        draw(&mut view, 80, 24);
        assert_eq!(view.scroll, 1);
        view.value_asked = Some(Instant::now());
        press(&mut view, KeyCode::Char('r'));
        assert!(view.value_asked.is_none());
        assert!(!view.value_open);
        press(&mut view, KeyCode::Char('t'));
        assert!(view.value_open);
        assert!(draw(&mut view, 80, 24).contains("hide tables"));
        view.value_marks = vec![0, 9, 30];
        view.scroll = 2;
        press(&mut view, KeyCode::Char(']'));
        assert_eq!(view.scroll, 9);
        press(&mut view, KeyCode::Char('['));
        assert_eq!(view.scroll, 0);
        press(&mut view, KeyCode::Char('1'));
        assert_eq!((view.section, view.scroll), (1, 0));
    }

    #[test]
    fn a_long_unavailable_reason_leaves_the_title_in_the_header() {
        let mut view = View::default();
        view.update(Err("coordination unavailable at /tmp/a/very/long/state/directory/daemon.sock: connection refused (os error 61)".into()));
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|f| view.draw(f)).unwrap();
        let header: String = (0..80)
            .map(|x| terminal.backend().buffer()[(x, 0)].symbol().to_owned())
            .collect();
        assert!(header.contains("LangSpan Live"), "{header}");
        assert!(header.contains("✗ coordinator unavailable"), "{header}");
        assert!(header.trim_end().ends_with('…'), "{header}");
    }
}
