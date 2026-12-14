use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use crossterm::{
    cursor::{Hide, Show},
    execute,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::cli::setup::guide::{claude_plugin, connected};
use crate::cli::setup::{Mode, user_install};
use crate::install::Vendor;
use crate::install::user_install::detect::{self, UserHome};

use super::fixtures;
use super::model::App;
use super::onboarding::{self, Onboarding, Outcome, Phase};

struct Screen;

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut out = io::stdout();
        let _ = execute!(out, Show, LeaveAlternateScreen);
        let _ = out.flush();
    }
}

fn open_screen() -> Result<(Screen, Terminal<CrosstermBackend<io::Stdout>>), crate::Error> {
    enable_raw_mode()?;
    let screen = Screen;
    #[cfg(unix)]
    crate::cli::allow_partial_terminal_input()?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        Hide,
        Clear(ClearType::All)
    )?;
    Ok((screen, Terminal::new(CrosstermBackend::new(io::stdout()))?))
}

pub(crate) fn open(home: &UserHome, state: &Path) -> Result<u8, crate::Error> {
    let mut app = workspace();
    let mut card = (!agents_ready(home, state)).then(|| Onboarding::new(detected(home, state)));
    let (_screen, mut terminal) = open_screen()?;
    loop {
        let palette = app.palette;
        let setup = card.as_ref();
        terminal.draw(|frame| match setup {
            Some(card) => onboarding::render(frame, card, palette),
            None => super::shell::render(frame, &app),
        })?;
        let wait = Duration::from_millis(if app.motion.animate { 80 } else { 200 });
        let ready = match event::poll(wait) {
            Ok(ready) => ready,
            Err(_) => return Ok(0),
        };
        if !ready {
            advance(&mut app, &mut card);
            continue;
        }
        let event = match event::read() {
            Ok(event) => event,
            Err(_) => return Ok(0),
        };
        let Event::Key(key) = event else {
            continue;
        };
        if !pressed(key.kind) {
            continue;
        }
        if drive(&mut terminal, home, state, &mut app, &mut card, key)? {
            return Ok(0);
        }
    }
}

fn workspace() -> App {
    let mut app = App::from_env();
    app.fixtures = vec![fixtures::fixture("workspace", 0, 0, 0, Vec::new())];
    app.fixture = 0;
    app.summary = None;
    app
}

fn agents_ready(home: &UserHome, state: &Path) -> bool {
    let plugin = claude_plugin(home);
    Vendor::ALL
        .into_iter()
        .any(|host| connected(host, &detect::inspect(host, home, state), plugin))
}

fn detected(home: &UserHome, state: &Path) -> [bool; 5] {
    let seen = |vendor: Vendor| detect::inspect(vendor, home, state).present == Some(true);
    let grok = crate::install::grok::home(&home.home, home.env_path("GROK_HOME")).is_some();
    std::array::from_fn(|slot| match slot {
        0 => seen(Vendor::ClaudeCode),
        1 => seen(Vendor::Codex),
        2 => grok,
        3 => seen(Vendor::Antigravity),
        _ => seen(Vendor::Cursor),
    })
}

fn pressed(kind: KeyEventKind) -> bool {
    matches!(kind, KeyEventKind::Press | KeyEventKind::Repeat)
}

fn advance(app: &mut App, card: &mut Option<Onboarding>) {
    app.on_tick();
    if app.motion.animate
        && let Some(setup) = card
    {
        setup.on_tick();
    }
}

fn drive(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    home: &UserHome,
    state: &Path,
    app: &mut App,
    card: &mut Option<Onboarding>,
    key: KeyEvent,
) -> Result<bool, crate::Error> {
    if key.code == KeyCode::Char('q')
        || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
    {
        return Ok(true);
    }
    if card.is_none() {
        return Ok(app.handle_key(key.code));
    }
    let was_approve = card
        .as_ref()
        .is_some_and(|setup| setup.phase == Phase::Approve);
    let outcome = card.as_mut().map(|setup| setup.key(key.code));
    let connecting = card
        .as_ref()
        .is_some_and(|setup| setup.phase == Phase::Connecting);
    if was_approve
        && connecting
        && key.code == KeyCode::Enter
        && let Some(setup) = card.as_mut()
    {
        connect(terminal, home, state, setup)?;
    }
    if matches!(outcome, Some(Outcome::Skip | Outcome::Open)) {
        *card = None;
    }
    Ok(false)
}

fn connect(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    home: &UserHome,
    state: &Path,
    setup: &mut Onboarding,
) -> Result<(), crate::Error> {
    suspend()?;
    let installed = install_chosen(home, state, setup);
    resume(terminal)?;
    match installed {
        Ok(()) => mark_connected(setup),
        Err(_) => setup.phase = Phase::Approve,
    }
    Ok(())
}

fn suspend() -> Result<(), crate::Error> {
    disable_raw_mode()?;
    execute!(io::stdout(), Show, LeaveAlternateScreen)?;
    io::stdout().flush()?;
    Ok(())
}

fn resume(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<(), crate::Error> {
    enable_raw_mode()?;
    #[cfg(unix)]
    crate::cli::allow_partial_terminal_input()?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        Hide,
        Clear(ClearType::All)
    )?;
    terminal.clear()?;
    Ok(())
}

fn install_chosen(home: &UserHome, state: &Path, setup: &Onboarding) -> Result<(), crate::Error> {
    let hosts = host_list(setup);
    if hosts.is_empty() {
        return Ok(());
    }
    let mut options = BTreeMap::new();
    if home.explicit() {
        options.insert("--home".to_owned(), home.home.display().to_string());
    }
    options.insert("--state-dir".to_owned(), state.display().to_string());
    options.insert("--hosts".to_owned(), hosts);
    user_install(true, &mut options, Mode::Apply)?;
    Ok(())
}

fn host_list(setup: &Onboarding) -> String {
    let mut hosts = String::new();
    for (tool, on) in &setup.tools {
        if !*on {
            continue;
        }
        let Some(id) = host_name(*tool) else {
            continue;
        };
        if !hosts.is_empty() {
            hosts.push(',');
        }
        hosts.push_str(id);
    }
    hosts
}

fn host_name(tool: usize) -> Option<&'static str> {
    match tool {
        0 => Some(Vendor::ClaudeCode.name()),
        1 => Some(Vendor::Codex.name()),
        3 => Some(Vendor::Antigravity.name()),
        4 => Some(Vendor::Cursor.name()),
        _ => None,
    }
}

fn mark_connected(setup: &mut Onboarding) {
    let chosen: Vec<usize> = setup
        .tools
        .iter()
        .filter(|(_, on)| *on)
        .map(|(tool, _)| *tool)
        .collect();
    for tool in chosen {
        setup.confirm(tool);
        setup.confirm(tool);
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyCode;

    #[test]
    fn navigation_does_not_advance_the_tick() {
        let mut app = super::workspace();
        app.motion = crate::tui::Motion::live();
        let before = app.motion.tick;
        assert!(!app.handle_key(KeyCode::Down));
        assert!(!app.handle_key(KeyCode::Char('2')));
        assert_eq!(app.motion.tick, before);
        super::advance(&mut app, &mut None);
        assert_eq!(app.motion.tick, before.saturating_add(1));
    }
}
