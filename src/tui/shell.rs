use ratatui::{
    style::{Style, Stylize},
    text::{Line, Span},
};

use super::model::{App, Bucket, State, Worker};
use super::motion::Palette;
use super::onboarding::{Onboarding, Phase, TOOLS, joined};

pub(crate) fn welcome(palette: Palette, columns: u16) -> Vec<Line<'static>> {
    super::logo::welcome(palette, columns)
}

pub(crate) const FREE_TEXT: &str = "Type / for commands";
const SHORTCUTS: &str = "? for shortcuts";
const KEYS: &str = "Enter run · Tab complete · Esc clear · Ctrl-C twice or Ctrl-D on empty exit";
pub(crate) const COMMANDS: [(&str, &str); 7] = [
    ("/why", "why an agent is waiting, with the evidence"),
    ("/swarm", "start agents on a goal: /swarm add dark mode"),
    ("/status", "every agent, one line each"),
    ("/stop", "stop the running swarm"),
    ("/connect", "connect another AI tool in this folder"),
    ("/doctor", "check hooks and the background service"),
    ("/quit", "exit LangSpan"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tone {
    Plain,
    Warn,
    Alert,
    Good,
    Bad,
    Echo,
    Hint,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Item {
    pub(crate) tone: Tone,
    pub(crate) head: String,
    pub(crate) details: Vec<String>,
}

impl Item {
    pub(crate) fn new(tone: Tone, head: impl Into<String>) -> Self {
        Self {
            tone,
            head: head.into(),
            details: Vec::new(),
        }
    }

    pub(crate) fn detail(mut self, line: impl Into<String>) -> Self {
        self.details.push(line.into());
        self
    }
}

pub(crate) struct View<'a> {
    pub(crate) app: &'a App,
    pub(crate) input: &'a str,
    pub(crate) activity: Option<(std::time::Duration, bool)>,
    pub(crate) help: bool,
    pub(crate) armed: bool,
    pub(crate) setup: Option<(&'a Onboarding, bool)>,
    pub(crate) menu: Option<usize>,
    pub(crate) agent: Option<usize>,
}

pub(super) fn width(text: &str) -> usize {
    Line::from(text).width()
}

fn edges(text: &str, head: usize, tail: usize) -> String {
    let take = |chars: &mut dyn Iterator<Item = char>, mut room: usize| {
        chars
            .take_while(|c| match room.checked_sub(width(&c.to_string())) {
                Some(rest) => {
                    room = rest;
                    true
                }
                None => false,
            })
            .collect::<String>()
    };
    let prefix = take(&mut text.chars(), head);
    let suffix: String = take(&mut text.chars().rev(), tail).chars().rev().collect();
    format!("{prefix}…{suffix}")
}

pub(super) fn truncate_end(text: &str, limit: usize) -> String {
    match limit {
        _ if width(text) <= limit => text.into(),
        0 => String::new(),
        _ => edges(text, limit - 1, 0),
    }
}

pub(super) fn truncate_start(text: &str, limit: usize) -> String {
    match limit {
        _ if width(text) <= limit => text.into(),
        0 => String::new(),
        _ => edges(text, 0, limit - 1),
    }
}

pub(crate) fn labels(workers: &[Worker]) -> Vec<String> {
    workers
        .iter()
        .enumerate()
        .map(|(at, worker)| {
            let name = worker.display_name();
            let same = |other: &&Worker| other.display_name() == name;
            if workers.iter().filter(same).count() < 2 {
                return name.to_owned();
            }
            let nth = workers.iter().take(at).filter(same).count() + 1;
            format!("{name} {nth}")
        })
        .collect()
}

pub(crate) fn item_lines(item: &Item, columns: u16, palette: Palette) -> Vec<Line<'static>> {
    const SHOWN: usize = 12;
    let room = usize::from(columns);
    let mut lines = Vec::new();
    let (marker, style) = if item.tone == Tone::Echo {
        lines.push(Line::default());
        ("> ", Style::default().dim())
    } else {
        ("◆ ", palette.accent())
    };
    let body = if item.tone == Tone::Hint {
        Style::default().dim()
    } else {
        Style::default()
    };
    for (at, row) in wrap(&item.head, room.saturating_sub(2))
        .into_iter()
        .enumerate()
    {
        lines.push(Line::from(vec![
            Span::styled(if at == 0 { marker } else { "  " }, style),
            Span::styled(row, body),
        ]));
    }
    let start = lines.len();
    let mut last_detail = start;
    for detail in &item.details {
        last_detail = lines.len();
        for logical in detail.split('\n') {
            for (at, row) in wrap(logical, room.saturating_sub(5))
                .into_iter()
                .enumerate()
            {
                let prefix = if at == 0 { "  ⎿  " } else { "     " };
                lines.push(Line::from(format!("{prefix}{row}")).dim());
            }
        }
    }
    let count = lines.len() - start;
    if count > SHOWN {
        let keep_tail = (lines.len() - last_detail).min(SHOWN - 1);
        let from = start + SHOWN - keep_tail;
        let to = lines.len() - keep_tail;
        let omitted = format!("  ⎿  … +{} lines", count - SHOWN);
        lines.splice(from..to, [Line::from(omitted).dim()]);
    }
    lines
}

fn wrap(text: &str, room: usize) -> Vec<String> {
    let room = room.max(1);
    let (mut rows, mut row) = (Vec::new(), String::new());
    for word in text.split_whitespace() {
        if !row.is_empty() && width(&row) + 1 + width(word) <= room {
            row.push(' ');
            row.push_str(word);
            continue;
        }
        if !row.is_empty() {
            rows.push(std::mem::take(&mut row));
        }
        for c in word.chars() {
            if !row.is_empty() && width(&row) + width(&c.to_string()) > room {
                rows.push(std::mem::take(&mut row));
            }
            row.push(c);
        }
    }
    rows.push(row);
    rows
}

fn agents_line(app: &App, columns: u16, picked: Option<usize>) -> Line<'static> {
    let workers = &app.data().workers;
    if workers.is_empty() {
        return Line::from("  No agents yet").dim();
    }
    let names = labels(workers);
    for detailed in [true, false] {
        let mut line = Line::default();
        for (at, (worker, name)) in workers.iter().zip(&names).enumerate() {
            let (mark, state) = worker.state.mark();
            line.push_span(format!("  {mark} "));
            let name = Span::raw(name.clone());
            line.push_span(if picked == Some(at) {
                name.reversed()
            } else {
                name
            });
            if detailed {
                let detail = match (worker.state, worker.display_file()) {
                    (State::Moving, "") => "working",
                    (State::Moving, file) => file.rsplit(['/', '\\']).next().unwrap_or(file),
                    (State::Settled, _) => "done",
                    _ => state,
                };
                line.push_span(Span::raw(format!(" {detail}")).dim());
            }
        }
        if line.width() <= usize::from(columns) {
            return line;
        }
    }
    if let Some((worker, name)) = picked.and_then(|at| workers.get(at).zip(names.get(at))) {
        let (mark, state) = worker.state.mark();
        return Line::from(vec![
            Span::raw(format!("  {mark} ")),
            Span::raw(truncate_end(name, usize::from(columns.saturating_sub(4)))).reversed(),
            Span::raw(truncate_end(
                &format!(" {state}"),
                usize::from(columns).saturating_sub(4 + width(name)),
            )),
        ]);
    }
    let mut counts = Vec::new();
    for state in [
        State::Moving,
        State::Waiting,
        State::Settled,
        State::Hold,
        State::Failed,
        State::Soaking,
        State::Stalled,
    ] {
        let count = workers
            .iter()
            .filter(|worker| worker.state == state)
            .count();
        if count > 0 {
            let (mark, word) = state.mark();
            let word = match state {
                State::Moving => "working",
                State::Settled => "done",
                _ => word,
            };
            counts.push(format!("{mark} {count} {word}"));
        }
    }
    Line::from(truncate_end(
        &format!("  {} · /status for each", counts.join("  ")),
        usize::from(columns),
    ))
}

fn prompt_lines(view: &View, columns: u16) -> Vec<Line<'static>> {
    let inner = usize::from(columns).saturating_sub(2);
    let border = Style::default().dim();
    let room = inner.saturating_sub(3);
    let (text, style) = match view.input {
        "" => {
            let placeholder = if view.app.data().workers.is_empty() {
                "Say what you want built, or / for commands"
            } else {
                FREE_TEXT
            };
            (truncate_end(placeholder, room), Style::default().dim())
        }
        typed => (truncate_start(typed, room), Style::default()),
    };
    let pad = room.saturating_sub(width(&text));
    vec![
        Line::styled(format!("╭{}╮", "─".repeat(inner)), border),
        Line::from(vec![
            Span::styled("│ ", border),
            Span::styled(">", view.app.palette.accent().bold()),
            Span::raw(" "),
            Span::styled(text, style),
            Span::raw(" ".repeat(pad)),
            Span::styled("│", border),
        ]),
        Line::styled(format!("╰{}╯", "─".repeat(inner)), border),
    ]
}

fn status_line(app: &App, armed: bool, columns: u16) -> Line<'static> {
    let room = usize::from(columns).saturating_sub(4 + width(SHORTCUTS) + 2);
    let mut tone = Style::default().dim();
    let left = if armed {
        truncate_end("Press Ctrl-C again to exit", room)
    } else {
        let workers = &app.data().workers;
        let summary = app.summary();
        let count = (summary.total + summary.settled + summary.snoozed) as usize;
        let count = if app.summary.is_some() && count > 0 {
            count
        } else {
            workers.len()
        };
        let conflicts = summary.collisions_avoided_today;
        let status = if app.unavailable {
            "background service stopped · /doctor".into()
        } else {
            let agents = match count {
                0 => "no agents yet".into(),
                1 => "1 agent".into(),
                n => format!("{n} agents"),
            };
            format!(
                "{agents} · {conflicts} conflict{} prevented",
                if conflicts == 1 { "" } else { "s" }
            )
        };
        let prefix = if !app.unavailable
            && summary.needs_human > 0
            && summary.needs_human as usize
                > workers
                    .iter()
                    .filter(|w| w.state.bucket() == Bucket::NeedsYou)
                    .count()
        {
            tone = app.palette.accent();
            match summary.needs_human {
                1 => "1 needs you · ".to_owned(),
                n => format!("{n} need you · "),
            }
        } else if count > 0
            && (summary.settled as usize == count
                || (!workers.is_empty() && workers.iter().all(|w| w.state == State::Settled)))
        {
            "done · ".to_owned()
        } else {
            String::new()
        };
        let location = truncate_start(
            &app.location,
            room.saturating_sub(width(&prefix) + width(&status) + 3),
        );
        let separator = if location.is_empty() { "" } else { " · " };
        truncate_end(&format!("{prefix}{location}{separator}{status}"), room)
    };
    let pad = room.saturating_sub(width(&left)) + 2;
    Line::from(vec![
        Span::raw("  "),
        Span::styled(left, tone),
        Span::raw(" ".repeat(pad)),
        Span::raw(SHORTCUTS).dim(),
    ])
}

fn menu_lines(view: &View, columns: u16, command_menu: bool) -> Vec<Line<'static>> {
    let (help, room) = (view.help, usize::from(columns));
    let shown = match help {
        true => (COMMANDS.iter())
            .map(|(name, what)| ((*name).to_owned(), *what))
            .collect(),
        false => super::slash::choices(view.input, &view.app.data().workers),
    };
    let unlisted = ["/help", "/exit", "/log"]
        .iter()
        .any(|c| c.starts_with(view.input));
    if command_menu && shown.is_empty() && !unlisted {
        let message = format!("No command starts with {}. Esc to close", view.input);
        return vec![Line::from(truncate_end(&message, room)).dim()];
    }
    let mut lines: Vec<Line> = shown
        .into_iter()
        .enumerate()
        .map(|(at, (name, what))| {
            if command_menu {
                let selected = view.menu.unwrap_or(0) == at;
                let (mark, style) = if selected {
                    ("❯", view.app.palette.accent().bold())
                } else {
                    (" ", Style::default())
                };
                let head = truncate_end(&format!("{mark} {name}"), room);
                return Line::from(vec![
                    Span::styled(head, style),
                    Span::raw(" ".repeat(room.min(12).saturating_sub(2 + width(&name)))),
                    Span::raw(truncate_end(what, room.saturating_sub(12))).dim(),
                ]);
            }
            let (mark, style) = if view.menu == Some(at) {
                ("❯", view.app.palette.accent().bold())
            } else {
                (" ", Style::default())
            };
            let head = truncate_end(&format!("{mark} {name:<9}"), room);
            let what = truncate_end(what, room.saturating_sub(width(&head)));
            Line::from(vec![Span::styled(head, style), Span::raw(what).dim()])
        })
        .collect();
    if help {
        lines.push(Line::from(truncate_end(&format!("  {KEYS}"), room)).dim());
    }
    lines
}

pub(crate) fn setup_lines(
    setup: &Onboarding,
    choosing: bool,
    goal: &str,
    columns: u16,
    palette: Palette,
) -> Vec<Line<'static>> {
    let names = |ids: Vec<usize>| {
        joined(
            ids.into_iter()
                .filter_map(|i| TOOLS.get(i).map(|t| t.0))
                .collect(),
        )
    };
    let mut lines = Vec::new();
    if setup.tools.is_empty() {
        let item = Item::new(Tone::Plain, "No AI coding tools found").detail(
            "Install Claude Code, Codex, Grok Build, or Antigravity, then open LangSpan again.",
        );
        return item_lines(&item, columns, palette);
    }
    let found = names(setup.tools.iter().map(|(i, _)| *i).collect());
    match setup.phase {
        Phase::Approve => {
            let inner = usize::from(columns.saturating_sub(2));
            let border = Style::default().dim();
            let row = |label: String, style: Style| {
                let text = truncate_end(&label, inner);
                let pad = " ".repeat(inner.saturating_sub(width(&text)));
                Line::from(vec![
                    Span::styled("│", border),
                    Span::styled(text, style),
                    Span::raw(pad),
                    Span::styled("│", border),
                ])
            };
            lines.push(Line::styled(format!("╭{}╮", "─".repeat(inner)), border));
            let title = if choosing {
                "Choose agents".to_owned()
            } else {
                format!("Start a swarm on \"{goal}\"?")
            };
            lines.push(row(format!(" {title}"), Style::default().bold()));
            lines.push(row(format!(" Found {found} on this machine."), border));
            if let Some(fault) = &setup.fault {
                lines.push(row(format!(" {fault}"), border));
            }
            lines.push(row(String::new(), border));
            let host_name = |tool: usize| TOOLS.get(tool).map_or("", |item| item.0);
            let first = setup.tools.first().map_or("", |(tool, _)| host_name(*tool));
            let options = if choosing {
                setup
                    .tools
                    .iter()
                    .map(|(tool, on)| {
                        format!("{} {}", if *on { "[✓]" } else { "[ ]" }, host_name(*tool))
                    })
                    .collect()
            } else {
                vec![
                    match setup.tools.len() {
                        1 => format!("Yes, connect {first}"),
                        2 => "Yes, both".into(),
                        3 => "Yes, all three".into(),
                        4 => "Yes, all four".into(),
                        n => format!("Yes, all {n}"),
                    },
                    "Let me choose".into(),
                    format!("Only {first}"),
                ]
            };
            for (i, name) in options.into_iter().enumerate() {
                let (mark, style) = if setup.selected == i {
                    ("❯", palette.accent().bold())
                } else {
                    (" ", Style::default())
                };
                lines.push(row(format!(" {mark} {}. {name}", i + 1), style));
            }
            lines.push(Line::styled(format!("╰{}╯", "─".repeat(inner)), border));
            let hint = if choosing && setup.chosen_ids().is_empty() {
                "Pick at least one tool to connect. · Space toggle · Esc to go back"
            } else if choosing {
                "↑↓ to choose · Space toggle · Enter to confirm · Esc to go back"
            } else {
                "↑↓ or 1–3 to choose · Enter to confirm · Esc to go back"
            };
            lines.push(Line::styled(
                truncate_end(hint, usize::from(columns)),
                border,
            ));
        }
        Phase::Connecting | Phase::Done => {
            let mut item = Item::new(
                Tone::Plain,
                format!("Connecting {}", names(setup.chosen_ids())),
            );
            for tool in setup.chosen_ids() {
                let name = TOOLS.get(tool).map_or("", |t| t.0);
                let reached = setup.reached.get(tool).copied().unwrap_or(0);
                let step =
                    |done: bool, label: &str| format!("{} {label}", if done { "✓" } else { "○" });
                item = item.detail(format!(
                    "{name} {} · {}",
                    step(reached > 0, "connected"),
                    step(reached > 1, "ready")
                ));
            }
            lines.extend(item_lines(&item, columns, palette));
        }
    }
    lines
}

pub(crate) fn live_lines(view: &View, columns: u16) -> Vec<Line<'static>> {
    let palette = view.app.palette;
    let mut lines = Vec::new();
    if let Some((setup, choosing)) = view.setup {
        return setup_lines(setup, choosing, view.input.trim(), columns, palette);
    }
    let command_menu = !view.help && view.input.starts_with('/') && !view.input.contains(' ');
    let mut menu = menu_lines(view, columns, command_menu);
    if !command_menu {
        lines.append(&mut menu);
    }
    if let Some((elapsed, animate)) = view.activity {
        let glyph = if animate && elapsed.as_millis() / 400 % 2 == 1 {
            "◇"
        } else {
            "◆"
        };
        let label = format!("Running · {}s · esc to interrupt", elapsed.as_secs());
        lines.push(Line::from(vec![
            Span::styled(format!("{glyph} "), palette.accent()),
            Span::raw(truncate_end(&label, usize::from(columns.saturating_sub(2)))).dim(),
        ]));
    }
    lines.push(agents_line(view.app, columns, view.agent));
    lines.extend(prompt_lines(view, columns));
    if command_menu && !menu.is_empty() && !view.armed {
        lines.extend(menu);
    } else {
        lines.push(status_line(view.app, view.armed, columns));
    }
    lines
}

fn clip(row: &str, columns: usize) -> String {
    let mut used = 0;
    row.chars()
        .take_while(|c| {
            used += width(&c.to_string());
            used <= columns
        })
        .collect()
}

pub(crate) fn text(lines: &[Line], columns: u16) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            let row: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            clip(&row, usize::from(columns)).trim_end().to_owned()
        })
        .collect()
}

pub fn frame(app: &App, columns: u16, rows: u16) -> String {
    let mut session = super::launch::Session::with_app(app.clone());
    let mut lines = session.scrollback(columns);
    let live = session.visible_lines(columns, rows);
    lines.resize(
        lines
            .len()
            .max(usize::from(rows).saturating_sub(live.len())),
        Line::default(),
    );
    lines.extend(live);
    let shown = text(&lines, columns);
    let skip = shown.len().saturating_sub(usize::from(rows));
    shown
        .iter()
        .skip(skip)
        .map(|row| format!("{row}\n"))
        .collect()
}

#[cfg(test)]
mod tests;
