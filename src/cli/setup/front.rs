use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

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

use crate::install::Vendor;
use crate::install::user_install::detect::{self, UserHome};
use crate::tui::Worker;
use crate::tui::launch::{Effect, Progress, Session};
use crate::tui::live::{Freshness, snapshot};

use super::{Mode, user_install};

const STALE_AFTER: Duration = Duration::from_secs(2);

struct Screen;

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut out = io::stdout();
        let _ = execute!(out, Show, LeaveAlternateScreen);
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
    let initial = first_workspace(state);
    let mut freshness = Freshness::new(initial.is_some(), Instant::now(), STALE_AFTER);
    let mut session = Session::open(initial, detected(home, state), agents_ready(home, state));
    let (_screen, mut terminal) = open_screen()?;
    let interval = Duration::from_millis(if session.app.motion.animate { 80 } else { 200 });
    let mut next_refresh = Instant::now() + interval;
    loop {
        #[cfg(unix)]
        if signals.requested() || crate::cli::terminal::terminal_closed()? {
            return Ok(0);
        }
        let area = terminal.draw(|frame| session.render(frame))?.area;
        let polled = match event::poll(next_refresh.saturating_duration_since(Instant::now())) {
            Ok(ready) => ready,
            Err(_) => return Ok(0),
        };
        if Instant::now() >= next_refresh {
            session.tick();
            if session.quit_ready() {
                return Ok(0);
            }
            match read_workspace(state, Duration::from_millis(200)) {
                Some(live) => {
                    freshness.record(true, Instant::now());
                    session.app.set_live(Some(live));
                }
                None if !freshness.record(false, Instant::now()) => {
                    session.app.set_live(None);
                }
                None => {}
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
        let (width, height) = crate::tui::shell::MIN_SIZE;
        if area.width < width || area.height < height {
            let quit = key.code == KeyCode::Char('q')
                || (key.code == KeyCode::Char('c')
                    && key.modifiers.contains(KeyModifiers::CONTROL));
            if quit && session.quit() {
                return Ok(0);
            }
            continue;
        }
        if drive(home, state, &mut session, key) {
            return Ok(0);
        }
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
    let (result, _output) = super::say::captured(|| apply_install(home, state, chosen, progress));
    let _ = progress.send(match result {
        Ok(report) => Progress::Finished(report.steps, report.note),
        Err(error) => Progress::Failed(error.to_string()),
    });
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

fn first_workspace(state: &Path) -> Option<(langspan_core::StateSummary, Vec<Worker>)> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Some(live) = read_workspace(state, Duration::from_millis(400)) {
            return Some(live);
        }
        if cfg!(unix) && !state.join("daemon.sock").exists() {
            return None;
        }
        let next = Instant::now() + Duration::from_millis(50);
        if next >= deadline {
            return None;
        }
        crate::process::bounded::wait_for_deadline(next);
    }
    None
}

fn read_workspace(
    state: &Path,
    budget: Duration,
) -> Option<(langspan_core::StateSummary, Vec<Worker>)> {
    if cfg!(unix) && !state.join("daemon.sock").exists() {
        return None;
    }
    let dir = std::env::current_dir().ok()?;
    let now = crate::store::wall_now_ms();
    let from_ms = crate::time::midnight_now_ms(now);
    let root = crate::person::status_line::resolved_root(&dir.to_string_lossy());
    let deadline = Instant::now() + budget;
    let summary_request = crate::protocol::Request::new(
        "read",
        langspan_core::Command::StateSummary {
            root: Some(root.clone()),
            from_ms,
        },
    );
    let response = crate::ipc::client::call_until(state, &summary_request, deadline).ok()?;
    let langspan_core::Outcome::StateSummary { summary, .. } = response.outcome else {
        return None;
    };
    let dashboard_request =
        crate::protocol::Request::new("read", langspan_core::Command::Dashboard);
    let reply = crate::ipc::client::call_until(state, &dashboard_request, deadline).ok()?;
    match reply.outcome {
        langspan_core::Outcome::Dashboard { dashboard } => {
            Some(snapshot(&root, summary, &dashboard))
        }
        _ => None,
    }
}

fn claude_plugin(home: &UserHome) -> bool {
    crate::install::read(&home.files(Vendor::ClaudeCode).hooks)
        .ok()
        .flatten()
        .and_then(|settings| {
            settings
                .pointer("/enabledPlugins/langspan@langspan")
                .and_then(serde_json::Value::as_bool)
        })
        == Some(true)
}

fn connected(host: Vendor, report: &detect::HostReport, claude_plugin: bool) -> bool {
    host == Vendor::ClaudeCode && claude_plugin
        || report.user_install == detect::UserInstall::Current
}

fn agents_ready(home: &UserHome, state: &Path) -> bool {
    let plugin = claude_plugin(home);
    Vendor::ALL
        .into_iter()
        .any(|host| connected(host, &detect::inspect(host, home, state), plugin))
        || grok_connected(home)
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
        4 => Some("Cursor"),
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
    use ratatui::{Terminal, backend::TestBackend};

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
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| session.render(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..24)
            .map(|y| {
                let row: String = (0..80).map(|x| buffer[(x, y)].symbol()).collect();
                row.trim_end().to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn status(name: &str, connected: bool, ready: bool) -> String {
        format!(
            "{name:<15}{} Connected  {} Ready",
            if connected { "✓" } else { "○" },
            if ready { "✓" } else { "○" }
        )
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
        let mut session = Session::open(None, [false, true, false, false, false], false);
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
        assert!(shown.contains("Starting background sync"), "{shown}");
        assert!(shown.contains(&status("Codex", true, false)), "{shown}");
        gate.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !card(&session).contains("Setup complete") && Instant::now() < deadline {
            session.tick();
        }
        let shown = card(&session);
        assert!(shown.contains(&status("Codex", true, true)), "{shown}");
        assert!(shown.contains("✓ 1 tool connected"), "{shown}");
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
        let mut session = Session::open(None, [false, true, false, false, false], false);
        let gate = gated_install(&mut session);
        let shown = card(&session);
        assert!(!shown.contains("Esc skip setup"), "{shown}");
        assert!(matches!(session.key(press(KeyCode::Esc)), Effect::Stay));
        session.tick();
        let shown = card(&session);
        assert!(shown.contains("Starting background sync"), "{shown}");
        gate.send(()).unwrap();
        let shown = tick_until(&mut session, "Setup complete");
        assert!(shown.contains(&status("Codex", true, true)), "{shown}");
    }

    #[test]
    fn quit_during_connect_waits_for_the_install_to_finish() {
        for quit in [
            press(KeyCode::Char('q')),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut session = Session::open(None, [false, true, false, false, false], false);
            let gate = gated_install(&mut session);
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
        let mut session = Session::open(None, [false, true, false, false, false], false);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        session.begin_install(|progress| {
            let _ = progress.send(Progress::Saved(vec![1]));
            let _ = progress.send(Progress::Failed("Background sync did not start.".into()));
        });
        let shown = tick_until(&mut session, "Background sync did not start.");
        assert!(shown.contains("Found your AI tools"), "{shown}");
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
        assert!(!shown.contains("Setup complete"), "{shown}");
        assert!(matches!(session.key(press_enter()), Effect::Stay));
        let shown = card(&session);
        assert!(shown.contains("Starting background sync"), "{shown}");
        gate.send(()).unwrap();
        let shown = tick_until(&mut session, "Background sync stopped.");
        assert!(shown.contains("Background sync stopped."), "{shown}");
    }

    #[test]
    fn closing_the_session_waits_for_the_install_worker() {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut session = Session::open(None, [false, true, false, false, false], false);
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
        let mut session = Session::open(None, [false, false, true, false, false], false);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let missing = evidence(&home, &state, &[2], true, None);
        assert_eq!(missing, vec![(2, 0)]);
        session.installed(&missing, note_for(&missing, &[2], None, &home, None));
        let shown = card(&session);
        assert!(
            shown.contains(&status("Grok Build", false, false)),
            "{shown}"
        );
        assert!(!shown.contains("✓ Connected"), "{shown}");
        assert!(shown.contains("Grok Build was not saved."), "{shown}");

        write_grok_hooks(&home.home);
        let saved = evidence(&home, &state, &[2], false, None);
        assert_eq!(saved, vec![(2, 1)]);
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
        let shown = card(&session);
        assert!(
            shown.contains(&status("Grok Build", true, false)),
            "{shown}"
        );
        assert!(
            !shown.contains(&status("Grok Build", true, true)),
            "{shown}"
        );
        assert!(!shown.contains("✓ 1 tool connected"), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mixed_approval_marks_only_hosts_whose_install_was_saved() {
        let base = scratch("mixed");
        let home = UserHome::new(Some(base.join("home"))).unwrap();
        let state = base.join("state");
        let chosen = [0usize, 2];
        let mut session = Session::open(None, [true, false, true, false, false], false);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let missing = evidence(&home, &state, &chosen, true, None);
        assert_eq!(missing, vec![(0, 0), (2, 0)]);
        session.installed(&missing, note_for(&missing, &chosen, None, &home, None));
        let shown = card(&session);
        assert!(
            shown.contains(&status("Claude Code", false, false)),
            "{shown}"
        );
        assert!(
            shown.contains(&status("Grok Build", false, false)),
            "{shown}"
        );
        assert!(!shown.contains("✓ Connected"), "{shown}");
        assert!(shown.contains("Claude Code was not saved."), "{shown}");
        assert!(shown.contains("Grok Build was not saved."), "{shown}");

        write_grok_hooks(&home.home);
        let grok_only = evidence(&home, &state, &chosen, true, None);
        assert_eq!(grok_only, vec![(0, 0), (2, 2)]);
        session.installed(&grok_only, note_for(&grok_only, &chosen, None, &home, None));
        let shown = card(&session);
        assert!(
            shown.contains(&status("Claude Code", false, false)),
            "{shown}"
        );
        assert!(shown.contains(&status("Grok Build", true, true)), "{shown}");
        assert!(!shown.contains("✓ 2 tools connected"), "{shown}");
        assert!(shown.contains("Claude Code was not saved."), "{shown}");
        assert!(!shown.contains("Grok Build was not saved."), "{shown}");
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
        let mut session = Session::open(None, [true, false, true, false, false], false);
        assert!(matches!(session.key(press_enter()), Effect::Install));
        let claude_saved = evidence(&home, &state, &chosen, true, None);
        session.installed(
            &claude_saved,
            note_for(&claude_saved, &chosen, None, &home, None),
        );
        let shown = card(&session);
        assert!(
            shown.contains(&status("Claude Code", true, true)),
            "{shown}"
        );
        assert!(
            shown.contains(&status("Grok Build", false, false)),
            "{shown}"
        );
        assert_eq!(claude_saved, vec![(0, 2), (2, 0)]);
        assert!(!shown.contains("Claude Code was not saved."), "{shown}");
        assert!(shown.contains("Grok Build was not saved."), "{shown}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
