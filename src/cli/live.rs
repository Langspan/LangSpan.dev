//! Read-only terminal view of the local coordinator.
mod chart;
mod draw;
mod lanes;
mod logo;
mod palette;
mod start;
mod swarm;
mod term;
mod theme;
mod value;
mod value_detail;

use crate::dashboard::terminal::{Live, Reader, Row, ago};
use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{
        Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, SetTitle, disable_raw_mode,
        enable_raw_mode,
    },
};
use palette::{Action, Entry};
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect, widgets::ListState};
use std::{
    collections::{HashMap, HashSet},
    io::{self, IsTerminal, Write},
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use theme::Tones;

const REFRESH: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_secs(6);
/// How often the Value section reads its figures again while it is open.
const VALUE_REFRESH: Duration = Duration::from_secs(60);
/// How long a notice stays on screen.
const NOTICE: Duration = Duration::from_secs(6);
const SECTIONS: [&str; 10] = [
    "Overview",
    "Refusals",
    "Queue",
    "Active holds",
    "Agents",
    "Lanes",
    "Workspaces",
    "Activity",
    "Value",
    "Swarm",
];
/// Each session's recent work on a line of time.
const LANES: usize = 5;
/// The section of delivery figures, drawn as text instead of a list.
const VALUE: usize = 8;
const SWARM: usize = 9;
/// Section names short enough for one row of tabs at 80 columns.
const TABS: [&str; 10] = [
    "Overview",
    "Refusals",
    "Queue",
    "Holds",
    "Agents",
    "Lanes",
    "Workspaces",
    "Activity",
    "Value",
    "Swarm",
];
/// The Overview's groups, in order, and how many rows each shows there. An
/// 80×24 overview holds five groups with these limits, with their headings.
const OVERVIEW: [(usize, usize); 8] = [
    (0, usize::MAX),
    (1, 2),
    (2, 2),
    (3, 1),
    (4, 3),
    (6, 1),
    (7, 3),
    (SWARM, 0),
];

/// The rows of a list section, or of an Overview group. Group 0 is what
/// keeps work from being coordinated.
fn group(live: &Live, section: usize) -> &[Row] {
    match section {
        0 => &live.attention,
        1 => &live.blocked_writes,
        2 => &live.landing_queue,
        3 => &live.held_writes,
        4 => &live.agents,
        6 => &live.workspaces,
        7 => &live.activity,
        _ => &[],
    }
}

enum Destination {
    Start(crate::swarm::Choice),
    Setup,
    Web,
}

impl Destination {
    fn configure(self, command: &mut Command, state: &Path) {
        match self {
            Self::Start(choice) => start::command(command, state, &choice),
            Self::Setup => {
                command
                    .env("LANGSPAN_STATE_DIR", state)
                    .args(["setup", "--interactive"]);
            }
            Self::Web => {
                command
                    .arg("--state-dir")
                    .arg(state)
                    .args(["dashboard", "--open"]);
            }
        }
    }
}

#[derive(Default)]
enum Mode {
    #[default]
    Browse,
    Start(crate::swarm::Choice, usize),
    Filter,
    /// The inspector: the text shown, and what `y` copies from it.
    Details(String, Option<String>),
    Help,
    /// The command palette: what was typed, and the highlighted entry.
    Palette(String, usize),
    /// A message being written to the selected swarm member, or with
    /// `true` to every joined member.
    Message(String, bool),
    End(String),
    /// Asking before Stop ends the swarm's panes.
    Stop,
}

/// Something only the terminal loop can do, asked for by a key.
#[derive(Debug, PartialEq, Eq)]
enum Effect {
    Copy(String),
    Mouse(bool),
    /// Focus a pane, message, or stop: the swarm's work, off the input thread.
    Pane(swarm::Job),
}

/// What a click on the screen lands on, as last drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Section(usize),
    Row(usize),
    Lane(usize),
    Key(KeyCode),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Good,
    Warn,
    Bad,
    Info,
}

struct Notice {
    text: String,
    tone: Tone,
    at: Instant,
}

#[derive(Default)]
struct View {
    last_swarm: crate::swarm::Choice,
    tmux_error: Option<String>,
    versions: HashMap<String, std::sync::Arc<std::sync::OnceLock<Option<String>>>>,
    data: Option<Live>,
    updated: Option<Instant>,
    error: Option<String>,
    section: usize,
    destination: Option<Destination>,
    tones: Tones,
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
    /// Updates are held back while paused; the newest is kept.
    paused: bool,
    held_back: Option<Result<Live, crate::Error>>,
    waiting: usize,
    notices: Vec<Notice>,
    /// Refusal and setup keys already seen, so only new ones are announced.
    seen: HashSet<String>,
    /// Sections with rows that arrived while another was shown.
    unread: HashSet<usize>,
    mouse: bool,
    hits: Vec<(Rect, Hit)>,
    effects: Vec<Effect>,
    /// Which of `lanes::WINDOWS` the Lanes section shows; until `+` or `-`,
    /// the narrowest that holds all the work drawn.
    window: Option<usize>,
    /// When the selected row was last clicked, to open it on a second click.
    clicked: Option<(usize, Instant)>,
    /// When a swarm task was last seen done, for Ember's hop.
    shipped: Option<Instant>,
    /// Swarm tasks done at the last update, once one has been read.
    done: usize,
    done_seen: bool,
}

impl View {
    fn for_terminal() -> Self {
        let (depth, light) = theme::detect(|name| std::env::var(name).ok());
        let animate =
            depth != theme::Depth::None && std::env::var_os("LANGSPAN_NO_ANIMATION").is_none();
        let mut tones = Tones::new(depth, light);
        tones.blend &= animate;
        Self::new(tones, animate)
    }

    fn new(tones: Tones, animate: bool) -> Self {
        Self {
            tones,
            animate,
            mouse: true,
            ..Self::default()
        }
    }

    /// Nothing to show yet: no agents and nothing needing attention. The
    /// Overview is then a home screen, and its activity only the
    /// coordinator's own start.
    fn quiet(&self) -> bool {
        self.data.as_ref().is_some_and(|d| {
            d.attention.is_empty()
                && d.blocked_writes.is_empty()
                && d.landing_queue.is_empty()
                && d.held_writes.is_empty()
                && d.agents.is_empty()
        })
    }

    fn rows(&self) -> Vec<(usize, &Row)> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        if self.section == 0 && self.quiet() {
            return Vec::new();
        }
        let needle = self.filter.to_lowercase();
        let mut result = Vec::new();
        if cfg!(unix) && self.section == 0 && needle.is_empty() {
            result.push((start::GROUP, &*start::ROW));
        }
        for (section, limit) in OVERVIEW {
            let limit = match self.section {
                0 if section == 6 && !data.agents.is_empty() => 0,
                0 => limit,
                s if s == section => usize::MAX,
                _ => 0,
            };
            result.extend(
                group(data, section)
                    .iter()
                    .filter(|row| needle.is_empty() || row.label.to_lowercase().contains(&needle))
                    .take(limit)
                    .map(|r| (section, r)),
            );
        }
        result
    }

    fn update(&mut self, result: Result<Live, crate::Error>) {
        if self.paused {
            self.held_back = Some(result);
            self.waiting += 1;
            return;
        }
        match result {
            Ok(data) => {
                self.changed.clear();
                if let Some(old) = &self.data
                    && self.animate
                {
                    for section in [1, 2, 3, 4, 6, 7] {
                        let labels: HashMap<_, _> = (group(old, section).iter())
                            .map(|r| (&r.key, &r.label))
                            .collect();
                        self.changed.extend(
                            group(&data, section)
                                .iter()
                                .filter(|r| labels.get(&r.key) != Some(&&r.label))
                                .map(|r| (section, r.key.clone())),
                        );
                    }
                }
                self.announce(&data);
                let selected = self
                    .rows()
                    .get(self.selection)
                    .map(|(group, row)| (*group, row.key.clone()));
                let member = self.picked_session();
                if self.data.is_none() && self.section == 0 {
                    self.selection = start::overview_selection(&data);
                }
                self.data = Some(data);
                self.count_shipped();
                self.selection = if self.section == SWARM {
                    let found = member.and_then(|member| {
                        (0..self.picks().len())
                            .find(|i| self.pick_session(*i).as_ref() == Some(&member))
                    });
                    found.unwrap_or_else(|| self.selection.min(self.last()))
                } else {
                    let rows = self.rows();
                    selected
                        .as_ref()
                        .and_then(|(group, key)| {
                            rows.iter().position(|(g, r)| g == group && &r.key == key)
                        })
                        .unwrap_or_else(|| self.selection.min(self.last()))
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

    /// Notices for what arrived since the last update: a new refusal, a new
    /// setup problem, and the coordinator answering again after failing.
    fn announce(&mut self, data: &Live) {
        let first = self.data.is_none();
        if !first && self.error.is_some() {
            self.notice("● The coordinator answers again", Tone::Good);
        }
        for (section, mark, tone) in [(1, "▲", Tone::Bad), (0, "⚠", Tone::Warn)] {
            for row in group(data, section) {
                if self.seen.insert(format!("{section} {}", row.key)) && !first {
                    let subject = row.label.split(" · ").take(3).collect::<Vec<_>>();
                    self.notice(&format!("{mark} {}", subject.join(" · ")), tone);
                    if self.section != section {
                        self.unread.insert(section);
                    }
                }
            }
        }
    }

    fn notice(&mut self, text: &str, tone: Tone) {
        self.notices.push(Notice {
            text: text.to_owned(),
            tone,
            at: Instant::now(),
        });
        // Three at most; the oldest goes first.
        let extra = self.notices.len().saturating_sub(3);
        self.notices.drain(..extra);
    }

    fn status(&self, now: Instant) -> String {
        if self.paused {
            return format!("Paused · {} updates waiting", self.waiting);
        }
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
                    "Up to date".into()
                }
            }
        }
    }

    fn switch(&mut self, section: usize) {
        self.section = section;
        self.scroll = 0;
        self.selection = 0;
        self.list = ListState::default();
        self.unread.remove(&section);
        if section == 0 {
            self.selection = self.data.as_ref().map_or(0, start::overview_selection);
            self.unread.clear();
        }
    }

    /// The index of the last selectable row or lane.
    fn last(&self) -> usize {
        if self.section == SWARM {
            return self.picks().len().saturating_sub(1);
        }
        if self.section == LANES {
            return self
                .data
                .as_ref()
                .map_or(0, |d| d.lanes.len().saturating_sub(1));
        }
        self.rows().len().saturating_sub(1)
    }

    /// The Lanes window shown: the one chosen, or the narrowest holding every step.
    fn window(&self) -> usize {
        self.window.unwrap_or_else(|| {
            let data = self.data.as_ref();
            let oldest = data
                .and_then(|d| {
                    d.lanes
                        .iter()
                        .flat_map(|l| &l.cards)
                        .map(|c| c.first_ms)
                        .min()
                })
                .map_or(0, |first| {
                    data.map_or(0, |d| d.now_ms).saturating_sub(first)
                });
            (lanes::WINDOWS.iter())
                .position(|w| *w > oldest)
                .unwrap_or(lanes::WINDOWS.len() - 1)
        })
    }

    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if !self.paused {
            self.waiting = 0;
            if let Some(result) = self.held_back.take() {
                self.update(result);
            }
        }
    }

    // Return true to leave the alternate screen.
    fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            return true;
        }
        match self.mode {
            Mode::Start(..) => return self.start_key(key.code),
            Mode::Filter => {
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
            Mode::Palette(..) => return self.palette_key(key),
            Mode::Message(..) => {
                self.message_key(key);
                return false;
            }
            Mode::End(ref id) => {
                if matches!(key.code, KeyCode::Char('y' | 'Y')) {
                    self.effects.push(Effect::Pane(swarm::Job::End {
                        swarm_id: id.clone(),
                    }));
                }
                self.mode = Mode::Browse;
                return false;
            }
            Mode::Stop => {
                self.stop_key(key);
                return false;
            }
            _ => {}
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
        if matches!(self.mode, Mode::Details(..) | Mode::Help) {
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') => self.mode = Mode::Browse,
                KeyCode::Char(c @ ('y' | 'Y')) => {
                    if let Mode::Details(text, copy) = &self.mode {
                        let chosen = if c == 'y' { copy.clone() } else { None };
                        let text = chosen.unwrap_or_else(|| text.clone());
                        self.copy(text);
                    }
                }
                _ => self.scroll_by(key.code),
            }
            return false;
        }
        if self.section == VALUE {
            match key.code {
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
                KeyCode::Down
                | KeyCode::Up
                | KeyCode::Char('j' | 'k')
                | KeyCode::PageDown
                | KeyCode::PageUp
                | KeyCode::Home
                | KeyCode::End => self.scroll_by(key.code),
                KeyCode::Enter | KeyCode::Char('/' | 'y' | 'Y') => {}
                _ => return self.browse(key),
            }
            return false;
        }
        if self.section == SWARM && matches!(self.mode, Mode::Browse) && self.swarm_key(key) {
            return false;
        }
        self.browse(key)
    }

    /// Scroll a page of text: the inspector, the keys or Value.
    fn scroll_by(&mut self, code: KeyCode) {
        let page = self.page.max(1).min(u16::MAX as usize) as u16;
        self.scroll = match code {
            KeyCode::Down | KeyCode::Char('j') => self.scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.scroll.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll.saturating_add(page),
            KeyCode::PageUp => self.scroll.saturating_sub(page),
            KeyCode::Home => 0,
            KeyCode::End => u16::MAX,
            _ => self.scroll,
        };
    }

    /// The keys of a section's list, and the keys every section shares.
    fn browse(&mut self, key: KeyEvent) -> bool {
        let last = self.last();
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('n') if cfg!(unix) => self.mode = Mode::Start(self.last_swarm.clone(), 0),
            KeyCode::Enter if self.start_selected() => {
                self.mode = Mode::Start(self.last_swarm.clone(), 0)
            }
            KeyCode::Char('p') if control => self.mode = Mode::Palette(String::new(), 0),
            KeyCode::Tab | KeyCode::Right => self.switch((self.section + 1) % SECTIONS.len()),
            KeyCode::BackTab | KeyCode::Left => {
                self.switch((self.section + SECTIONS.len() - 1) % SECTIONS.len())
            }
            KeyCode::Char(c @ '0'..='9') => self.switch((c as u8 - b'0') as usize),
            KeyCode::Up | KeyCode::Char('k') => self.selection = self.selection.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.selection = self.selection.saturating_add(1).min(last)
            }
            KeyCode::Home | KeyCode::Char('g') => self.selection = 0,
            KeyCode::End | KeyCode::Char('G') => self.selection = last,
            KeyCode::PageDown => {
                self.selection = self.selection.saturating_add(self.page.max(1)).min(last)
            }
            KeyCode::PageUp => self.selection = self.selection.saturating_sub(self.page.max(1)),
            KeyCode::Char('+' | '=') if self.section == LANES => {
                self.window = Some((self.window() + 1).min(lanes::WINDOWS.len() - 1))
            }
            KeyCode::Char('-') if self.section == LANES => {
                self.window = Some(self.window().saturating_sub(1))
            }
            KeyCode::Char('/') if self.section != LANES => self.mode = Mode::Filter,
            KeyCode::Char('w') => self.jump(),
            KeyCode::Char(':') => self.mode = Mode::Palette(String::new(), 0),
            KeyCode::Char('p' | ' ') => self.toggle_pause(),
            KeyCode::Char('m') => {
                self.mouse = !self.mouse;
                self.effects.push(Effect::Mouse(self.mouse));
                let said = if self.mouse {
                    "Mouse on: click and scroll"
                } else {
                    "Mouse off: drag to select text"
                };
                self.notice(said, Tone::Info);
            }
            KeyCode::Char(c @ ('y' | 'Y')) => {
                if let Some((text, copy)) = self.inspect() {
                    let chosen = if c == 'y' { copy } else { None };
                    self.copy(chosen.unwrap_or(text));
                }
            }
            KeyCode::Esc => {
                self.filter.clear();
                self.notices.clear();
                self.selection = 0;
            }
            KeyCode::Char('?') => {
                self.scroll = 0;
                self.mode = Mode::Help;
            }
            KeyCode::Enter => {
                if let Some((text, copy)) = self.inspect() {
                    self.mode = Mode::Details(text, copy);
                    self.scroll = 0;
                }
            }
            _ => {}
        }
        false
    }

    fn copy(&mut self, text: String) {
        let flat = text
            .split('\n')
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let shown: String = flat.chars().take(48).collect();
        let more = if shown.len() < flat.len() { "…" } else { "" };
        self.notice(&format!("Copied {shown}{more}"), Tone::Good);
        self.effects.push(Effect::Copy(text));
    }

    /// The inspector's text for the selection, and what `y` copies from it.
    fn inspect(&self) -> Option<(String, Option<String>)> {
        let data = self.data.as_ref()?;
        if self.section == SWARM {
            return self.inspect_swarm();
        }
        if self.section == LANES {
            let lane = data.lanes.get(self.selection)?;
            let text = lanes::record(lane, &data.lanes, data.now_ms);
            return Some((text, Some(lane.session.clone())));
        }
        let (_, row) = self.rows().get(self.selection).copied()?;
        let mut text = row.label.replace(" · ", "\n");
        if let Some(at) = row.at_ms {
            let since = ago(data.now_ms.saturating_sub(at));
            let day = at / 1000 % 86_400;
            text.push_str(&format!(
                "\n\nWhen  {:02}:{:02}:{:02} UTC · {since} ago",
                day / 3600,
                day / 60 % 60,
                day % 60
            ));
        }
        if !row.facts.is_empty() {
            text.push_str("\n\nWhat the coordinator knows");
            for fact in &row.facts {
                text.push_str("\n• ");
                text.push_str(fact);
            }
        }
        if let Some(copy) = &row.copy {
            text.push_str(&format!("\n\ny copies  {copy}"));
        }
        Some((text, row.copy.clone()))
    }

    /// Every section, action, row and lane, for the palette.
    fn entries(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = SECTIONS
            .iter()
            .enumerate()
            .map(|(i, name)| Entry {
                label: format!("Go to {name}"),
                hint: i.to_string(),
                action: Action::Section(i),
            })
            .collect();
        let pause = if self.paused {
            "Resume updates"
        } else {
            "Pause updates"
        };
        let mouse = if self.mouse {
            "Turn the mouse off to select text"
        } else {
            "Turn the mouse on"
        };
        for (label, hint, code) in [
            (pause, "p", KeyCode::Char('p')),
            ("Go to the agent waiting on you", "w", KeyCode::Char('w')),
            (
                "Copy the selected row's path, session or fix",
                "y",
                KeyCode::Char('y'),
            ),
            ("Inspect the selected row", "enter", KeyCode::Enter),
            ("Filter the list", "/", KeyCode::Char('/')),
            (mouse, "m", KeyCode::Char('m')),
            ("Show the keys", "?", KeyCode::Char('?')),
            ("Open setup", "S", KeyCode::Char('S')),
            ("Open the web dashboard", "W", KeyCode::Char('W')),
            ("Quit", "q", KeyCode::Char('q')),
        ] {
            entries.push(Entry {
                label: label.into(),
                hint: hint.into(),
                action: Action::Key(code),
            });
        }
        if cfg!(unix) {
            entries.push(Entry {
                label: start::LABEL.into(),
                hint: "n".into(),
                action: Action::Key(KeyCode::Char('n')),
            });
        }
        let Some(data) = &self.data else {
            return entries;
        };
        for section in [0, 1, 2, 3, 4, 6, 7, SWARM] {
            for row in group(data, section) {
                entries.push(Entry {
                    label: row.label.chars().take(120).collect(),
                    hint: TABS.get(section).copied().unwrap_or_default().to_owned(),
                    action: Action::Row(section, row.key.clone()),
                });
            }
        }
        for swarm in &data.swarms {
            for lane in &swarm.members {
                entries.push(Entry {
                    label: format!("{} · {}", lane.name, swarm.swarm_id),
                    hint: "Swarm".into(),
                    action: Action::Row(SWARM, lane.session_id.clone()),
                });
            }
        }
        for lane in &data.lanes {
            entries.push(Entry {
                label: format!("{} · {}", lane.name, lane.agent),
                hint: "Lanes".into(),
                action: Action::Row(LANES, lane.session.clone()),
            });
        }
        entries
    }

    fn palette_key(&mut self, key: KeyEvent) -> bool {
        let Mode::Palette(query, pick) = &mut self.mode else {
            return false;
        };
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.mode = Mode::Browse,
            KeyCode::Up => *pick = pick.saturating_sub(1),
            KeyCode::Char('p') if control => *pick = pick.saturating_sub(1),
            KeyCode::Down => *pick += 1,
            KeyCode::Char('n') if control => *pick += 1,
            KeyCode::Backspace => {
                query.pop();
                *pick = 0;
            }
            KeyCode::Char(c) if !c.is_control() && !control => {
                query.push(c);
                *pick = 0;
            }
            KeyCode::Enter => {
                let (query, pick) = (query.clone(), *pick);
                let entries = self.entries();
                let found = palette::find(&entries, &query);
                let chosen = found.get(pick.min(found.len().saturating_sub(1)));
                let action = chosen.map(|(e, _)| e.action.clone());
                self.mode = Mode::Browse;
                return action.is_some_and(|a| self.run(a));
            }
            _ => {}
        }
        false
    }

    fn run(&mut self, action: Action) -> bool {
        match action {
            Action::Section(section) => self.switch(section),
            Action::Row(section, key) => {
                self.switch(section);
                self.filter.clear();
                self.selection = if section == SWARM {
                    let found = (0..self.picks().len())
                        .find(|i| self.pick_session(*i).as_ref() == Some(&key));
                    found.unwrap_or(0)
                } else if section == LANES {
                    let lanes = self.data.as_ref().map(|d| d.lanes.as_slice());
                    let at = lanes.and_then(|l| l.iter().position(|l| l.session == key));
                    at.unwrap_or(0)
                } else {
                    let rows = self.rows();
                    rows.iter().position(|(_, r)| r.key == key).unwrap_or(0)
                };
            }
            Action::Key(KeyCode::Char(c @ ('S' | 'W'))) => {
                self.destination = Some(if c == 'S' {
                    Destination::Setup
                } else {
                    Destination::Web
                });
                return true;
            }
            Action::Key(code) => return self.key(KeyEvent::new(code, KeyModifiers::NONE)),
        }
        false
    }

    fn mouse_event(&mut self, event: MouseEvent) -> bool {
        let at = ratatui::layout::Position::new(event.column, event.row);
        let hit = (self.hits.iter().rev())
            .find(|(r, _)| r.contains(at))
            .map(|(_, hit)| *hit);
        match event.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = event.kind == MouseEventKind::ScrollDown;
                let code = if down { KeyCode::Down } else { KeyCode::Up };
                let times = if self.section == VALUE { 3 } else { 1 };
                for _ in 0..times {
                    self.key(KeyEvent::new(code, KeyModifiers::NONE));
                }
            }
            MouseEventKind::Down(MouseButton::Left) => match hit {
                // With something open over the list, a click outside the
                // footer closes it instead of reaching what is under it.
                Some(Hit::Section(_) | Hit::Row(_) | Hit::Lane(_)) | None
                    if !matches!(self.mode, Mode::Browse | Mode::Filter) =>
                {
                    self.mode = Mode::Browse
                }
                Some(Hit::Section(section)) => {
                    self.mode = Mode::Browse;
                    self.switch(section);
                }
                Some(Hit::Row(i) | Hit::Lane(i)) => {
                    let quick = |(at, when): (usize, Instant)| {
                        at == i && when.elapsed() < Duration::from_millis(600)
                    };
                    let again = self.selection == i && self.clicked.is_some_and(quick);
                    self.selection = i;
                    self.clicked = Some((i, Instant::now()));
                    if again {
                        return self.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                    }
                }
                Some(Hit::Key(code)) => return self.key(KeyEvent::new(code, KeyModifiers::NONE)),
                None => {}
            },
            _ => {}
        }
        false
    }

    /// The window title for what is shown now.
    fn title(&self) -> String {
        self.data.as_ref().map_or_else(
            || "LangSpan".into(),
            |d| {
                let waiting = self.waiting_title();
                term::title(d.working, d.held_recent, d.attention.len(), waiting)
            },
        )
    }
}

/// Every adapter's file-changing tools, so the lanes draw their steps as
/// edits: the web view's `EDIT_TOOLS`, from the same lists.
fn edits(tool: &str) -> bool {
    crate::hook::claude_code::SUPPORTED_TOOLS.contains(&tool)
        || crate::hook::antigravity::EDIT_TOOLS.contains(&tool)
        || (crate::hook::cursor::ADMITTED_TOOLS.contains(&tool)
            && tool != crate::hook::cursor::SHELL_TOOL)
        || tool == "apply_patch"
}

/// A terminal that closes while waiting for input can no longer draw.
#[cfg(unix)]
fn terminal_closed() -> io::Result<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let input = io::stdin();
    let mut fds = [PollFd::new(&input, PollFlags::IN)];
    match poll(&mut fds, Some(&Timespec::default())) {
        Ok(_) => Ok(fds.first().is_some_and(|fd| {
            fd.revents()
                .intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL)
        })),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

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
        let mut out = io::stdout();
        let _ = execute!(out, DisableMouseCapture, Show, LeaveAlternateScreen);
        let _ = write!(out, "{}", term::RESTORE_TITLE);
        let _ = out.flush();
    }
}

pub fn run(state: &Path) -> Result<u8, crate::Error> {
    run_section(state, 0, None)
}

pub fn swarm(state: &Path, id: Option<&str>) -> Result<u8, crate::Error> {
    run_section(state, SWARM, id)
}

fn run_section(state: &Path, section: usize, swarm_id: Option<&str>) -> Result<u8, crate::Error> {
    #[cfg(unix)]
    let had_terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let destination = match thread::scope(|scope| interactive(state, section, swarm_id, scope)) {
        Ok(Some(destination)) => destination,
        Ok(None) => return Ok(0),
        // The terminal can vanish between the hangup check and a frame write.
        #[cfg(unix)]
        Err(_) if had_terminal && terminal_closed().unwrap_or(false) => return Ok(0),
        Err(error) => return Err(error),
    };
    let status = crate::process::terminal::handoff_to_self(|command| {
        destination.configure(command, state);
    })?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(1))
}

fn open_screen() -> Result<(Screen, Terminal<CrosstermBackend<io::Stdout>>), crate::Error> {
    enable_raw_mode()?;
    let screen = Screen;
    #[cfg(unix)]
    crate::cli::allow_partial_terminal_input()?;
    let mut out = io::stdout();
    write!(out, "{}", term::SAVE_TITLE)?;
    execute!(out, EnterAlternateScreen, Hide, EnableMouseCapture)?;
    let terminal = Terminal::new(CrosstermBackend::new(out))?;
    execute!(io::stdout(), Clear(ClearType::All))?;
    Ok((screen, terminal))
}

fn interactive<'scope>(
    state: &Path,
    section: usize,
    swarm_id: Option<&str>,
    scope: &'scope thread::Scope<'scope, '_>,
) -> Result<Option<Destination>, crate::Error> {
    #[cfg(not(unix))]
    let _ = scope;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("LangSpan's terminal interface needs an interactive terminal.".into());
    }
    // Where no coordinator has run yet, the state directory is still
    // missing; create it before the screen changes, so a refusal reads plainly.
    crate::ipc::autostart::prepare_state_dir(state)?;
    #[cfg(unix)]
    let signals = crate::cli::exit_signals::ExitSignals::install()?;
    #[cfg(unix)]
    let _quiet = Quiet::start(state)?;
    let (_screen, mut terminal) = open_screen()?;
    let state = state.to_owned();
    let values = value_reader(&state)?;
    let (jobs, done) = swarm::worker(state.clone())?;
    let control = swarm_id.map(str::to_owned);
    let (refresh, requests) = mpsc::channel();
    let (send, updates) = mpsc::channel();
    let last_swarm = start::remembered(&state);
    #[cfg(unix)]
    let (probe, tmux) = mpsc::channel();
    let swarm_id = swarm_id.map(str::to_owned);
    thread::Builder::new()
        .name("langspan-live-reader".into())
        .spawn(move || {
            #[cfg(unix)]
            let _ = probe.send(
                crate::tmux::Tmux::detect(&state)
                    .err()
                    .map(|e| e.to_string()),
            );
            let mut reader = Reader::default();
            while requests.recv().is_ok() {
                if send
                    .send(reader.read(&state, edits, swarm_id.as_deref()))
                    .is_err()
                {
                    break;
                }
            }
        })?;
    let mut view = View::for_terminal();
    view.last_swarm = last_swarm;
    view.switch(section);
    refresh.send(())?;
    let mut next = None;
    let mut title = String::new();
    loop {
        #[cfg(unix)]
        if let Ok(error) = tmux.try_recv() {
            view.tmux_error = error;
        }
        #[cfg(unix)]
        if signals.requested() {
            return Ok(None);
        }
        match updates.try_recv() {
            Ok(result) => {
                #[cfg(unix)]
                swarm::queue_refresh(control.as_deref(), &result, &jobs)?;
                view.update(result);
                next = Some(Instant::now() + REFRESH);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err("LangSpan stopped reading the coordinator.".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if let Ok(answer) = values.1.try_recv() {
            view.value = Some(answer);
        }
        while let Ok((said, tone)) = done.try_recv() {
            view.notice(&said, tone);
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
        view.notices.retain(|n| n.at.elapsed() < NOTICE);
        let now = view.title();
        if now != title {
            execute!(io::stdout(), SetTitle(&now))?;
            // A control pane also names its window and, on LangSpan's own
            // tmux server, the outer terminal's title.
            if let Some(swarm_id) = &control {
                let waiting = view.waiting_title().map(|(name, _)| name);
                jobs.send(swarm::Job::Flag {
                    swarm_id: swarm_id.clone(),
                    name: term::window_name(waiting),
                    title: now.clone(),
                })?;
            }
            title = now;
        }
        // A closed window or dropped SSH session ends Live, before a frame
        // is written to a terminal that is no longer there.
        #[cfg(unix)]
        if terminal_closed()? {
            return Ok(None);
        }
        #[cfg(unix)]
        view.probe_start_versions(scope);
        terminal.draw(|f| view.draw(f))?;
        let waiting = match event::poll(Duration::from_millis(150)) {
            Ok(waiting) => waiting,
            // The terminal closed while Live waited: leave quietly.
            Err(_) => return Ok(None),
        };
        let leave = if waiting {
            match event::read()? {
                Event::Key(key) => view.key(key),
                Event::Mouse(mouse) if view.mouse => view.mouse_event(mouse),
                _ => false,
            }
        } else {
            false
        };
        for effect in std::mem::take(&mut view.effects) {
            let mut out = io::stdout();
            match effect {
                Effect::Copy(text) => write!(out, "{}", term::copy(&text))?,
                Effect::Mouse(true) => execute!(out, EnableMouseCapture)?,
                Effect::Mouse(false) => execute!(out, DisableMouseCapture)?,
                Effect::Pane(job) => jobs.send(job)?,
            }
            out.flush()?;
        }
        if leave {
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
        claude_dir: crate::user_install::detect::UserHome::new(None)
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
mod tests;
