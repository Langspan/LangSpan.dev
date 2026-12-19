use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use crossterm::{
    cursor::{MoveTo, Show},
    execute,
};
use langspan_core::DashboardEvent;
use ratatui::Terminal;
use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::buffer::CellWidth;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
#[cfg(test)]
use ratatui::widgets::Widget;

use crate::install::Vendor;
use crate::install::user_install::detect::{self, UserHome};
use crate::tui::Worker;
use crate::tui::launch::{Effect, Progress, Session};
use crate::tui::live::{Freshness, scoped_events, snapshot};

use super::{Mode, user_install};

const STALE_AFTER: Duration = Duration::from_secs(2);

struct Screen;

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut out = io::stdout();
        if let Ok((_, rows)) = crossterm::terminal::size() {
            let _ = execute!(out, MoveTo(0, rows.saturating_sub(1)));
        }
        let _ = execute!(out, Show);
        let _ = writeln!(out);
        let _ = out.flush();
    }
}

pub(crate) fn open_live(state: &Path) -> Result<u8, crate::Error> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("LangSpan's terminal interface needs an interactive terminal.".into());
    }
    crate::ipc::autostart::prepare_state_dir(state)?;
    #[cfg(unix)]
    let _quiet = crate::cli::terminal::Quiet::start(state)?;
    open(&UserHome::new(None)?, state)
}

pub(crate) fn open(home: &UserHome, state: &Path) -> Result<u8, crate::Error> {
    let result = interactive(home, state);
    #[cfg(unix)]
    if result.is_err() && crate::cli::terminal::terminal_closed().unwrap_or(false) {
        return Ok(0);
    }
    result
}

fn interactive(home: &UserHome, state: &Path) -> Result<u8, crate::Error> {
    #[cfg(unix)]
    let signals = crate::cli::exit_signals::ExitSignals::install()?;
    let updates = watch(state.to_path_buf());
    let initial = updates
        .recv_timeout(Duration::from_secs(2))
        .ok()
        .and_then(|(live, _)| live);
    let mut freshness = Freshness::new(initial.is_some(), Instant::now(), STALE_AFTER);
    let passed = initial.as_ref().map_or(0, |(_, passed)| *passed);
    let initial = initial.map(|(live, _)| live);
    let mut session = Session::open(initial, detected(home, state))
        .with_home(home, state)
        .with_runner(crate::tui::slash::child(state.to_path_buf()))
        .with_opener(crate::tui::slash::focus(state.to_path_buf()));
    if let Ok(cwd) = std::env::current_dir() {
        let home = home
            .home
            .canonicalize()
            .unwrap_or_else(|_| home.home.clone());
        let path = cwd
            .strip_prefix(home)
            .map(|p| Path::new("~").join(p))
            .unwrap_or_else(|_| cwd.clone());
        session.app.location = super::brand::literal(path.to_string_lossy());
        if let Ok(branch) = crate::git::output(
            &cwd,
            &["symbolic-ref", "--short", "HEAD"],
            Instant::now() + Duration::from_millis(200),
            4096,
        ) {
            let name = String::from_utf8_lossy(&branch);
            session
                .app
                .location
                .push_str(&format!(" ({})", super::brand::literal(name.trim())));
        }
    }
    session.set_checks_passed(passed);
    let (_screen, mut terminal) = open_screen()?;
    let interval = Duration::from_millis(200);
    let mut next_refresh = Instant::now() + interval;
    let mut misdrawn = 0;
    let mut history = History::for_session(&session);
    loop {
        #[cfg(unix)]
        if signals.requested() || crate::cli::terminal::terminal_closed()? {
            return Ok(0);
        }
        let size = terminal.size()?;
        session.rows = size.height;
        history.extend(session.scrollback(size.width));
        let drawn = history.draw(&mut terminal, &session);
        match drawn {
            Ok(_) => misdrawn = 0,
            Err(error) if misdrawn >= 3 => return Err(error.into()),
            Err(_) => misdrawn += 1,
        }
        let polled = match event::poll(next_refresh.saturating_duration_since(Instant::now())) {
            Ok(ready) => ready,
            Err(_) => return Ok(0),
        };
        if Instant::now() >= next_refresh {
            session.tick();
            if session.quit_ready() {
                return Ok(0);
            }
            let mut heard = false;
            while let Ok((live, events)) = updates.try_recv() {
                heard = true;
                apply_read(&mut session, &mut freshness, live, Instant::now());
                session.feed(&events);
            }
            if !heard {
                apply_read(&mut session, &mut freshness, None, Instant::now());
            }
            next_refresh = Instant::now() + interval;
        }
        if !polled {
            continue;
        }
        let event = match event::read() {
            Ok(event) => event,
            Err(_) => return Ok(0),
        };
        let Event::Key(key) = event else {
            continue;
        };
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            continue;
        }
        if drive(home, state, &mut session, key) {
            return Ok(0);
        }
    }
}

fn apply_read(
    session: &mut Session,
    freshness: &mut Freshness,
    live: Option<Counted>,
    now: Instant,
) {
    match live {
        Some((live, passed)) => {
            freshness.record(true, now);
            session.set_checks_passed(passed);
            session.set_live(Some(live));
        }
        None if !freshness.record(false, now) => session.set_live(None),
        None => {}
    }
}

fn drive(home: &UserHome, state: &Path, session: &mut Session, key: KeyEvent) -> bool {
    match session.key(key) {
        Effect::Quit => true,
        Effect::Stay => false,
        Effect::Install => {
            let chosen = session.chosen_tools();
            let (home, state) = (home.clone(), state.to_path_buf());
            session.begin_install(move |progress| connect(&home, &state, &chosen, &progress));
            false
        }
    }
}

fn connect(home: &UserHome, state: &Path, chosen: &[usize], progress: &Sender<Progress>) {
    let (result, output) = super::say::captured(|| apply_install(home, state, chosen, progress));
    let _ = progress.send(Progress::Output(tilde(&home.home, output)));
    let _ = progress.send(match result {
        Ok(report) => Progress::Finished(report.steps, report.note),
        Err(error) => Progress::Failed(error.to_string()),
    });
}

fn tilde(home: &Path, lines: Vec<String>) -> Vec<String> {
    let mut homes = vec![home.to_path_buf()];
    homes.extend(std::fs::canonicalize(home).ok());
    homes.sort_by_key(|home| std::cmp::Reverse(home.as_os_str().len()));
    let homes: Vec<String> = (homes.iter())
        .map(|home| {
            home.display()
                .to_string()
                .trim_end_matches(['/', '\\'])
                .to_owned()
        })
        .filter(|home| home.len() > 1)
        .collect();
    let under = |line: String, home: &String| {
        ['/', '\\'].into_iter().fold(line, |line, sep| {
            line.replace(&format!("{home}{sep}"), &format!("~{sep}"))
        })
    };
    (lines.into_iter())
        .map(|line| homes.iter().fold(line, under))
        .collect()
}

fn open_screen() -> Result<(Screen, Terminal<CrosstermBackend<io::Stdout>>), crate::Error> {
    enable_raw_mode()?;
    let screen = Screen;
    #[cfg(unix)]
    crate::cli::allow_partial_terminal_input()?;
    let terminal = launch_terminal(CrosstermBackend::new(io::stdout()))?;
    Ok((screen, terminal))
}

pub(crate) fn launch_terminal<B: Backend>(mut backend: B) -> Result<Terminal<B>, B::Error> {
    let size = backend.size()?;
    backend.set_cursor_position((0, size.height.saturating_sub(1)))?;
    backend.append_lines(size.height)?;
    backend.set_cursor_position((0, 0))?;
    Terminal::new(backend)
}

pub(crate) use history::History;

mod history {
    use super::*;

    pub(crate) struct History {
        welcome_offset: Option<usize>,
        welcome_crop: Option<(ratatui::layout::Rect, usize)>,
        lines: Vec<Line<'static>>,
        filled: bool,
    }

    impl History {
        pub(super) fn new(welcome_offset: Option<usize>, lines: Vec<Line<'static>>) -> Self {
            Self {
                welcome_offset,
                welcome_crop: None,
                lines,
                filled: false,
            }
        }

        pub(crate) fn for_session(session: &Session) -> Self {
            Self::new((!session.swarm_active()).then_some(0), Vec::new())
        }

        #[cfg(test)]
        pub(super) fn welcome_offset(&self) -> Option<usize> {
            self.welcome_offset
        }

        #[cfg(test)]
        pub(super) fn into_lines(self) -> Vec<Line<'static>> {
            self.lines
        }

        pub(crate) fn extend(&mut self, lines: impl IntoIterator<Item = Line<'static>>) {
            self.lines.extend(lines);
        }

        pub(crate) fn draw<B: Backend>(
            &mut self,
            terminal: &mut Terminal<B>,
            session: &Session,
        ) -> Result<(), B::Error> {
            terminal.autoresize()?;
            let area = terminal.get_frame().area();
            let columns = usize::from(area.width);
            self.lines = (std::mem::take(&mut self.lines).into_iter())
                .flat_map(|line| fit(line, columns))
                .collect();
            let live = session.visible_lines(area.width, area.height);
            let room = usize::from(area.height) - live.len();
            if room == 0 && !self.filled {
                terminal.clear()?;
            }
            self.filled = room == 0;

            let mut banner = Vec::new();
            if let Some(offset) = self.welcome_offset {
                banner.extend(
                    crate::tui::shell::welcome(session.app.palette, area.width)
                        .into_iter()
                        .flat_map(|line| fit(line, columns)),
                );
                let overflow = if session.swarm_active() {
                    banner.len()
                } else {
                    (banner.len() + self.lines.len())
                        .saturating_sub(room)
                        .min(banner.len())
                };
                let overflow = match self.welcome_crop {
                    Some((previous, crop)) if previous == area => overflow.max(crop),
                    _ => overflow,
                };
                flush_scrollback(terminal, banner.drain(..overflow).skip(offset).collect())?;
                self.welcome_crop = Some((area, overflow));
                self.welcome_offset = (!banner.is_empty()).then_some(offset.max(overflow));
            }

            if area.height > 0 && self.lines.len() > room {
                let overflow = self.lines.len() - room;
                let drained: Vec<_> = self.lines.drain(..overflow).collect();
                flush_scrollback(terminal, drained)?;
            }
            render_frame(terminal, &banner, &self.lines, room, live)
        }
    }
}

fn flush_scrollback<B: Backend>(
    terminal: &mut Terminal<B>,
    mut lines: Vec<Line<'static>>,
) -> Result<(), B::Error> {
    let area = terminal.get_frame().area();
    if area.height == 0 {
        return Ok(());
    }
    while !lines.is_empty() {
        let count = lines.len().min(usize::from(area.height));
        let rows: Vec<_> = lines.drain(..count).collect();
        terminal.draw(|frame| frame.render_widget(Paragraph::new(rows), frame.area()))?;
        terminal
            .backend_mut()
            .set_cursor_position((0, area.height - 1))?;
        terminal.backend_mut().append_lines(count as u16)?;
        terminal.clear()?;
    }
    Ok(())
}

fn render_frame<B: Backend>(
    terminal: &mut Terminal<B>,
    banner: &[Line<'static>],
    lines: &[Line<'static>],
    room: usize,
    live: Vec<Line<'static>>,
) -> Result<(), B::Error> {
    terminal.draw(|frame| {
        let total = banner.len() + lines.len();
        let start = total.saturating_sub(room);
        let mut rows: Vec<_> = banner.iter().chain(lines).skip(start).cloned().collect();
        rows.resize(room, Line::default());
        rows.extend(live);
        frame.render_widget(Paragraph::new(rows), frame.area());
    })?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn draw_inline<B: Backend>(
    terminal: &mut Terminal<B>,
    session: &Session,
    transcript: &mut Vec<Line<'static>>,
) -> Result<(), B::Error> {
    let mut history = History::new(None, std::mem::take(transcript));
    let result = history.draw(terminal, session);
    *transcript = history.into_lines();
    result
}

fn fit(line: Line<'static>, columns: usize) -> Vec<Line<'static>> {
    if columns == 0 || rendered_cells(&line) <= columns {
        return vec![line];
    }
    let blank = Line::default().style(line.style);
    let (mut rows, mut row, mut used) = (Vec::new(), blank.clone(), 0);
    for span in line.spans {
        let style = span.style;
        let mut text = String::new();
        for grapheme in span.styled_graphemes(line.style) {
            let width = usize::from(grapheme.symbol.cell_width());
            if used > 0 && used + width > columns {
                row.push_span(Span::styled(std::mem::take(&mut text), style));
                rows.push(std::mem::replace(&mut row, blank.clone()));
                used = 0;
            }
            used += width;
            text.push_str(grapheme.symbol);
        }
        row.push_span(Span::styled(text, style));
    }
    rows.push(row);
    rows
}

fn rendered_cells(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .flat_map(|span| span.styled_graphemes(line.style))
        .map(|grapheme| usize::from(grapheme.symbol.cell_width()))
        .sum()
}

type Live = (langspan_core::StateSummary, Vec<Worker>);

type Counted = (Live, u32);

fn watch(state: PathBuf) -> Receiver<(Option<Counted>, Vec<DashboardEvent>)> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("langspan-tui-watch".into())
        .spawn(move || {
            let mut after = None;
            loop {
                let next = Instant::now() + Duration::from_millis(200);
                let page =
                    after.and_then(|seq| crate::dashboard::read_events(&state, seq, 50).ok());
                let read = read_workspace(&state, Duration::from_millis(400));
                let mut events = Vec::new();
                if let Some((root, _, dashboard)) = &read {
                    if let Some(page) = page {
                        after = Some(page.next);
                        events = scoped_events(root, dashboard, page.events);
                    } else if after.is_none() {
                        after = crate::person::watch::head_seq(&state).ok();
                    }
                }
                let live = read.map(|(root, (summary, passed), dashboard)| {
                    (snapshot(&root, summary, &dashboard), passed)
                });
                if tx.send((live, events)).is_err() {
                    return;
                }
                crate::process::bounded::wait_for_deadline(next);
            }
        });
    rx
}

fn read_workspace(
    state: &Path,
    budget: Duration,
) -> Option<(
    String,
    (langspan_core::StateSummary, u32),
    langspan_core::Dashboard,
)> {
    if cfg!(unix) && !state.join("daemon.sock").exists() {
        return None;
    }
    let dir = std::env::current_dir().ok()?;
    let now = crate::store::wall_now_ms();
    let from_ms = crate::time::midnight_now_ms(now);
    let root = crate::person::status_line::resolved_root(&dir.to_string_lossy());
    let deadline = Instant::now() + budget;
    let crate::person::status_line::Answer::Summary(summary, _, passed) =
        crate::person::status_line::ask_for_output(state, &dir, from_ms, deadline, false)
    else {
        return None;
    };
    let dashboard_request =
        crate::protocol::Request::new("read", langspan_core::Command::Dashboard);
    let reply = crate::ipc::client::call_until(state, &dashboard_request, deadline).ok()?;
    match reply.outcome {
        langspan_core::Outcome::Dashboard { dashboard } => {
            Some((root, (summary, passed), dashboard))
        }
        _ => None,
    }
}

fn claude_plugin(home: &UserHome) -> bool {
    crate::tui::model::claude_plugin_enabled(home)
}

fn connected(host: Vendor, report: &detect::HostReport, claude_plugin: bool) -> bool {
    host == Vendor::ClaudeCode && claude_plugin
        || report.user_install == detect::UserInstall::Current
}

fn detected(home: &UserHome, state: &Path) -> [bool; 5] {
    let seen = |vendor: Vendor| detect::inspect(vendor, home, state).present == Some(true);
    let grok = home.detected_grok_home().is_some();
    std::array::from_fn(|slot| match slot {
        0 => seen(Vendor::ClaudeCode),
        1 => seen(Vendor::Codex),
        2 => grok,
        3 => seen(Vendor::Antigravity),
        _ => seen(Vendor::Cursor),
    })
}

struct InstallReport {
    steps: Vec<(usize, u8)>,
    note: Option<String>,
}

fn apply_install(
    home: &UserHome,
    state: &Path,
    chosen: &[usize],
    progress: &Sender<Progress>,
) -> Result<InstallReport, crate::Error> {
    let mut options = install_options(home, state, chosen)?;
    user_install(true, &mut options, Mode::Apply)?;
    let root = std::env::current_dir().ok();
    let saved = evidence(home, state, chosen, false, root.as_deref());
    let _ = progress.send(Progress::Saved(
        saved
            .iter()
            .filter(|(_, step)| *step > 0)
            .map(|(tool, _)| *tool)
            .collect(),
    ));
    let sync = super::background_sync(home, state)?;
    let steps = evidence(home, state, chosen, sync.ready, root.as_deref());
    let note = note_for(
        &steps,
        chosen,
        sync.detail.as_deref(),
        home,
        root.as_deref(),
    );
    Ok(InstallReport { steps, note })
}

fn install_options(
    home: &UserHome,
    state: &Path,
    chosen: &[usize],
) -> Result<std::collections::BTreeMap<String, String>, crate::Error> {
    let hosts = host_list(chosen);
    let grok_on = chosen.contains(&2);
    if hosts.is_empty() && !grok_on {
        return Err("Pick at least one tool to connect.".into());
    }
    let mut options = std::collections::BTreeMap::new();
    if home.explicit() {
        options.insert("--home".to_owned(), home.home.display().to_string());
    }
    options.insert("--state-dir".to_owned(), state.display().to_string());
    options.insert("--hosts".to_owned(), hosts);
    options.insert(
        "--grok".to_owned(),
        if grok_on { "yes" } else { "no" }.to_owned(),
    );
    if chosen.iter().any(|tool| matches!(tool, 0 | 2 | 4)) {
        options.insert("--statusline".to_owned(), "on".to_owned());
    }
    Ok(options)
}

fn host_list(chosen: &[usize]) -> String {
    let mut hosts = String::new();
    for tool in chosen {
        let Some(vendor) = vendor_of(*tool) else {
            continue;
        };
        if !hosts.is_empty() {
            hosts.push(',');
        }
        hosts.push_str(vendor.name());
    }
    hosts
}

fn vendor_of(tool: usize) -> Option<Vendor> {
    match tool {
        0 => Some(Vendor::ClaudeCode),
        1 => Some(Vendor::Codex),
        3 => Some(Vendor::Antigravity),
        4 => Some(Vendor::Cursor),
        _ => None,
    }
}

fn tool_name(tool: usize) -> Option<&'static str> {
    match tool {
        0 => Some("Claude Code"),
        1 => Some("Codex"),
        2 => Some("Grok Build"),
        3 => Some("Antigravity"),
        4 => Some("Legacy CLI"),
        _ => None,
    }
}

fn evidence(
    home: &UserHome,
    state: &Path,
    chosen: &[usize],
    ready: bool,
    root: Option<&Path>,
) -> Vec<(usize, u8)> {
    let plugin = claude_plugin(home);
    chosen
        .iter()
        .map(|tool| (*tool, step(*tool, home, state, plugin, ready, root)))
        .collect()
}

fn step(
    tool: usize,
    home: &UserHome,
    state: &Path,
    plugin: bool,
    ready: bool,
    root: Option<&Path>,
) -> u8 {
    if tool == 2 {
        return grok_step(home, ready);
    }
    let Some(vendor) = vendor_of(tool) else {
        return 0;
    };
    let report = detect::inspect(vendor, home, state);
    if !connected(vendor, &report, plugin) {
        return 0;
    }
    if !ready {
        return 1;
    }
    if vendor == Vendor::Codex && crate::cli::doctor::codex_trust_problem(home, root).is_some() {
        return 1;
    }
    2
}

fn grok_connected(home: &UserHome) -> bool {
    let Some(dir) = crate::install::grok::home(&home.home, home.env_path("GROK_HOME")) else {
        return false;
    };
    crate::install::read(&crate::install::grok::hooks_path(&dir))
        .ok()
        .flatten()
        .and_then(|value| serde_json::to_string(&value).ok())
        .is_some_and(|text| text.contains("langspan-managed:grok:v1"))
}

fn grok_step(home: &UserHome, ready: bool) -> u8 {
    if !grok_connected(home) {
        0
    } else if ready {
        2
    } else {
        1
    }
}

fn note_for(
    steps: &[(usize, u8)],
    chosen: &[usize],
    detail: Option<&str>,
    home: &UserHome,
    root: Option<&Path>,
) -> Option<String> {
    if steps.iter().all(|(_, step)| *step == 2) {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(detail) = detail {
        parts.push(detail.to_owned());
    }
    for tool in chosen {
        let saved = steps
            .iter()
            .find(|(id, _)| id == tool)
            .is_some_and(|(_, step)| *step > 0);
        if !saved && let Some(name) = tool_name(*tool) {
            parts.push(format!("{name} was not saved."));
        }
    }
    if chosen.contains(&1)
        && let Some(problem) = crate::cli::doctor::codex_trust_problem(home, root)
    {
        parts.push(problem);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyModifiers};
    use ratatui::backend::TestBackend;

    fn inline_terminal(
        backend: TestBackend,
    ) -> Result<Terminal<TestBackend>, std::convert::Infallible> {
        launch_terminal(backend)
    }

    fn assert_prompt(terminal: &Terminal<TestBackend>, last: u16) {
        let buffer = terminal.backend().buffer();
        let row = |y: u16| -> String {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        };
        assert!(row(last).contains("? for shortcuts"), "{buffer:?}");
        assert!(row(last - 1).starts_with('╰'));
        assert!(row(last - 2).contains("> Say what you want built"));
    }

    #[test]
    fn prompt_follows_short_transcript() {
        let mut terminal = inline_terminal(TestBackend::new(80, 40)).unwrap();
        let session = Session::open(None, [false; 5]);
        draw_inline(&mut terminal, &session, &mut Vec::new()).unwrap();
        assert_prompt(&terminal, 39);
        assert!(
            terminal.backend().buffer()[(2, 9)]
                .symbol()
                .trim()
                .is_empty()
        );
    }

    #[test]
    fn launch_terminal_without_a_folder_omits_the_folder_row_from_the_welcome_card() {
        let mut terminal = launch_terminal(TestBackend::new(80, 24)).unwrap();
        let mut session = Session::open(None, [false; 5]);
        session.app.palette = crate::tui::motion::Palette::color();
        let mut history = History::for_session(&session);
        history.draw(&mut terminal, &session).unwrap();
        let buffer = terminal.backend().buffer();
        let row = |y: u16| -> String {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        };
        let aside: Vec<String> = (0..12)
            .map(|y| row(y).chars().skip(24).collect::<String>())
            .collect();
        assert_eq!(
            aside,
            [
                "",
                "",
                "",
                "  LangSpan",
                "  Say what you want built.",
                "  Your agents split the work.",
                "",
                "  / for commands",
                "",
                "",
                "",
                "",
            ]
        );
        let below: Vec<String> = (12..19).map(row).collect();
        assert_eq!(below, ["", "", "", "", "", "", ""]);
        assert_prompt(&terminal, 23);
    }

    #[test]
    fn partially_scrolled_welcome_reflows_at_the_new_size() {
        let mut session = Session::open(None, [false; 5]);
        session.app.palette = crate::tui::motion::Palette::color();
        for width in [59, 80] {
            let mut history = History::for_session(&session);
            let mut terminal = launch_terminal(TestBackend::new(80, 14)).unwrap();
            history.draw(&mut terminal, &session).unwrap();
            assert!(matches!(history.welcome_offset(), Some(1..)));

            terminal.backend_mut().resize(width, 24);
            history.draw(&mut terminal, &session).unwrap();
            let mut fresh = launch_terminal(TestBackend::new(width, 24)).unwrap();
            History::for_session(&session)
                .draw(&mut fresh, &session)
                .unwrap();
            assert_eq!(terminal.backend().buffer(), fresh.backend().buffer());
        }
    }

    #[test]
    fn dismissing_menu_keeps_scrolled_welcome_rows_in_history() {
        let mut session = Session::open(None, [false; 5]);
        session.app.palette = crate::tui::motion::Palette::color();
        let mut terminal = launch_terminal(TestBackend::new(80, 20)).unwrap();
        let mut history = History::for_session(&session);
        session.key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::empty()));
        history.draw(&mut terminal, &session).unwrap();
        assert!(matches!(history.welcome_offset(), Some(1..)));
        let first_row = |terminal: &Terminal<TestBackend>| -> String {
            (0..80)
                .map(|x| terminal.backend().buffer()[(x, 0)].symbol())
                .collect()
        };
        let remaining = first_row(&terminal);
        session.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()));
        history.draw(&mut terminal, &session).unwrap();
        assert_eq!(first_row(&terminal), remaining);
    }

    #[test]
    fn resizing_back_to_a_short_window_keeps_welcome_scrollback_once() {
        let mut session = Session::open(None, [false; 5]);
        session.app.palette = crate::tui::motion::Palette::color();
        let mut terminal = launch_terminal(TestBackend::new(80, 14)).unwrap();
        let mut history = History::for_session(&session);
        let initial_rows = terminal.backend().scrollback().area.height;
        history.draw(&mut terminal, &session).unwrap();
        let scrolled_rows = terminal.backend().scrollback().area.height;
        assert!(scrolled_rows > initial_rows);

        for height in [24, 14] {
            terminal.backend_mut().resize(80, height);
            history.draw(&mut terminal, &session).unwrap();
            assert_eq!(terminal.backend().scrollback().area.height, scrolled_rows);
        }
    }

    #[test]
    fn history_scrolls_welcome_away_as_soon_as_swarm_launch_succeeds() {
        let mut terminal = launch_terminal(TestBackend::new(80, 24)).unwrap();
        let mut session = Session::open(None, [true, false, false, false, false]);
        session.app.palette = crate::tui::motion::Palette::color();
        session.app.connected[0] = true;
        session.app =
            std::mem::take(&mut session.app).with_launcher(std::sync::Arc::new(|_| Ok(())));
        let mut history = History::for_session(&session);
        history.draw(&mut terminal, &session).unwrap();
        let screen_text = |terminal: &Terminal<TestBackend>| -> String {
            let buffer = terminal.backend().buffer();
            (0..buffer.area.height)
                .map(|y| {
                    (0..buffer.area.width)
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(screen_text(&terminal).contains("Say what you want built."));

        session.app.start_swarm("add dark mode");
        session.tick();
        history.extend(session.scrollback(80));
        history.draw(&mut terminal, &session).unwrap();

        let visible = screen_text(&terminal);
        assert!(!visible.contains("Say what you want built."), "{visible}");
        assert!(
            !visible.chars().any(|c| matches!(c, '▀' | '▄' | '█')),
            "{visible}"
        );
        assert!(visible.contains("Swarm started"), "{visible}");
        let scrollback = terminal.backend().scrollback();
        let scrolled: String = (0..scrollback.area.height)
            .map(|y| {
                (0..scrollback.area.width)
                    .map(|x| scrollback[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(scrolled.contains("Say what you want built."), "{scrolled}");
    }

    #[test]
    fn inline_onboarding_pins_the_dialog_hint_to_the_last_row() {
        let mut terminal = inline_terminal(TestBackend::new(96, 32)).unwrap();
        let session = Session::goal_dialog([true, false, false, false, false]);
        draw_inline(&mut terminal, &session, &mut Vec::new()).unwrap();
        let buffer = terminal.backend().buffer();
        let status: String = (0..96).map(|x| buffer[(x, 31)].symbol()).collect();
        assert!(status.contains("Esc to go back"), "{status}");
    }

    #[test]
    fn inline_prompt_follows_events_until_the_screen_fills() {
        let mut terminal = inline_terminal(TestBackend::new(80, 40)).unwrap();
        let session = Session::open(None, [false; 5]);
        draw_inline(&mut terminal, &session, &mut Vec::new()).unwrap();
        let mut transcript = Vec::new();
        for count in 1..=45 {
            transcript.push(Line::from(format!("event {count}")));
            draw_inline(&mut terminal, &session, &mut transcript).unwrap();
            let latest_row = (count - 1).min(34);
            assert_prompt(&terminal, 39);
            let buffer = terminal.backend().buffer();
            let latest: String = (0..80).map(|x| buffer[(x, latest_row)].symbol()).collect();
            assert_eq!(latest.trim_end(), format!("event {count}"));
        }
    }

    #[test]
    fn inline_prompt_tracks_a_taller_or_narrower_terminal() {
        let mut terminal = inline_terminal(TestBackend::new(80, 24)).unwrap();
        let session = Session::open(None, [false; 5]);
        draw_inline(&mut terminal, &session, &mut Vec::new()).unwrap();
        for (cols, rows) in [(100, 30), (80, 24)] {
            terminal.backend_mut().resize(cols, rows);
            draw_inline(&mut terminal, &session, &mut Vec::new()).unwrap();
            assert_prompt(&terminal, rows - 1);
        }
    }

    #[test]
    fn a_narrower_terminal_keeps_the_whole_kept_row_in_scrollback() {
        let mut terminal = inline_terminal(TestBackend::new(60, 24)).unwrap();
        let session = Session::open(None, [false; 5]);
        let mut transcript = Vec::new();
        for count in 1..=30 {
            transcript.push(Line::from(format!("early {count}")));
            draw_inline(&mut terminal, &session, &mut transcript).unwrap();
        }
        transcript.push(Line::from(format!("{}TAIL", "a".repeat(40))));
        draw_inline(&mut terminal, &session, &mut transcript).unwrap();
        terminal.backend_mut().resize(30, 24);
        for count in 1..=40 {
            transcript.push(Line::from(format!("event {count}")));
            draw_inline(&mut terminal, &session, &mut transcript).unwrap();
        }
        let scrollback = terminal.backend().scrollback();
        let rows: Vec<String> = (0..scrollback.area.height)
            .map(|y| (0..30).map(|x| scrollback[(x, y)].symbol()).collect())
            .collect();
        assert!(rows.iter().any(|row| row.contains("TAIL")), "{rows:#?}");
    }

    #[test]
    fn a_kept_halfwidth_dakuten_row_keeps_its_tail() {
        let line = Line::from(format!(
            "{}{}{}TAIL",
            "\u{FF76}\u{FF9E}".repeat(2),
            "\u{FF8A}\u{FF9F}".repeat(2),
            "a".repeat(18),
        ));
        let rows = fit(line, 30);
        let height = u16::try_from(rows.len()).unwrap();
        let area = ratatui::layout::Rect::new(0, 0, 30, height);
        let mut buffer = ratatui::buffer::Buffer::empty(area);
        Paragraph::new(rows).render(area, &mut buffer);
        let rendered: Vec<String> = (0..height)
            .map(|y| (0..30).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        assert!(
            rendered.iter().any(|row| row.contains("TAIL")),
            "{rendered:#?}"
        );
    }

    #[test]
    fn inline_help_keeps_the_prompt_visible_on_a_short_screen() {
        let mut terminal = inline_terminal(TestBackend::new(80, 4)).unwrap();
        let mut session = Session::open(None, [false; 5]);
        session.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::empty()));
        draw_inline(&mut terminal, &session, &mut Vec::new()).unwrap();
        assert_prompt(&terminal, 3);
    }

    #[test]
    fn one_failed_dashboard_read_keeps_the_roster_until_the_grace_ends() {
        use crate::tui::{fixtures, model::State};
        let t0 = Instant::now();
        let worker = fixtures::worker(0, 0, State::Moving, 0, 0);
        let mut session = Session::open(None, [false; 5]);
        let mut freshness = Freshness::new(false, t0, STALE_AFTER);
        let live = (langspan_core::StateSummary::default(), vec![worker]);
        apply_read(&mut session, &mut freshness, Some((live, 0)), t0);
        let blip = t0 + Duration::from_millis(200);
        apply_read(&mut session, &mut freshness, None, blip);
        let shown = card(&session);
        assert!(!shown.contains("background service stopped"), "{shown}");
        assert_eq!(session.app.data().workers.len(), 1);

        let expired = t0 + Duration::from_millis(2100);
        apply_read(&mut session, &mut freshness, None, expired);
        let shown = card(&session);
        assert!(shown.contains("background service stopped"), "{shown}");
        assert!(session.app.data().workers.is_empty());
    }

    #[test]
    fn native_windows_paths_under_home_take_a_tilde() {
        let shown = tilde(
            Path::new(r"C:\Users\me"),
            vec![
                r"Wrote C:\Users\me\.claude\settings.json".into(),
                r"Wrote C:\Users\me2\x".into(),
            ],
        );
        assert_eq!(
            shown,
            [r"Wrote ~\.claude\settings.json", r"Wrote C:\Users\me2\x"]
        );
    }

    fn press_enter() -> KeyEvent {
        KeyEvent::new(KeyCode::Enter, KeyModifiers::empty())
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("ls-c10b-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("home/.grok")).unwrap();
        path
    }

    fn card(session: &Session) -> String {
        crate::tui::shell::text(&session.live_lines(80), 80).join("\n")
    }

    fn printed(session: &mut Session) -> String {
        crate::tui::shell::text(&session.scrollback(80), 80).join("\n")
    }

    fn status(name: &str, connected: bool, ready: bool) -> String {
        format!(
            "{name} {} connected · {} ready",
            if connected { "✓" } else { "○" },
            if ready { "✓" } else { "○" }
        )
    }

    fn tick_until_printed(session: &mut Session, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut shown = String::new();
        while !shown.contains(text) && Instant::now() < deadline {
            session.tick();
            shown.push_str(&printed(session));
        }
        shown
    }

    fn write_grok_hooks(home: &std::path::Path) {
        let hooks = home.join(".grok/hooks/langspan.json");
        std::fs::create_dir_all(hooks.parent().unwrap()).unwrap();
        std::fs::write(
            hooks,
            "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"command\":\"langspan --caller grok # langspan-managed:grok:v1\"}]}]}}\n",
        )
        .unwrap();
    }

    fn write_claude_plugin(home: &std::path::Path) {
        let settings = home.join(".claude/settings.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(
            settings,
            "{\"enabledPlugins\":{\"langspan@langspan\":true}}\n",
        )
        .unwrap();
    }

    #[test]
    fn connect_sets_up_the_status_line_in_each_chosen_tool() {
        let base = scratch("statusline");
        write_claude_plugin(&base.join("home"));
        let home = UserHome::new(Some(base.join("home"))).unwrap();
        let mut options = install_options(&home, &base.join("state"), &[0, 2]).unwrap();
        user_install(true, &mut options, Mode::Apply).unwrap();
        let mark = " statusline # langspan-managed:claude-code:statusline:v1";
        let claude: serde_json::Value = serde_json::from_slice(
            &std::fs::read(base.join("home/.claude/settings.json")).unwrap(),
        )
        .unwrap();
        let command = claude["statusLine"]["command"].as_str().unwrap_or_default();
        assert!(command.ends_with(mark), "{claude}");
        let grok = std::fs::read_to_string(base.join("home/.grok/config.toml")).unwrap_or_default();
        assert!(grok.contains("[ui.status_line]"), "{grok}");
        assert!(grok.contains(mark), "{grok}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn connect_runs_inside_the_tui_and_its_steps_tick_over() {
        use crate::tui::launch::Progress;
        let mut session = Session::goal_dialog([false, true, false, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let (gate, wait) = std::sync::mpsc::channel::<()>();
        let started = Instant::now();
        session.begin_install(move |progress| {
            let _ = progress.send(Progress::Saved(vec![1]));
            let _ = wait.recv_timeout(Duration::from_secs(3));
            let _ = progress.send(Progress::Finished(vec![(1, 2)], None));
        });
        let blocked = started.elapsed();
        assert!(
            blocked < Duration::from_secs(1),
            "Connect blocked the terminal for {blocked:?}"
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while !card(&session).contains(&status("Codex", true, false)) && Instant::now() < deadline {
            session.tick();
        }
        let shown = card(&session);
        assert!(shown.contains("◆ Connecting Codex"), "{shown}");
        assert!(shown.contains(&status("Codex", true, false)), "{shown}");
        gate.send(()).unwrap();
        let shown = tick_until_printed(&mut session, "◆ Connected Codex");
        assert!(shown.contains("◆ Connected Codex"), "{shown}");
        assert!(!card(&session).contains("Connecting"), "{shown}");
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::empty())
    }

    fn gated_install(session: &mut Session) -> std::sync::mpsc::Sender<()> {
        use crate::tui::launch::Progress;
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let (gate, wait) = std::sync::mpsc::channel::<()>();
        session.begin_install(move |progress| {
            let _ = wait.recv_timeout(Duration::from_secs(3));
            let _ = progress.send(Progress::Finished(vec![(1, 2)], None));
        });
        gate
    }

    fn tick_until(session: &mut Session, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !card(session).contains(text) && Instant::now() < deadline {
            session.tick();
        }
        card(session)
    }

    #[test]
    fn esc_during_connect_keeps_the_install_on_screen_until_it_finishes() {
        let mut session = Session::goal_dialog([false, true, false, false, false]);
        let gate = gated_install(&mut session);
        assert!(matches!(session.key(press(KeyCode::Esc)), Effect::Stay));
        session.tick();
        let shown = card(&session);
        assert!(shown.contains("◆ Connecting Codex"), "{shown}");
        gate.send(()).unwrap();
        let shown = tick_until_printed(&mut session, "◆ Connected Codex");
        assert!(shown.contains("◆ Connected Codex"), "{shown}");
    }

    #[test]
    fn quit_during_connect_waits_for_the_install_to_finish() {
        for quit in [KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)] {
            let mut session = Session::goal_dialog([false, true, false, false, false]);
            let gate = gated_install(&mut session);
            assert!(matches!(session.key(quit), Effect::Stay));
            assert!(matches!(session.key(quit), Effect::Stay));
            session.tick();
            assert!(!session.quit_ready());
            gate.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(2);
            while !session.quit_ready() && Instant::now() < deadline {
                session.tick();
            }
            assert!(session.quit_ready());
        }
    }

    #[test]
    fn retry_after_a_sync_error_stays_connecting_until_the_retry_finishes() {
        use crate::tui::launch::Progress;
        let mut session = Session::goal_dialog([false, true, false, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        session.begin_install(|progress| {
            let _ = progress.send(Progress::Saved(vec![1]));
            let _ = progress.send(Progress::Failed("Background sync did not start.".into()));
        });
        let shown = tick_until(&mut session, "Background sync did not start.");
        assert!(shown.contains("Start a swarm on"), "{shown}");
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let (gate, wait) = std::sync::mpsc::channel::<()>();
        let (sent, saved) = std::sync::mpsc::channel::<()>();
        session.begin_install(move |progress| {
            let _ = progress.send(Progress::Saved(vec![1]));
            let _ = sent.send(());
            let _ = wait.recv_timeout(Duration::from_secs(3));
            let _ = progress.send(Progress::Failed("Background sync stopped.".into()));
        });
        let shown = card(&session);
        assert!(shown.contains(&status("Codex", false, false)), "{shown}");
        saved.recv_timeout(Duration::from_secs(2)).unwrap();
        session.tick();
        let shown = card(&session);
        assert!(shown.contains(&status("Codex", true, false)), "{shown}");
        assert!(!printed(&mut session).contains("◆ Connected"), "{shown}");
        assert!(matches!(session.key(press_enter()), Effect::Stay));
        let shown = card(&session);
        assert!(shown.contains("◆ Connecting Codex"), "{shown}");
        gate.send(()).unwrap();
        let shown = tick_until(&mut session, "Background sync stopped.");
        assert!(shown.contains("Background sync stopped."), "{shown}");
    }

    #[test]
    fn closing_the_session_waits_for_the_install_worker() {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut session = Session::goal_dialog([false, true, false, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let flag = done.clone();
        session.begin_install(move |_| {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        drop(session);
        assert!(done.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn grok_only_approval_stays_unconnected_until_its_hooks_are_written() {
        let base = scratch("only");
        let home = UserHome::new(Some(base.join("home"))).unwrap();
        let state = base.join("state");
        let mut session = Session::goal_dialog([false, false, true, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let missing = evidence(&home, &state, &[2], true, None);
        assert_eq!(missing, vec![(2, 0)]);
        session.installed(&missing, note_for(&missing, &[2], None, &home, None));
        let shown = printed(&mut session);
        assert!(shown.contains("◆ Nothing was connected"), "{shown}");
        assert!(!shown.contains("◆ Connected"), "{shown}");
        assert!(shown.contains("Grok Build was not saved."), "{shown}");

        write_grok_hooks(&home.home);
        let saved = evidence(&home, &state, &[2], false, None);
        assert_eq!(saved, vec![(2, 1)]);
        let mut session = Session::goal_dialog([false, false, true, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        session.installed(
            &saved,
            note_for(
                &saved,
                &[2],
                Some("Background sync is turned off, so these tools are not ready."),
                &home,
                None,
            ),
        );
        let shown = printed(&mut session);
        assert!(shown.contains("◆ Connected Grok Build"), "{shown}");
        assert!(
            shown.contains("Background sync is turned off, so these tools are not ready."),
            "{shown}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mixed_approval_marks_only_hosts_whose_install_was_saved() {
        let base = scratch("mixed");
        let home = UserHome::new(Some(base.join("home"))).unwrap();
        let state = base.join("state");
        let chosen = [0usize, 2];
        let mut session = Session::goal_dialog([true, false, true, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let missing = evidence(&home, &state, &chosen, true, None);
        assert_eq!(missing, vec![(0, 0), (2, 0)]);
        session.installed(&missing, note_for(&missing, &chosen, None, &home, None));
        let shown = printed(&mut session);
        assert!(shown.contains("◆ Nothing was connected"), "{shown}");
        assert!(!shown.contains("◆ Connected"), "{shown}");
        assert!(shown.contains("Claude Code was not saved."), "{shown}");
        assert!(shown.contains("Grok Build was not saved."), "{shown}");

        write_grok_hooks(&home.home);
        let grok_only = evidence(&home, &state, &chosen, true, None);
        assert_eq!(grok_only, vec![(0, 0), (2, 2)]);
        let mut session = Session::goal_dialog([true, false, true, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        session.installed(&grok_only, note_for(&grok_only, &chosen, None, &home, None));
        let shown = printed(&mut session);
        assert!(shown.contains("◆ Connected Grok Build"), "{shown}");
        assert!(!shown.contains("Connected Claude Code"), "{shown}");
        assert!(shown.contains("Claude Code was not saved."), "{shown}");
        assert!(!shown.contains("Grok Build was not saved."), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn inline_connect_writes_hooks_with_setup_defaults_and_usage_off() {
        use crate::install::{
            Presence, grok, is_user_managed_for, managed_hooks, parse_user_hook, read,
        };
        let base = scratch("defaults");
        let home_dir = base.join("home");
        std::fs::create_dir_all(home_dir.join(".codex")).unwrap();
        let home = UserHome::new(Some(home_dir.clone())).unwrap();
        let mut options = install_options(&home, &base.join("state"), &[1, 2]).unwrap();
        user_install(true, &mut options, Mode::Apply).unwrap();
        let codex = read(&home_dir.join(".codex/hooks.json")).unwrap().unwrap();
        let codex = managed_hooks(&codex, |hook| is_user_managed_for(Vendor::Codex, hook));
        assert!(!codex.is_empty());
        let grok_file = read(&home_dir.join(".grok/hooks/langspan.json"))
            .unwrap()
            .unwrap();
        let grok_hooks = managed_hooks(&grok_file, grok::managed);
        assert!(!grok_hooks.is_empty());
        let parsed = (codex
            .iter()
            .map(|hook| parse_user_hook(Vendor::Codex, hook)))
        .chain(grok_hooks.iter().map(grok::registration));
        for registration in parsed {
            let registration = registration.expect("a LangSpan hook");
            assert!(!registration.usage, "usage stays off by default");
            assert!(registration.share_prompt, "matches the setup default");
            assert!(!registration.outline_reads);
            assert_eq!(registration.presence, Presence::default());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mixed_approval_keeps_grok_unconnected_when_only_claude_is_saved() {
        let base = scratch("claude-saved");
        let home = UserHome::new(Some(base.join("home"))).unwrap();
        let state = base.join("state");
        let chosen = [0usize, 2];
        write_claude_plugin(&home.home);
        assert!(!home.home.join(".grok/hooks/langspan.json").is_file());
        let mut session = Session::goal_dialog([true, false, true, false, false]);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let claude_saved = evidence(&home, &state, &chosen, true, None);
        session.installed(
            &claude_saved,
            note_for(&claude_saved, &chosen, None, &home, None),
        );
        let shown = printed(&mut session);
        assert!(shown.contains("◆ Connected Claude Code"), "{shown}");
        assert!(
            !shown.contains("Connected Claude Code and Grok Build"),
            "{shown}"
        );
        assert_eq!(claude_saved, vec![(0, 2), (2, 0)]);
        assert!(!shown.contains("Claude Code was not saved."), "{shown}");
        assert!(shown.contains("Grok Build was not saved."), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
