//! Drawing Live: the header, the section rail or tabs, the body of the
//! current section, the footer of keys, and what opens over them.

use super::theme::{Tones, focused, overlay, sheet};
use super::{
    Hit, LANES, Mode, SECTIONS, SWARM, TABS, Tone, VALUE, View, group, lanes, logo, palette, value,
};
use crate::dashboard::terminal::ago;
use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Clear, HighlightSpacing, List, ListItem, Paragraph},
};
use std::time::{Duration, Instant};

/// Where the section rail starts: wide enough for a rail and a readable list.
const RAIL: u16 = 100;
/// Minutes of work the activity sparkline covers.
const PULSE: u64 = 20;

/// Each Overview group's heading.
const HEADINGS: [&str; 9] = [
    "Not coordinated",
    "Recent write refusals",
    "Landing queue",
    "Active write holders",
    "Agents",
    "",
    "Workspaces",
    "Recent activity",
    "",
];
const EMPTY: [&str; 10] = [
    "Nothing needs you",
    "No recent write refusals",
    "Landing queue is empty",
    "No active write holds",
    "No agents",
    "",
    "No workspaces",
    "No recent activity",
    "",
    "No agents in this swarm view",
];
/// One line under each empty section: what would appear there, and when.
const TEACH: [&str; 9] = [
    "Refusals, holds and landings appear here as agents work.",
    "When two agents edit the same lines, the second is refused here with the name of the first.",
    "Commits waiting for their turn to land on the integration branch appear here.",
    "A file appears here while an agent holds it for an edit it has not saved.",
    "Agent sessions appear after their first hook in this checkout.",
    "",
    "A checkout appears after an agent starts a session in it.",
    "Edits, briefings and landings appear here as they happen.",
    "",
];

/// The keys, grouped by what they are for.
const HELP: [(&str, &[(&str, &str)]); 4] = [
    (
        "Move",
        &[
            ("Tab  ← →", "Next or previous section"),
            ("0 – 9", "Go to a section (5 Lanes, 8 Value, 9 Swarm)"),
            #[cfg(unix)]
            ("n", "Start a swarm"),
            ("↑ ↓  j k", "Select a row; PgUp, PgDn, g and G jump"),
            (":  Ctrl-P", "Find any section, row, lane or action by name"),
            (
                "Mouse",
                "Click a section or row, click again to inspect, wheel to scroll",
            ),
        ],
    ),
    (
        "Look closer",
        &[
            (
                "Enter",
                "Inspect the selection: when, and what the coordinator knows",
            ),
            ("/", "Filter the list as you type; Esc clears it"),
            (
                "y",
                "Copy the path, session or fix command to the clipboard",
            ),
            ("Y", "Copy everything the inspector shows"),
        ],
    ),
    (
        "Adjust",
        &[
            ("p  Space", "Pause updates to read; again to catch up"),
            ("+ -", "Lanes: show more or less time"),
            (
                "w  Enter",
                "Swarm: go to the agent waiting on you, or the selected one",
            ),
            (
                "M  X",
                "Swarm: message one agent or all; stop, after asking",
            ),
            (
                "[ ]  t  r",
                "Value: previous or next part, tables, read again",
            ),
            (
                "m",
                "Mouse off, to select text with a drag; again to turn it on",
            ),
            ("Esc", "Dismiss notices"),
        ],
    ),
    (
        "Leave",
        &[
            ("S", "Open setup (from this screen)"),
            ("W", "Open the web dashboard (from this screen)"),
            ("q  Ctrl-C", "Quit"),
        ],
    ),
];

/// Each value as a bar of one of eight heights; empty minutes are a quiet
/// baseline, so the bars carry the colour.
fn spark(values: &[u32], t: &Tones) -> Vec<Span<'static>> {
    let top = values.iter().copied().max().unwrap_or(0).max(1);
    values
        .iter()
        .map(|v| {
            if *v == 0 {
                Span::styled("▁", t.muted)
            } else {
                let bar = char::from_u32(0x2581 + (v * 7).div_ceil(top).min(7)).unwrap_or('█');
                Span::styled(bar.to_string(), t.accent)
            }
        })
        .collect()
}

/// Steps recorded in each of the last minutes, oldest first.
fn pulse(view: &View) -> Option<Vec<u32>> {
    let data = view.data.as_ref()?;
    let mut minutes = vec![0u32; PULSE as usize];
    for card in data.lanes.iter().flat_map(|l| &l.cards) {
        let back = data.now_ms.saturating_sub(card.last_ms) / 60_000;
        if let Some(slot) = (PULSE - 1)
            .checked_sub(back)
            .and_then(|i| minutes.get_mut(i as usize))
        {
            *slot += card.count;
        }
    }
    // A line of empty minutes says nothing; leave it out.
    minutes.iter().any(|m| *m > 0).then_some(minutes)
}

pub(super) fn wrap_details(text: &str, width: u16) -> Vec<Line<'static>> {
    let width = usize::from(width.max(1));
    let size = |text: &str| Span::raw(text).width();
    let mut lines = Vec::new();
    for source in text.split('\n') {
        let mut line = String::new();
        // Whole words where they fit; a word wider than the line is broken
        // between graphemes.
        for word in source.split_inclusive(' ') {
            if !line.is_empty() && size(&line) + size(word.trim_end()) > width {
                lines.push(Line::from(std::mem::take(&mut line).trim_end().to_owned()));
            }
            for glyph in Span::raw(word).styled_graphemes(Style::default()) {
                if !line.is_empty()
                    && size(&line) + size(glyph.symbol) > width
                    && glyph.symbol != " "
                {
                    lines.push(Line::from(std::mem::take(&mut line)));
                }
                line.push_str(glyph.symbol);
            }
        }
        lines.push(Line::from(line));
    }
    lines
}

/// A rectangle of at most `width` × `height` in the middle of `area`.
fn centred(area: Rect, width: u16, height: u16) -> Rect {
    let [row] = Layout::vertical([Constraint::Length(height.min(area.height))])
        .flex(Flex::Center)
        .areas(area);
    let [middle] = Layout::horizontal([Constraint::Length(width.min(area.width))])
        .flex(Flex::Center)
        .areas(row);
    middle
}

impl View {
    pub(super) fn draw(&mut self, frame: &mut Frame<'_>) {
        self.hits.clear();
        let area = frame.area();
        if area.width < 18 || area.height < 5 {
            frame.render_widget(Paragraph::new("LangSpan\nResize · q quits"), area);
            return;
        }
        let t = self.tones.clone();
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
        match &self.mode {
            Mode::Details(..) => {}
            _ if self.section == VALUE => self.draw_value(frame, body, &t),
            _ if self.section == LANES => self.draw_lanes(frame, body, &t),
            _ if self.section == SWARM => self.draw_swarm(frame, body, &t),
            _ => self.draw_section(frame, body, &t),
        }
        let hints = self.hints(area.width);
        self.draw_footer(frame, footer, &hints, &t);
        self.draw_swarm_prompt(frame, footer, &t);
        match &self.mode {
            Mode::Details(text, _) => {
                let text = text.clone();
                self.reading(
                    frame,
                    body,
                    SECTIONS.get(self.section).copied().unwrap_or(""),
                    &text,
                );
            }
            Mode::Help => self.draw_help(frame, body, &t),
            Mode::Start(choice, selected) => self.draw_start(frame, body, choice, *selected),
            Mode::Palette(..) => self.draw_palette(frame, area, &t),
            _ => {}
        }
        self.draw_notices(frame, body, &t);
    }

    /// The keys that apply now, most useful first, cut to fit the width.
    fn hints(&self, width: u16) -> Vec<(&'static str, String, KeyCode)> {
        let mut hints: Vec<(&'static str, String, KeyCode)> = match &self.mode {
            Mode::Start(..) if self.tmux_error.is_some() => {
                vec![("esc", "back".into(), KeyCode::Esc)]
            }
            Mode::Start(..) => vec![
                ("↑↓", "role".into(), KeyCode::Null),
                ("space", "host".into(), KeyCode::Char(' ')),
                ("← →", "agents".into(), KeyCode::Null),
                ("enter", "start".into(), KeyCode::Enter),
                ("esc", "back".into(), KeyCode::Esc),
            ],
            Mode::Help | Mode::Details(..) => vec![
                ("esc", "back".into(), KeyCode::Esc),
                ("↑↓", "scroll".into(), KeyCode::Null),
                ("y", "copy".into(), KeyCode::Char('y')),
            ],
            Mode::Palette(..) => vec![
                ("type", "to find".into(), KeyCode::Null),
                ("↑↓", "choose".into(), KeyCode::Null),
                ("enter", "go".into(), KeyCode::Null),
                ("esc", "close".into(), KeyCode::Null),
            ],
            Mode::Filter => vec![
                ("type", "to filter".into(), KeyCode::Null),
                ("enter", "keep".into(), KeyCode::Null),
                ("esc", "clear".into(), KeyCode::Null),
            ],
            Mode::Browse if self.section == VALUE => {
                let tables = if self.value_open {
                    "hide tables"
                } else {
                    "tables"
                };
                vec![
                    ("↑↓", "scroll".into(), KeyCode::Null),
                    ("[ ]", "part".into(), KeyCode::Char(']')),
                    ("t", tables.into(), KeyCode::Char('t')),
                    ("r", "read again".into(), KeyCode::Char('r')),
                ]
            }
            Mode::Message(..) | Mode::End(_) | Mode::Stop => {
                vec![("esc", "cancel".into(), KeyCode::Esc)]
            }
            Mode::Browse if self.section == SWARM => vec![
                ("w", "go to who's waiting".into(), KeyCode::Char('w')),
                ("enter", "go to pane".into(), KeyCode::Enter),
                ("M", "message".into(), KeyCode::Char('M')),
                ("E", "end for review".into(), KeyCode::Char('E')),
                ("X", "stop".into(), KeyCode::Char('X')),
            ],
            Mode::Browse if self.section == LANES => vec![
                ("↑↓", "lane".into(), KeyCode::Null),
                ("enter", "its steps".into(), KeyCode::Enter),
                ("+ -", "time".into(), KeyCode::Char('+')),
            ],
            Mode::Browse if self.start_selected() => vec![
                ("enter", "start a swarm".into(), KeyCode::Enter),
                ("↑↓", "select".into(), KeyCode::Null),
            ],
            Mode::Browse => vec![
                ("↑↓", "select".into(), KeyCode::Null),
                ("enter", "inspect".into(), KeyCode::Enter),
                ("y", "copy".into(), KeyCode::Char('y')),
                ("/", "filter".into(), KeyCode::Char('/')),
            ],
        };
        if matches!(self.mode, Mode::Browse) {
            hints.push((":", "find".into(), KeyCode::Char(':')));
            let pause = if self.paused { "resume" } else { "pause" };
            hints.push(("p", pause.into(), KeyCode::Char('p')));
            hints.push(("?", "keys".into(), KeyCode::Char('?')));
        }
        hints.push(("q", "quit".into(), KeyCode::Char('q')));
        // Drop from the middle until it fits, keeping the first and quit.
        let size = |h: &[(&str, String, KeyCode)]| -> usize {
            h.iter()
                .map(|(k, w, _)| k.chars().count() + w.chars().count() + 6)
                .sum::<usize>()
        };
        while size(&hints) > usize::from(width) && hints.len() > 2 {
            hints.remove(hints.len() - 2);
        }
        hints
    }

    fn draw_footer(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        hints: &[(&'static str, String, KeyCode)],
        t: &Tones,
    ) {
        let mut spans = vec![Span::raw(" ")];
        let mut x = area.x + 1;
        for (i, (key, what, code)) in hints.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled("  ·  ", t.muted));
                x = x.saturating_add(5);
            }
            let width = u16::try_from(key.chars().count() + what.chars().count() + 1).unwrap_or(0);
            if *code != KeyCode::Null {
                self.hits
                    .push((Rect::new(x, area.y, width, 1), Hit::Key(*code)));
            }
            x = x.saturating_add(width);
            spans.push(Span::styled(*key, Style::new().bold()));
            spans.push(Span::styled(format!(" {what}"), t.muted));
        }
        if matches!(self.mode, Mode::Filter) {
            spans.push(Span::styled(format!("/{}▏", self.filter), t.accent));
        }
        frame.render_widget(Line::from(spans), area);
    }

    fn draw_header(&self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        frame.render_widget(
            Line::from(vec![Span::styled(" LangSpan", Style::new().bold())]),
            area,
        );
        let status = self.status(Instant::now());
        let (mark, tone) = if self.paused {
            ("⏸", t.warn)
        } else if status == "Up to date" {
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
        let mut right = Vec::new();
        if let Some(data) = &self.data
            && area.width >= 60
            && !self.paused
        {
            if !data.attention.is_empty() {
                right.push(Span::styled(
                    format!("⚠ {} not coordinated  ", data.attention.len()),
                    t.warn.bold(),
                ));
            }
            if area.width >= 110
                && let Some(minutes) = pulse(self)
            {
                right.extend(spark(&minutes, t));
                right.push(Span::styled(format!(" {PULSE}m  "), t.muted));
            }
        }
        right.push(Span::styled(format!("{mark} "), tone));
        right.push(Span::styled(said, tone));
        if let Some(data) = &self.data
            && area.width >= 80
            && !self.paused
        {
            right.push(Span::styled(
                format!(
                    "  ·  {} agents  ·  {} held  ·  queue {} ",
                    data.active_agents,
                    data.held_writes.len(),
                    data.landing_queue.len()
                ),
                t.muted,
            ));
        } else {
            right.push(Span::raw(" "));
        }
        if area.width >= 40 {
            frame.render_widget(Line::from(right).right_aligned(), area);
        }
    }

    /// The count a section shows in the rail and tabs.
    pub(super) fn count(&self, section: usize) -> Option<usize> {
        let data = self.data.as_ref()?;
        match section {
            VALUE => None,
            LANES => Some(data.lanes.len()),
            SWARM => Some(data.swarms.iter().map(|s| s.members.len()).sum()),
            0 => Some(
                data.attention.len()
                    + data.blocked_writes.len()
                    + data.held_writes.len()
                    + data.landing_queue.len(),
            ),
            s => Some(group(data, s).len()),
        }
    }

    fn draw_rail(&mut self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        // The rail is a filled surface where the terminal can show one.
        if let Some(surface) = t.surface {
            frame.render_widget(
                ratatui::widgets::Block::new().style(Style::new().bg(surface)),
                area,
            );
        }
        let mut lines = vec![Line::raw("")];
        for (index, name) in SECTIONS.iter().enumerate() {
            let heading = match index {
                1 => Some("Needs attention"),
                4 => Some("Work"),
                VALUE => Some("Outcomes"),
                _ => None,
            };
            if let Some(heading) = heading {
                lines.push(Line::raw(""));
                lines.push(Line::styled(format!("  {heading}"), t.muted));
            }
            let current = index == self.section;
            let count = self
                .count(index)
                .filter(|n| *n > 0)
                .map(|n| n.to_string())
                .unwrap_or_default();
            let unread = if self.unread.contains(&index) {
                "•"
            } else {
                " "
            };
            let style = if current {
                t.accent.bold()
            } else {
                Style::new()
            };
            let y = area.y + u16::try_from(lines.len()).unwrap_or(u16::MAX);
            self.hits
                .push((Rect::new(area.x, y, area.width, 1), Hit::Section(index)));
            lines.push(Line::from(vec![
                Span::styled(if current { " ▌" } else { "  " }, t.accent),
                Span::styled(format!("{index} "), t.muted),
                Span::styled(format!("{name:<13}"), style),
                Span::styled(unread, t.bad.bold()),
                Span::styled(format!("{count:>3}"), if current { style } else { t.muted }),
            ]));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn draw_tabs(&mut self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let mut labels = Vec::new();
        if area.width < 78 {
            let name = SECTIONS.get(self.section).copied().unwrap_or_default();
            labels.push(Span::styled(
                format!(" ‹ {} {name} ›", self.section),
                t.accent.bold(),
            ));
            let half = area.width / 2;
            self.hits.push((
                Rect::new(area.x, area.y, half, 1),
                Hit::Key(KeyCode::BackTab),
            ));
            self.hits.push((
                Rect::new(area.x + half, area.y, area.width - half, 1),
                Hit::Key(KeyCode::Tab),
            ));
        } else {
            labels.push(Span::raw(" "));
            let mut x = area.x + 1;
            for (index, name) in TABS.iter().enumerate() {
                let mut label = match self.count(index).filter(|n| *n > 0 && index > 0) {
                    Some(n) if area.width >= 104 => format!("{index} {name} {n}"),
                    _ if area.width >= 104 => format!("{index} {name}"),
                    _ => (*name).to_owned(),
                };
                if self.unread.contains(&index) {
                    label.push('•');
                }
                let width = u16::try_from(label.chars().count()).unwrap_or(0);
                // At 80 columns keep Overview separate and fit every section on the row.
                let gap = if area.width < 85 && index > 0 {
                    " "
                } else {
                    "  "
                };
                self.hits
                    .push((Rect::new(x, area.y, width, 1), Hit::Section(index)));
                x = x.saturating_add(width + gap.len() as u16);
                let style = if index == self.section {
                    t.accent.bold().underlined()
                } else {
                    t.muted
                };
                labels.push(Span::styled(label, style));
                labels.push(Span::raw(gap));
            }
        }
        frame.render_widget(Line::from(labels), area);
    }

    /// A list section, with the Overview's "Now" panel above its groups.
    fn draw_section(&mut self, frame: &mut Frame<'_>, body: Rect, t: &Tones) {
        let body = if self.section == 0 && body.height >= 16 && self.data.is_some() && !self.quiet()
        {
            let [now, rest] =
                Layout::vertical([Constraint::Length(3), Constraint::Min(1)]).areas(body);
            self.draw_now(frame, now, t);
            rest
        } else {
            body
        };
        if body.width >= 88 && !self.rows().is_empty() {
            let [list, detail] =
                Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)])
                    .spacing(1)
                    .areas(body);
            self.draw_list(frame, list, t);
            if let Some((text, _)) = self.inspect() {
                let block = sheet(" Inspector ", t);
                let width = block.inner(detail).width.max(1);
                let lines = wrap_details(&text, width);
                frame.render_widget(Paragraph::new(lines).block(block), detail);
            }
        } else {
            self.draw_list(frame, body, t);
        }
    }

    /// The Overview's line of figures: what needs attention, then the work.
    fn draw_now(&mut self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let Some(data) = &self.data else { return };
        let block = sheet(" Now ", t);
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let mut tiles: Vec<(String, Style, &str, usize)> = Vec::new();
        if !data.attention.is_empty() {
            tiles.push((
                format!("⚠ {}", data.attention.len()),
                t.warn.bold(),
                "not coordinated",
                0,
            ));
        }
        let held = if data.held_recent > 0 {
            t.bad.bold()
        } else {
            t.muted
        };
        tiles.push((format!("▲ {}", data.held_recent), held, "held · 10m", 1));
        tiles.push((
            format!("◆ {}", data.held_writes.len()),
            t.accent.bold(),
            "editing",
            3,
        ));
        tiles.push((
            format!("⇡ {}", data.landing_queue.len()),
            Style::new().bold(),
            "queued",
            2,
        ));
        tiles.push((
            format!("● {}", data.working),
            t.good.bold(),
            "working",
            LANES,
        ));
        let mut spans = Vec::new();
        let mut x = inside.x;
        for (figure, style, word, section) in tiles {
            let width =
                u16::try_from(figure.chars().count() + word.chars().count() + 4).unwrap_or(0);
            if x + width > inside.x + inside.width {
                break;
            }
            self.hits
                .push((Rect::new(x, inside.y, width, 1), Hit::Section(section)));
            x += width;
            spans.push(Span::styled(figure, style));
            spans.push(Span::styled(format!(" {word}   "), t.muted));
        }
        if let Some(minutes) = pulse(self) {
            let tail = minutes.len() + format!(" steps, last {PULSE}m").len();
            if usize::from(x - inside.x) + tail <= usize::from(inside.width) {
                spans.extend(spark(&minutes, t));
                spans.push(Span::styled(format!(" steps, last {PULSE}m"), t.muted));
            }
        }
        frame.render_widget(Line::from(spans), inside);
    }

    fn draw_lanes(&mut self, frame: &mut Frame<'_>, body: Rect, t: &Tones) {
        let Some(data) = &self.data else {
            let lines = vec![
                Line::raw(""),
                Line::styled(" ◌ Waiting for coordinator data", t.muted),
            ];
            frame.render_widget(Paragraph::new(lines).block(focused(" Lanes ", t)), body);
            return;
        };
        let window = lanes::WINDOWS
            .get(self.window())
            .copied()
            .unwrap_or(15 * 60_000);
        let rows = lanes::draw(
            frame,
            body,
            &data.lanes,
            data.now_ms,
            window,
            self.selection,
            t,
        );
        for (y, lane) in rows {
            self.hits
                .push((Rect::new(body.x, y, body.width, 1), Hit::Lane(lane)));
        }
    }

    /// The Value section: the delivery figures, or why there are none yet.
    fn draw_value(&mut self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let block = focused(" Value delivery ", t);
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
        let t = self.tones.clone();
        let block = overlay(&format!(" {label} · inspector "), &t);
        let inside = block.inner(area);
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        let lines = wrap_details(text, inside.width.max(1));
        let max = lines.len().saturating_sub(usize::from(inside.height));
        self.scroll = self.scroll.min(u16::try_from(max).unwrap_or(u16::MAX));
        let paragraph = Paragraph::new(lines);
        frame.render_widget(paragraph.scroll((self.scroll, 0)), inside);
    }

    fn draw_help(&mut self, frame: &mut Frame<'_>, body: Rect, t: &Tones) {
        let width = HELP
            .iter()
            .flat_map(|(_, keys)| keys.iter())
            .map(|(k, _)| k.chars().count())
            .max()
            .unwrap_or(0);
        let mut lines = Vec::new();
        for (heading, keys) in HELP {
            if !lines.is_empty() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::styled(heading, t.accent.bold()));
            for (key, what) in keys {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {key:<width$}   "), Style::new().bold()),
                    Span::raw(*what),
                ]));
            }
        }
        let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
        let area = centred(body, 84, height);
        let block = overlay(" Keys ", t);
        let inside = block.inner(area);
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);
        let max = lines.len().saturating_sub(usize::from(inside.height));
        self.scroll = self.scroll.min(u16::try_from(max).unwrap_or(u16::MAX));
        frame.render_widget(Paragraph::new(lines).scroll((self.scroll, 0)), inside);
    }

    fn draw_palette(&mut self, frame: &mut Frame<'_>, area: Rect, t: &Tones) {
        let Mode::Palette(query, pick) = &self.mode else {
            return;
        };
        let (query, pick) = (query.clone(), *pick);
        let entries = self.entries();
        let found = palette::find(&entries, &query);
        let pick = pick.min(found.len().saturating_sub(1));
        if let Mode::Palette(_, chosen) = &mut self.mode {
            *chosen = pick;
        }
        let height = area.height.saturating_sub(4).min(18);
        let box_ = centred(
            Rect::new(
                area.x,
                area.y + 1,
                area.width,
                area.height.saturating_sub(2),
            ),
            76,
            height,
        );
        let box_ = Rect::new(box_.x, area.y + 2, box_.width, box_.height);
        let block = overlay(" Find ", t);
        let inside = block.inner(box_);
        frame.render_widget(Clear, box_);
        frame.render_widget(block, box_);
        let mut lines = vec![
            Line::from(vec![
                Span::styled("› ", t.accent),
                Span::raw(query.clone()),
                Span::styled("▏", t.accent),
            ]),
            Line::styled("─".repeat(usize::from(inside.width)), t.muted),
        ];
        let room = usize::from(inside.height).saturating_sub(2);
        let start = pick.saturating_sub(room.saturating_sub(1));
        for (i, (entry, hits)) in found.iter().enumerate().skip(start).take(room) {
            let selected = i == pick;
            let base = if selected { t.selected() } else { Style::new() };
            let hint_width = entry.hint.chars().count() + 1;
            let room = usize::from(inside.width).saturating_sub(hint_width + 2);
            let mut spans = vec![Span::styled(if selected { "› " } else { "  " }, t.accent)];
            let mut used = 0;
            for (n, c) in entry.label.chars().enumerate() {
                if used + 1 >= room {
                    spans.push(Span::styled("…", t.muted));
                    used += 1;
                    break;
                }
                let style = if hits.contains(&n) {
                    base.patch(t.accent).add_modifier(Modifier::BOLD)
                } else {
                    base
                };
                spans.push(Span::styled(c.to_string(), style));
                used += 1;
            }
            let gap = usize::from(inside.width).saturating_sub(used + 2 + hint_width);
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(format!(" {}", entry.hint), t.muted));
            lines.push(Line::from(spans));
        }
        if found.is_empty() {
            lines.push(Line::styled("  Nothing matches", t.muted));
        }
        frame.render_widget(Paragraph::new(lines), inside);
    }

    /// Notices in the bottom right of the body, newest at the bottom, where
    /// they cover the least of a list's titles and first rows.
    fn draw_notices(&self, frame: &mut Frame<'_>, body: Rect, t: &Tones) {
        let mut bottom = body.y + body.height;
        for notice in self.notices.iter().rev() {
            let style = match notice.tone {
                Tone::Good => t.good,
                Tone::Warn => t.warn,
                Tone::Bad => t.bad,
                Tone::Info => t.accent,
            };
            let width = u16::try_from(notice.text.chars().count() + 4)
                .unwrap_or(u16::MAX)
                .min(body.width.saturating_sub(2))
                .min(96);
            if bottom < body.y + 3 {
                break;
            }
            let area = Rect::new(body.x + body.width - width - 1, bottom - 3, width, 3);
            let block = ratatui::widgets::Block::bordered()
                .border_type(ratatui::widgets::BorderType::Rounded)
                .border_style(style);
            let inside = block.inner(area);
            frame.render_widget(Clear, area);
            frame.render_widget(block, area);
            frame.render_widget(Line::styled(format!(" {}", notice.text), style), inside);
            bottom -= 3;
        }
    }

    /// An empty list: why, and what would appear; before the first answer,
    /// the mark above it.
    fn draw_empty(
        &self,
        frame: &mut Frame<'_>,
        body: Rect,
        block: ratatui::widgets::Block<'_>,
        t: &Tones,
    ) {
        let inner = block.inner(body);
        let section = self.section;
        // Before the first answer, and on an Overview with nothing at all to
        // show, the screen is a home: the lockup and what to do next.
        let quiet = self.quiet();
        if self.data.is_none() || (section == 0 && quiet && self.filter.is_empty()) {
            let now_ms = crate::store::wall_now_ms();
            let below = match (&self.data, &self.error) {
                (None, Some(error)) => vec![
                    Line::styled("✗ The coordinator is not reachable", t.bad),
                    Line::styled(error.clone(), t.muted),
                    Line::raw(""),
                    Line::from(vec![
                        Span::styled("langspan daemon", Style::new().bold()),
                        Span::styled("  start it", t.muted),
                    ]),
                    Line::from(vec![
                        Span::styled("langspan doctor", Style::new().bold()),
                        Span::styled("  find out why", t.muted),
                    ]),
                ],
                (None, None) => vec![logo::shimmer(
                    "Connecting to the coordinator…",
                    t,
                    self.animate,
                    now_ms,
                )],
                _ => vec![
                    Line::styled(
                        if cfg!(unix) {
                            "› Start a swarm  (Enter)"
                        } else {
                            ""
                        },
                        t.accent.bold(),
                    ),
                    Line::from(vec![
                        Span::styled("✓ ", t.good),
                        Span::raw("Nothing needs you"),
                    ]),
                    logo::shimmer("Waiting for agents to start work…", t, self.animate, now_ms),
                    Line::raw(""),
                    Line::from(vec![
                        Span::styled("langspan demo", Style::new().bold()),
                        Span::styled("  watch a refusal happen", t.muted),
                    ]),
                    Line::from(vec![
                        Span::styled("?", Style::new().bold()),
                        Span::styled("  every key", t.muted),
                    ]),
                ],
            };
            // The home shows only when nothing is happening, so Ember rests.
            let pose =
                crate::cli::ember::pose(crate::cli::ember::Mood::Resting, now_ms, self.animate);
            let mut lines = logo::lockup(t, inner.width, pose, below);
            let top = usize::from(inner.height).saturating_sub(lines.len()) / 3;
            let mut padded = vec![Line::raw(""); top];
            padded.append(&mut lines);
            frame.render_widget(Paragraph::new(padded).block(block), body);
            return;
        }
        let mut lines = vec![Line::raw("")];
        if self.filter.is_empty() {
            let empty = if section == 0 {
                "All quiet"
            } else {
                EMPTY.get(section).copied().unwrap_or("")
            };
            lines.push(Line::from(vec![
                Span::styled(" ✓ ", t.good),
                Span::raw(empty),
            ]));
            lines.push(Line::styled(
                format!("   {}", TEACH.get(section).copied().unwrap_or("")),
                t.muted,
            ));
        } else {
            lines.push(Line::raw(" No matches · Esc clears the filter"));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .block(block)
                .wrap(ratatui::widgets::Wrap { trim: false }),
            body,
        );
    }

    fn draw_list(&mut self, frame: &mut Frame<'_>, body: Rect, t: &Tones) {
        let mut state = std::mem::take(&mut self.list);
        let rows = self.rows();
        let name = SECTIONS.get(self.section).copied().unwrap_or_default();
        let title = if self.filter.is_empty() {
            format!(" {name} ")
        } else {
            format!(" {name} · {} matching “{}” ", rows.len(), self.filter)
        };
        let block = focused(&title, t);
        let inside = block.inner(body);
        if rows.is_empty() {
            self.draw_empty(frame, body, block, t);
            self.list = state;
            return;
        }
        let flash = self.animate
            && self
                .updated
                .is_some_and(|at| at.elapsed() < Duration::from_millis(750));
        let stale = !self.paused && self.status(Instant::now()) != "Up to date";
        let now_ms = self.data.as_ref().map_or(0, |d| d.now_ms);
        let width = usize::from(inside.width).saturating_sub(2);
        let mut items = Vec::new();
        // Each item's height and the row it shows, for clicks.
        let mut shape: Vec<(u16, Option<usize>)> = Vec::new();
        let mut previous_group = None;
        for (i, (group, row)) in rows.into_iter().enumerate() {
            if self.section == 0
                && inside.height > 2
                && group != super::start::GROUP
                && previous_group != Some(group)
            {
                if previous_group.is_some() {
                    items.push(ListItem::new(""));
                    shape.push((1, None));
                }
                let count = if group == 0 {
                    self.data.as_ref().map_or(0, |d| d.attention.len())
                } else {
                    self.count(group).unwrap_or(0)
                };
                let style = if group == 0 {
                    t.warn.bold()
                } else {
                    t.accent.bold()
                };
                items.push(ListItem::new(Line::from(vec![
                    Span::styled(HEADINGS.get(group).copied().unwrap_or(""), style),
                    Span::styled(format!("  {count}"), t.muted),
                ])));
                shape.push((1, None));
            }
            previous_group = Some(group);
            if i == self.selection {
                state.select(Some(items.len()));
            }
            // The subject and its age on the first line, the details dimmed under it.
            let age = row
                .at_ms
                .map(|at| ago(now_ms.saturating_sub(at)))
                .unwrap_or_default();
            let (subject, rest) = row.label.split_once(" · ").unwrap_or((&row.label, ""));
            let subject_room = width.saturating_sub(age.chars().count() + 1);
            let mut subject: String = subject.chars().take(subject_room).collect();
            let pad = width.saturating_sub(subject.chars().count() + age.chars().count());
            subject.push_str(&" ".repeat(pad));
            let mut lines = vec![Line::from(vec![
                Span::raw(subject),
                Span::styled(age, t.muted),
            ])];
            if !rest.is_empty() {
                lines.push(Line::styled(format!("  {rest}"), t.muted));
            }
            let height = u16::try_from(lines.len()).unwrap_or(1);
            let item = ListItem::new(Text::from(lines));
            items.push(
                if flash && self.changed.contains(&(group, row.key.clone())) {
                    item.style(t.accent.bold())
                } else {
                    item
                },
            );
            shape.push((height, Some(i)));
        }
        let mut list = List::new(items)
            .block(block)
            .highlight_symbol(Span::styled("› ", t.accent))
            .highlight_spacing(HighlightSpacing::Always)
            .highlight_style(t.selected());
        if stale {
            list = list.style(Style::new().add_modifier(Modifier::DIM));
        }
        frame.render_stateful_widget(list, body, &mut state);
        let mut y = inside.y;
        for (height, row) in shape.iter().skip(state.offset()) {
            if y >= inside.y + inside.height {
                break;
            }
            if let Some(row) = row {
                let visible = (*height).min(inside.y + inside.height - y);
                self.hits.push((
                    Rect::new(inside.x, y, inside.width, visible),
                    Hit::Row(*row),
                ));
            }
            y += height;
        }
        self.list = state;
    }
}
