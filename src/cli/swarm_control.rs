mod draw;
mod start;
mod swarm;
mod term;
mod theme;

#[cfg(unix)]
use super::terminal::{Quiet, terminal_closed};
use crate::dashboard::terminal::{Live, Reader};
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
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect};
use std::{
    collections::HashMap,
    io::{self, IsTerminal, Write},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use theme::Tones;

const REFRESH: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_secs(6);
/// How long a notice stays on screen.
const NOTICE: Duration = Duration::from_secs(6);

#[derive(Default)]
enum Mode {
    #[default]
    Browse,
    Start(crate::swarm::Choice, usize),
    Details(String, Option<String>),
    Help,
    Message(String, bool),
    End(String),
    Stop(String),
}

#[derive(Debug, PartialEq, Eq)]
enum Effect {
    Copy(String),
    Mouse(bool),
    /// Focus a pane, message, or stop: the swarm's work, off the input thread.
    Pane(swarm::Job),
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
    start_goal: String,
    tmux_error: Option<String>,
    start_error: Option<String>,
    versions: HashMap<String, start::VersionProbe>,
    data: Option<Live>,
    updated: Option<Instant>,
    error: Option<String>,
    destination: Option<crate::swarm::Choice>,
    tones: Tones,
    animate: bool,
    selection: usize,
    mode: Mode,
    scroll: u16,
    page: usize,
    paused: bool,
    held_back: Option<Result<Live, crate::Error>>,
    waiting: usize,
    notices: Vec<Notice>,
    mouse: bool,
    hits: Vec<(Rect, usize)>,
    effects: Vec<Effect>,
    clicked: Option<(usize, Instant)>,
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

    fn update(&mut self, result: Result<Live, crate::Error>) {
        if self.paused {
            self.held_back = Some(result);
            self.waiting += 1;
            return;
        }
        match result {
            Ok(data) => {
                let member = self.pick_session(self.selection);
                self.data = Some(data);
                self.selection = member
                    .and_then(|id| {
                        (0..self.picks().len())
                            .find(|i| self.pick_session(*i).as_ref() == Some(&id))
                    })
                    .unwrap_or_else(|| self.selection.min(self.last()));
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

    fn notice(&mut self, text: &str, tone: Tone) {
        self.notices.push(Notice {
            text: text.to_owned(),
            tone,
            at: Instant::now(),
        });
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

    fn last(&self) -> usize {
        self.picks().len().saturating_sub(1)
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
            Mode::Stop(_) => {
                self.stop_key(key);
                return false;
            }
            _ => {}
        }
        if key.code == KeyCode::Char('q') {
            return true;
        }
        if matches!(self.mode, Mode::Help | Mode::Details(..)) {
            match key.code {
                KeyCode::Enter | KeyCode::Esc | KeyCode::Char('?') => self.mode = Mode::Browse,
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
        if matches!(self.mode, Mode::Browse) && self.swarm_key(key) {
            return false;
        }
        self.browse(key)
    }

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

    fn browse(&mut self, key: KeyEvent) -> bool {
        let last = self.last();
        match key.code {
            KeyCode::Char('n') if cfg!(unix) => {
                self.start_goal.clear();
                self.mode = Mode::Start(self.last_swarm.clone(), 0);
            }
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
            KeyCode::Char('w') => self.jump(),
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
                if let Some((text, copy)) = self.inspect_swarm() {
                    let chosen = if c == 'y' { copy } else { None };
                    self.copy(chosen.unwrap_or(text));
                }
            }
            KeyCode::Esc => {
                self.notices.clear();
                self.selection = 0;
            }
            KeyCode::Char('?') => {
                self.scroll = 0;
                self.mode = Mode::Help;
            }
            KeyCode::Enter => {
                if let Some((text, copy)) = self.inspect_swarm() {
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

    fn mouse_event(&mut self, event: MouseEvent) -> bool {
        let at = ratatui::layout::Position::new(event.column, event.row);
        let hit = (self.hits.iter().rev())
            .find(|(r, _)| r.contains(at))
            .map(|(_, hit)| *hit);
        match event.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = event.kind == MouseEventKind::ScrollDown;
                let code = if down { KeyCode::Down } else { KeyCode::Up };
                self.key(KeyEvent::new(code, KeyModifiers::NONE));
            }

            MouseEventKind::Down(MouseButton::Left) => match hit {
                _ if !matches!(self.mode, Mode::Browse) => self.mode = Mode::Browse,
                Some(i) => {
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
                term::title(d.working(), d.held_recent, d.problems, waiting)
            },
        )
    }
}

struct Screen;

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut out = io::stdout();
        let _ = execute!(out, DisableMouseCapture, Show, LeaveAlternateScreen);
        let _ = write!(out, "{}", term::RESTORE_TITLE);
        let _ = out.flush();
    }
}

pub fn swarm(state: &Path, id: Option<&str>) -> Result<u8, crate::Error> {
    #[cfg(unix)]
    let had_terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let (choice, goal) = match interactive(state, id) {
        Ok(Some(destination)) => destination,
        Ok(None) => return Ok(0),
        // The terminal can vanish between the hangup check and a frame write.
        #[cfg(unix)]
        Err(_) if had_terminal && terminal_closed().unwrap_or(false) => return Ok(0),
        Err(error) => return Err(error),
    };
    let status = crate::process::terminal::handoff_to_self(|command| {
        start::command(command, state, &choice, &goal);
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

fn interactive(
    state: &Path,
    swarm_id: Option<&str>,
) -> Result<Option<(crate::swarm::Choice, String)>, crate::Error> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("LangSpan's terminal interface needs an interactive terminal.".into());
    }
    crate::ipc::autostart::prepare_state_dir(state)?;
    #[cfg(unix)]
    let signals = crate::cli::exit_signals::ExitSignals::install()?;
    #[cfg(unix)]
    let _quiet = Quiet::start(state)?;
    let (_screen, mut terminal) = open_screen()?;
    let (jobs, done) = swarm::worker(state.to_owned())?;
    let control = swarm_id.map(str::to_owned);
    let (refresh, requests) = mpsc::channel();
    let (send, updates) = mpsc::channel();
    let last_swarm = start::remembered(state);
    #[cfg(unix)]
    let (probe, tmux) = mpsc::channel();
    let swarm_id = swarm_id.map(str::to_owned);
    let reader_state = state.to_owned();
    thread::Builder::new()
        .name("langspan-live-reader".into())
        .spawn(move || {
            let state = reader_state;
            #[cfg(unix)]
            let _ = probe.send(
                crate::tmux::Tmux::detect(&state)
                    .err()
                    .map(|e| e.to_string()),
            );
            let mut reader = Reader::default();
            while requests.recv().is_ok() {
                if send.send(reader.read(&state, swarm_id.as_deref())).is_err() {
                    break;
                }
            }
        })?;
    let mut view = View::for_terminal();
    view.last_swarm = last_swarm;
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
        while let Ok((said, tone)) = done.try_recv() {
            view.notice(&said, tone);
        }
        if next.is_some_and(|deadline| Instant::now() >= deadline) {
            refresh.send(())?;
            next = None;
        }
        view.notices.retain(|n| n.at.elapsed() < NOTICE);
        let now = view.title();
        if now != title {
            let _ = execute!(io::stdout(), SetTitle(&now));
            if let Some(swarm_id) = &control {
                let waiting = view.waiting_title().map(|(name, _)| name);
                let _ = jobs.send(swarm::Job::Flag {
                    swarm_id: swarm_id.clone(),
                    name: term::window_name(waiting),
                    title: now.clone(),
                });
            }
            title = now;
        }
        #[cfg(unix)]
        if terminal_closed()? {
            return Ok(None);
        }
        #[cfg(unix)]
        view.probe_start_versions();
        terminal.draw(|f| view.draw(f))?;
        let waiting = match event::poll(Duration::from_millis(150)) {
            Ok(waiting) => waiting,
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
            #[cfg(unix)]
            if let Some(choice) = &view.destination
                && let Err(error) = choice.check_grok_hooks(state)
            {
                view.start_error = Some(error.to_string());
                view.destination = None;
                continue;
            }
            return Ok(view.destination.map(|choice| (choice, view.start_goal)));
        }
    }
}

#[cfg(test)]
mod tests;
