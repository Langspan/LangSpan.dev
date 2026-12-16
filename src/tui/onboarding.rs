use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Padding},
};

use super::motion::Palette;

pub(super) const TOOLS: [(&str, &str); 5] = [
    ("Claude Code", "claude"),
    ("Codex", "codex"),
    ("Grok Build", "grok"),
    ("Antigravity", "antigravity"),
    ("Cursor", "cursor"),
];
const TAGLINE: &str =
    "Run AI coding tools together without file conflicts—and check their work before it ships.";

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
    Retry,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Onboarding {
    pub(crate) tools: Vec<(usize, bool)>,
    pub(crate) selected: usize,
    pub(crate) reached: [u8; 5],
    pub(crate) frame: usize,
    pub(crate) phase: Phase,
    pub(crate) fault: Option<String>,
    pub(crate) settled: bool,
}

const SPIN: [char; 4] = ['◐', '◓', '◑', '◒'];

impl Onboarding {
    pub(crate) fn new(detected: [bool; 5]) -> Self {
        Self {
            tools: (0..TOOLS.len())
                .filter(|i| detected.get(*i).copied().unwrap_or(false))
                .map(|i| (i, true))
                .collect(),
            selected: 0,
            reached: [0; 5],
            frame: 0,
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
            (Phase::Connecting, KeyCode::Char('r')) if self.needs_step() => return Outcome::Retry,
            (_, KeyCode::Esc) => return Outcome::Skip,
            (Phase::Approve, KeyCode::Enter) if self.tools.is_empty() => return Outcome::Open,
            (Phase::Approve, KeyCode::Enter) if !self.chosen().is_empty() => {
                self.phase = Phase::Connecting;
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

    pub(crate) fn confirm(&mut self, tool: usize) {
        let chosen = self.chosen_ids();
        if self.phase != Phase::Connecting || !chosen.contains(&tool) {
            return;
        }
        if let Some(step) = self.reached.get_mut(tool) {
            *step = (*step + 1).min(2);
        }
        if chosen
            .iter()
            .all(|i| self.reached.get(*i).is_some_and(|s| *s == 2))
        {
            self.phase = Phase::Done;
        }
    }

    pub(crate) fn on_tick(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    fn needs_step(&self) -> bool {
        self.settled
            && self.phase == Phase::Connecting
            && self
                .fault
                .as_deref()
                .is_some_and(|fault| codex_approval(fault) || claude_open(fault))
    }
}

pub(super) fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

pub(super) fn joined(mut names: Vec<&str>) -> String {
    match names.pop() {
        None => String::new(),
        Some(last) if names.is_empty() => last.into(),
        Some(last) if names.len() == 1 => format!("{} and {last}", names.join("")),
        Some(last) => format!("{}, and {last}", names.join(", ")),
    }
}

fn wrap(text: &str, room: usize) -> Vec<String> {
    let mut rows = vec![String::new()];
    for word in text.split_whitespace() {
        let row = rows
            .last_mut()
            .map_or(0, |r| Line::from(r.as_str()).width());
        if row > 0 && row + 1 + Line::from(word).width() > room {
            rows.push(String::new());
        }
        if let Some(r) = rows.last_mut() {
            if !r.is_empty() {
                r.push(' ');
            }
            r.push_str(word);
        }
    }
    rows
}

fn put<'a>(frame: &mut Frame, area: Rect, y: u16, line: impl Into<Line<'a>>) {
    if y < area.height {
        frame.render_widget(line.into(), Rect::new(area.x, area.y + y, area.width, 1));
    }
}

pub(super) fn card(
    frame: &mut Frame,
    body: Rect,
    palette: Palette,
    title: &str,
    mut lines: Vec<Line>,
) {
    let fits = |n: usize| n + 4 <= usize::from(body.height);
    if !fits(lines.len()) {
        lines.retain(|line| line.width() > 0);
    }
    let pad = usize::from(fits(lines.len()));
    let rows = usize::from(body.height).saturating_sub(2 + 2 * pad);
    lines.drain(..lines.len().saturating_sub(rows));
    let widest = lines.iter().map(Line::width).max().unwrap_or(0);
    let w = (widest.max(title.chars().count() + 2) + 6).min(body.width.into()) as u16;
    let h = (lines.len() + 2 + 2 * pad).min(body.height.into()) as u16;
    let outer = Rect::new(
        body.x + (body.width - w) / 2,
        body.y + (body.height - h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, outer);
    let block = Block::bordered()
        .padding(Padding::horizontal(2))
        .border_type(BorderType::Rounded)
        .border_style(palette.accent())
        .title(Span::styled(format!(" {title} "), Style::default().bold()));
    let inner = block.inner(outer);
    frame.render_widget(block, outer);
    for (i, line) in lines.into_iter().enumerate() {
        put(frame, inner, (pad + i) as u16, line);
    }
}

pub(super) fn action<'a>(palette: Palette, label: &str, hint: &'a str) -> Line<'a> {
    Line::from(vec![
        Span::styled("⏎", palette.accent().bold()),
        Span::raw(format!(" {label}")).bold(),
        Span::raw(hint).dim(),
    ])
}

fn approve(setup: &Onboarding, palette: Palette, room: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = wrap(TAGLINE, room)
        .into_iter()
        .map(|row| Line::from(row).bold())
        .collect();
    if let Some(fault) = &setup.fault {
        lines.push(Line::default());
        lines.extend(wrap(fault, room).into_iter().map(Line::from));
    }
    lines.push(Line::default());
    if setup.tools.is_empty() {
        lines.push(Line::from("No AI coding tools found.").bold());
        let names = joined(TOOLS.iter().map(|t| t.0).collect()).replace(", and", ", or");
        let help = format!("Install {names}, then open LangSpan again.");
        lines.extend(wrap(&help, room).into_iter().map(|r| Line::from(r).dim()));
        lines.push(Line::default());
        lines.push(action(palette, "Open workspace", ""));
        return lines;
    }
    let chosen = setup.chosen();
    let question = match chosen.is_empty() {
        true => "Pick at least one tool to connect.".to_owned(),
        false => format!("Connect {}?", joined(chosen.clone())),
    };
    lines.extend(
        wrap(&question, room)
            .into_iter()
            .map(|r| Line::from(r).bold()),
    );
    lines.push(Line::default());
    for (row, (tool, on)) in setup.tools.iter().enumerate() {
        let (name, command) = TOOLS.get(*tool).copied().unwrap_or(("", ""));
        let mark = if *on { "[✓]" } else { "[ ]" };
        let line = Line::from(vec![
            Span::raw(format!("{mark}  {name:<14}")),
            Span::raw(command).dim(),
        ]);
        lines.push(if row == setup.selected {
            line.reversed()
        } else {
            line
        });
    }
    lines.push(Line::default());
    lines.push(match chosen.is_empty() {
        true => Line::from("Space toggle  ↑↓ select").dim(),
        false => action(palette, "Connect", "    Space toggle  ↑↓ select"),
    });
    lines
}

const CODEX_STEP: &str =
    "Open Codex in this folder, type /hooks and approve LangSpan. Then press r.";
const CLAUDE_STEP: &str = "Claude Code: open it once, then press r";

fn codex_approval(fault: &str) -> bool {
    fault.contains("hook trust") || fault.contains("type /hooks and approve LangSpan")
}

fn claude_open(fault: &str) -> bool {
    fault.contains("Claude Code was not saved") || fault.contains(CLAUDE_STEP)
}

fn ready_line(ready: usize, needs: usize) -> String {
    format!(
        "✓ {} ready · {} {} one more step",
        plural(ready, "tool", "tools"),
        needs,
        if needs == 1 { "needs" } else { "need" }
    )
}

fn step_copy(fault: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = fault.to_owned();
    if claude_open(fault) {
        lines.push(CLAUDE_STEP.to_owned());
        rest = rest.replace("Claude Code was not saved.", "");
        rest = rest.replace(CLAUDE_STEP, "");
    }
    if codex_approval(fault) {
        lines.push(CODEX_STEP.to_owned());
        if let Some(start) = rest.find("codex:")
            && rest[start..].contains("hook trust")
        {
            rest.truncate(start);
        }
        rest = rest.replace(CODEX_STEP, "");
    }
    let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    if !rest.is_empty() {
        lines.push(rest);
    }
    lines
}

fn connecting(setup: &Onboarding, palette: Palette, room: usize) -> Vec<Line<'static>> {
    let chosen_ids = setup.chosen_ids();
    let chosen = setup.chosen();
    let fault = setup.fault.as_deref().unwrap_or("");
    let codex = codex_approval(fault);
    let claude = claude_open(fault);
    let almost = setup.needs_step();
    let tools = plural(chosen.len(), "tool", "tools");
    let ready = chosen_ids
        .iter()
        .filter(|id| setup.reached.get(**id).copied().unwrap_or(0) == 2)
        .count();
    let needs = usize::from(
        codex && chosen_ids.contains(&1) && setup.reached.get(1).copied().unwrap_or(0) < 2,
    ) + usize::from(
        claude && chosen_ids.contains(&0) && setup.reached.first().copied().unwrap_or(0) < 2,
    );
    let mut lines = vec![if almost {
        Line::from(ready_line(ready, needs)).style(palette.ok())
    } else {
        match setup.phase {
            Phase::Done => Line::from(format!("✓ {tools} connected")).style(palette.ok()),
            _ => Line::from(format!("Connecting {tools}")).bold(),
        }
    }];
    lines.push(Line::default());
    for (tool, name) in chosen_ids.into_iter().zip(chosen) {
        let mut line = Line::from(format!("{name:<15}"));
        let reached = setup.reached.get(tool).copied().unwrap_or(0);
        let approve = codex && tool == 1 && reached == 1;
        for (i, label) in ["Connected", "Ready"].into_iter().enumerate() {
            let done = usize::from(reached) > i;
            let (mark, text) = if approve && i == 1 {
                ("!", "Approve in Codex")
            } else if done {
                ("✓", label)
            } else {
                ("○", label)
            };
            line.push_span(Span::raw(["", "  "][i]));
            let style = if approve && i == 1 {
                palette.attention()
            } else {
                palette.ink(done.then_some(Color::Green))
            };
            line.push_span(Span::styled(mark, style));
            line.push_span(Span::raw(format!(" {text}")).dim());
        }
        lines.push(line);
    }
    let notes = if almost {
        step_copy(fault)
    } else if fault.is_empty() {
        Vec::new()
    } else {
        vec![fault.to_owned()]
    };
    if !notes.is_empty() {
        lines.push(Line::default());
        for (i, note) in notes.into_iter().enumerate() {
            if i > 0 {
                lines.push(Line::default());
            }
            lines.extend(wrap(&note, room).into_iter().map(Line::from));
        }
    }
    lines.push(Line::default());
    lines.push(match setup.phase {
        Phase::Done => action(palette, "Open workspace", ""),
        _ if almost => Line::from(vec![
            Span::styled("r", palette.accent().bold()),
            Span::raw(" retry").bold(),
        ]),
        _ if setup.settled => action(palette, "Open workspace", ""),
        _ => Line::from(format!(
            "{} Starting background sync",
            SPIN.get(setup.frame % SPIN.len()).unwrap_or(&' ')
        ))
        .dim(),
    });
    lines
}

pub(crate) fn render(frame: &mut Frame, setup: &Onboarding, palette: Palette) {
    let area = frame.area();
    if area.width < 20 || area.height < 4 {
        return;
    }
    put(
        frame,
        area,
        0,
        Span::styled(" ◆ LangSpan", palette.accent().bold()),
    );
    if setup.phase != Phase::Done {
        put(
            frame,
            area,
            area.height - 1,
            Line::from(" Esc skip setup").dim(),
        );
    }
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 2);
    let approve_room = usize::from(area.width.saturating_sub(8)).min(72);
    let card_room = usize::from(area.width.saturating_sub(6)).max(1);
    let (title, lines) = match setup.phase {
        Phase::Approve if setup.tools.is_empty() => {
            ("Welcome", approve(setup, palette, approve_room))
        }
        Phase::Approve => ("Found your AI tools", approve(setup, palette, approve_room)),
        Phase::Connecting if setup.needs_step() => {
            ("Almost done", connecting(setup, palette, card_room))
        }
        Phase::Connecting => ("Setting up", connecting(setup, palette, card_room)),
        Phase::Done => ("Setup complete", connecting(setup, palette, card_room)),
    };
    card(frame, body, palette, title, lines);
}

#[cfg(test)]
pub(crate) mod tests;
