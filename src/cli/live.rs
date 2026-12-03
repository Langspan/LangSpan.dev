//! Read-only terminal view of the local coordinator.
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
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph},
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
const SECTIONS: [&str; 7] = [
    "Overview",
    "Refusals",
    "Queue",
    "Active holds",
    "Agents",
    "Workspaces",
    "Activity",
];
const EMPTY: [&str; 7] = [
    "No recent activity",
    "No recent write refusals",
    "Landing queue is empty",
    "No active write holds",
    "No agents",
    "No workspaces",
    "No recent activity",
];
const CORAL: Color = Color::Rgb(216, 120, 89);
const SLATE: Color = Color::Rgb(161, 161, 170);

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
        let last = self.rows().len().saturating_sub(1);
        match key.code {
            KeyCode::Tab | KeyCode::Right => self.switch((self.section + 1) % SECTIONS.len()),
            KeyCode::BackTab | KeyCode::Left => {
                self.switch((self.section + SECTIONS.len() - 1) % SECTIONS.len())
            }
            KeyCode::Char(c @ '0'..='6') => self.switch((c as u8 - b'0') as usize),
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

    fn draw(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.width < 18 || area.height < 5 {
            frame.render_widget(Paragraph::new("LangSpan Live\nResize · q quits"), area);
            return;
        }
        let [title, tabs, status, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let accent = if self.colors {
            Style::new().fg(CORAL)
        } else {
            Style::new()
        };
        let muted = if self.colors {
            Style::new().fg(SLATE)
        } else {
            Style::new()
        };
        let mut heading = vec![Span::styled("LangSpan Live", accent.bold())];
        if let Some(data) = &self.data {
            if area.width >= 34 {
                heading.push(Span::raw(format!(
                    "   {} active agents",
                    data.active_agents
                )));
            }
            if area.width >= 56 {
                heading.push(Span::raw(format!(
                    " · {} active holds · Queue {}",
                    data.held_writes.len(),
                    data.landing_queue.len()
                )));
            }
            if area.width >= 80 {
                heading.push(Span::raw(format!(" · Generation {}", data.generation)));
            }
        }
        frame.render_widget(Line::from(heading), title);
        let mut labels = Vec::new();
        if area.width < 70 {
            labels.push(Span::styled(
                format!(
                    "‹ {} / {}  {} ›",
                    self.section + 1,
                    SECTIONS.len(),
                    SECTIONS[self.section]
                ),
                Style::new().reversed(),
            ));
        } else {
            for (index, name) in SECTIONS.iter().enumerate() {
                let style = if index == self.section {
                    accent.reversed()
                } else {
                    muted
                };
                labels.push(Span::styled(
                    if area.width < 90 {
                        format!(" {name} ")
                    } else {
                        format!(" {index} {name} ")
                    },
                    style,
                ));
            }
        }
        frame.render_widget(Line::from(labels), tabs);
        frame.render_widget(
            Paragraph::new(self.status(Instant::now())).style(muted),
            status,
        );
        self.page = usize::from(body.height.saturating_sub(2).max(1));
        let hints = match &self.mode {
            Mode::Help => {
                self.reading(frame, body, "Help", HELP);
                "Esc back · ↑↓ scroll · q quit".to_owned()
            }
            Mode::Details(detail) => {
                let detail = detail.clone();
                self.reading(frame, body, SECTIONS[self.section], &detail);
                "Esc back · ↑↓ scroll · q quit".to_owned()
            }
            Mode::Browse | Mode::Filter => {
                if area.width >= 110 && !self.rows().is_empty() {
                    let [list, detail] = Layout::horizontal([
                        Constraint::Percentage(55),
                        Constraint::Percentage(45),
                    ])
                    .areas(body);
                    self.draw_list(frame, list);
                    if let Some((_, row)) = self.rows().get(self.selection) {
                        let block = Block::bordered().title("Details");
                        let lines = wrap_details(&row.label, block.inner(detail).width.max(1));
                        frame.render_widget(Paragraph::new(lines).block(block), detail);
                    }
                } else {
                    self.draw_list(frame, body);
                }
                if matches!(self.mode, Mode::Filter) {
                    format!("Filter: {}▏", self.filter)
                } else if area.width < 54 {
                    "Tab section · ? keys · q quit".into()
                } else {
                    "Tab section · ↑↓ select · Enter details · / filter · ? keys · q quit".into()
                }
            }
        };
        frame.render_widget(Paragraph::new(hints), footer);
    }

    fn reading(&mut self, frame: &mut Frame<'_>, area: Rect, label: &str, text: &str) {
        let block = Block::bordered().title(label);
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let lines = wrap_details(text, inside.width.max(1));
        let max = lines.len().saturating_sub(usize::from(inside.height));
        self.scroll = self.scroll.min(u16::try_from(max).unwrap_or(u16::MAX));
        let paragraph = Paragraph::new(lines);
        frame.render_widget(paragraph.scroll((self.scroll, 0)), inside);
    }

    fn draw_list(&mut self, frame: &mut Frame<'_>, body: Rect) {
        let mut state = std::mem::take(&mut self.list);
        let rows = self.rows();
        let title = if self.filter.is_empty() {
            format!("{} ({})", SECTIONS[self.section], rows.len())
        } else {
            format!(
                "{} ({}) · Filter: {}",
                SECTIONS[self.section],
                rows.len(),
                self.filter
            )
        };
        let block = Block::bordered().title(title);
        if rows.is_empty() {
            let empty = if self.data.is_none() {
                "Waiting for coordinator data"
            } else if self.filter.is_empty() {
                EMPTY[self.section]
            } else {
                "No matches"
            };
            frame.render_widget(Paragraph::new(empty).block(block), body);
        } else {
            let flash = self.animate
                && self
                    .updated
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(750));
            let mut items = Vec::new();
            let mut previous_group = 0;
            for (i, (group, row)) in rows.into_iter().enumerate() {
                if self.section == 0 && previous_group != group {
                    let headings = [
                        "",
                        "Recent write refusals",
                        "Landing queue",
                        "Active write holders",
                        "Agents",
                        "Workspaces",
                        "Recent activity",
                    ];
                    let heading = Style::new().bold();
                    let heading = if self.colors {
                        heading.fg(SLATE)
                    } else {
                        heading
                    };
                    items.push(ListItem::new(Span::styled(headings[group], heading)));
                }
                previous_group = group;
                if i == self.selection {
                    state.select(Some(items.len()));
                }
                let item = ListItem::new(row.label.as_str());
                items.push(
                    if flash && self.changed.contains(&(group, row.key.clone())) {
                        item.style(Style::new().fg(CORAL).bold())
                    } else {
                        item
                    },
                );
            }
            let list = List::new(items)
                .block(block)
                .highlight_symbol("› ")
                .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
            frame.render_stateful_widget(list, body, &mut state);
        }
        self.list = state;
    }
}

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

const HELP: &str = "Tab / Shift-Tab or ← / →  Switch section\n0  Overview\n1–6  Open a section\n↑ / ↓ or k / j  Select a row\nPgUp / PgDn  Move a page\nHome / End  First or last row\nEnter  Show the full selected row\n/  Filter the current list as you type\nEnter / Esc  Finish typing a filter\nEsc in the list  Clear the filter\n?  Show keys\nS  Leave Live and open setup\nW  Leave Live and open the web dashboard\nq or Ctrl-C  Quit";

struct Screen;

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
    execute!(io::stdout(), EnterAlternateScreen, Hide)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    let state = state.to_owned();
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

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn snapshot(holders: &[(&str, &str)]) -> Live {
        Live {
            generation: 3,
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
            "guide.txt · held by writer",
            "Landing queue",
            "Queued change",
            "Agents",
            "writer · updating guide",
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
}
