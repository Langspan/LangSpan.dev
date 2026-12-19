use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use langspan_core::DashboardEvent;
use ratatui::text::Line;

pub(crate) use super::model::SetupUpdate as Progress;
use super::model::{App, SetupRunner, State};
use super::onboarding::{Onboarding, Outcome, Phase, TOOLS, joined};
use super::shell::{self, COMMANDS, Item, Tone, View};
use super::slash::{self, Open, Run, Slash};

struct Pending {
    result: mpsc::Receiver<Item>,
    started: Instant,
    cancel: Option<Arc<AtomicBool>>,
}

pub(crate) struct Session {
    pub(crate) app: App,
    card: Option<Onboarding>,
    detected: [bool; 5],
    choosing: bool,
    install: Option<SetupRunner>,
    output: Vec<String>,
    quitting: bool,
    armed: bool,
    pub(crate) input: String,
    help: bool,
    items: Vec<Item>,
    pending: Vec<Pending>,
    animate: bool,
    run: Option<Run>,
    opener: Option<Open>,
    pick: Option<Pick>,
    asked: Vec<String>,
    promised: Option<String>,
    noticed: Option<String>,
    log: Vec<Item>,
    waiting: slash::Waiting,
    columns: u16,
    pub(crate) rows: u16,
    status_offset: Option<usize>,
}

const LOGGED: usize = 200;

fn waits(workers: &[super::model::Worker], session: &str) -> bool {
    (workers.iter())
        .any(|w| w.session == session && w.state == State::Hold && w.live.pane.is_some())
}

pub(super) fn follow_up_id() -> String {
    static SENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sent = SENT.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    format!("tui-{pid}-{}-{sent}", crate::time::clock::now_ms())
}

fn completed(name: &str) -> String {
    match COMMANDS.iter().any(|(command, _)| *command == name) {
        true => format!("{name} "),
        false => name.to_owned(),
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Pick {
    Menu(usize),
    Agent(String),
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(runner) = self.install.take() {
            runner.join();
        }
    }
}

pub(crate) enum Effect {
    Quit,
    Stay,
    Install,
}

impl Session {
    pub(crate) fn open(
        live: Option<(langspan_core::StateSummary, Vec<super::model::Worker>)>,
        detected: [bool; 5],
    ) -> Self {
        let mut session = Self {
            app: App::workspace_live(live),
            card: None,
            detected,
            choosing: false,
            install: None,
            output: Vec::new(),
            quitting: false,
            armed: false,
            input: String::new(),
            help: false,
            items: Vec::new(),
            pending: Vec::new(),
            animate: std::env::var_os("LANGSPAN_NO_ANIMATION").is_none(),
            run: None,
            opener: None,
            pick: None,
            asked: Vec::new(),
            promised: None,
            noticed: None,
            log: Vec::new(),
            waiting: Vec::new(),
            columns: 80,
            rows: 24,
            status_offset: None,
        };
        session.observe();
        session
    }

    #[cfg(test)]
    pub(crate) fn goal_dialog(detected: [bool; 5]) -> Self {
        let mut session = Self::open(None, detected);
        session.input = "test goal".into();
        session.submit();
        session
    }

    pub(crate) fn with_app(app: App) -> Self {
        let mut session = Self::open(None, [false; 5]);
        session.app = app;
        session.observe();
        session
    }

    pub(crate) fn with_runner(mut self, run: Run) -> Self {
        self.run = Some(run);
        self
    }

    pub(crate) fn with_opener(mut self, open: Open) -> Self {
        self.opener = Some(open);
        self
    }

    pub(crate) fn begin_install(
        &mut self,
        work: impl FnOnce(mpsc::Sender<Progress>) + Send + 'static,
    ) {
        match SetupRunner::run(work) {
            Ok(runner) => self.install = Some(runner),
            Err(error) => self.install_failed(error.to_string()),
        }
    }

    fn poll_install(&mut self) {
        let Some(runner) = self.install.clone() else {
            return;
        };
        let (updates, disconnected) = runner.drain();
        let mut ended = false;
        for update in updates {
            ended = matches!(update, Progress::Finished(..) | Progress::Failed(_));
            match update {
                Progress::Output(lines) => self.output.extend(lines),
                Progress::Finished(steps, note) => {
                    self.app.refresh_hosts();
                    self.installed(&steps, note);
                }
                Progress::Failed(message) => {
                    let item = self.attempt(Item::new(Tone::Bad, "Could not connect"));
                    self.items.push(item.detail(message.clone()));
                    if let Some(card) = self.card.as_mut() {
                        card.apply(Progress::Failed(message));
                    }
                }
                update => {
                    if let Some(card) = self.card.as_mut() {
                        card.apply(update);
                    }
                }
            }
            if ended {
                break;
            }
        }
        if ended || disconnected {
            self.install = None;
            runner.join();
            if !ended {
                self.install_failed("Setup stopped before it finished.".to_owned());
            }
        }
    }

    pub(crate) fn with_home(
        mut self,
        home: &crate::install::user_install::detect::UserHome,
        state_dir: &std::path::Path,
    ) -> Self {
        self.app = std::mem::take(&mut self.app).with_home(home, state_dir);
        self
    }

    pub(crate) fn tick(&mut self) {
        self.poll_install();
        self.app.on_tick();
        self.items.append(&mut self.app.said);
        let mut done = Vec::new();
        self.pending.retain(|job| match job.result.try_recv() {
            Ok(item) => {
                done.push(item);
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
        });
        self.items.extend(done);
    }

    #[cfg(test)]
    pub(crate) fn settle(&mut self) {
        for job in std::mem::take(&mut self.pending) {
            if let Ok(item) = job.result.recv() {
                self.items.push(item);
            }
        }
        self.tick();
    }

    pub(crate) fn set_live(
        &mut self,
        live: Option<(langspan_core::StateSummary, Vec<super::model::Worker>)>,
    ) {
        let kept = match self.pick {
            Some(Pick::Menu(at)) => self.why_session(at),
            _ => None,
        };
        self.app.set_live(live);
        if let Some(session) = kept {
            self.pick = self.why_slot(&session).map(Pick::Menu);
        }
        self.observe();
    }

    pub(crate) fn set_checks_passed(&mut self, passed: u32) {
        self.app.checks_passed = passed;
    }

    fn why_session(&self, at: usize) -> Option<String> {
        let workers = &self.app.data().workers;
        let (name, _) = slash::choices(&self.input, workers).into_iter().nth(at)?;
        let label = name.strip_prefix("/why ")?;
        let at = shell::labels(workers).iter().position(|l| l == label)?;
        Some(workers[at].session.clone())
    }

    fn why_slot(&self, session: &str) -> Option<usize> {
        let workers = &self.app.data().workers;
        let at = workers.iter().position(|w| w.session == session)?;
        let name = format!("/why {}", shell::labels(workers).swap_remove(at));
        (slash::choices(&self.input, workers).iter()).position(|(shown, _)| *shown == name)
    }

    fn observe(&mut self) {
        let notice = self.app.data().notice.clone();
        if notice != self.noticed {
            if let Some((head, rest)) = notice.as_deref().and_then(|text| text.split_once(": ")) {
                self.items.push(Item::new(Tone::Warn, head).detail(rest));
            }
            self.noticed = notice;
        }
        let workers = &self.app.data().workers;
        let labels = shell::labels(workers);
        let mut free = !(self.promised.as_ref())
            .is_some_and(|session| waits(workers, session) && self.asked.contains(session));
        if free {
            self.promised = None;
        }
        let mut holding = Vec::new();
        for (worker, label) in workers.iter().zip(labels) {
            if worker.state != State::Hold {
                continue;
            }
            holding.push(worker.session.clone());
            let pane = worker.live.pane.is_some();
            let first = pane && free;
            if first {
                self.promised = Some(worker.session.clone());
            }
            if first || !self.asked.contains(&worker.session) {
                self.items.push(slash::needs_you(&label, pane, first));
            }
            free &= !pane;
        }
        holding.sort_by_key(|session| {
            (self.asked.iter())
                .position(|asked| asked == session)
                .unwrap_or(usize::MAX)
        });
        self.asked = holding;
    }

    pub(crate) fn feed(&mut self, events: &[DashboardEvent]) {
        let workers = &self.app.data().workers;
        for group in events.chunk_by(|a, b| a.kind == b.kind) {
            let mut stories = Vec::new();
            for event in group {
                self.log.extend(slash::event_item(event, workers));
                stories.extend(slash::story_item(event, workers, &mut self.waiting));
            }
            if let Some(batch) = slash::batch(group, workers, &stories) {
                self.items.push(batch);
            } else {
                self.items.extend(stories);
            }
        }
        let over = self.log.len().saturating_sub(LOGGED);
        self.log.drain(..over);
    }

    pub(crate) fn swarm_active(&self) -> bool {
        self.app.swarm_started || !self.app.data().workers.is_empty()
    }

    pub(crate) fn scrollback(&mut self, columns: u16) -> Vec<Line<'static>> {
        self.columns = columns;
        let palette = self.app.palette;
        std::mem::take(&mut self.items)
            .iter()
            .flat_map(|item| shell::item_lines(item, columns, palette))
            .collect()
    }

    pub(crate) fn live_lines(&self, columns: u16) -> Vec<Line<'static>> {
        let view = View {
            app: &self.app,
            input: &self.input,
            activity: self
                .foreground()
                .map(|at| (self.pending[at].started.elapsed(), self.animate)),
            help: self.help,
            armed: self.armed,
            setup: self.card.as_ref().map(|card| (card, self.choosing)),
            menu: match self.pick {
                Some(Pick::Menu(at)) => Some(at),
                _ => None,
            },
            agent: match &self.pick {
                Some(Pick::Agent(session)) => {
                    (self.app.data().workers.iter()).position(|worker| worker.session == *session)
                }
                _ => None,
            },
        };
        shell::live_lines(&view, columns)
    }

    pub(crate) fn visible_lines(&self, width: u16, height: u16) -> Vec<Line<'static>> {
        let mut lines = self.live_lines(width);
        let available = usize::from(height);
        if let Some(offset) = self.status_offset {
            let workers = &self.app.data().workers;
            let room = available.saturating_sub(lines.len());
            let start = offset.min(workers.len().saturating_sub(room));
            let names = shell::labels(workers);
            let column = names
                .iter()
                .map(|name| shell::width(name))
                .max()
                .unwrap_or(0)
                + 2;
            let rows = workers
                .iter()
                .zip(names)
                .skip(start)
                .take(room)
                .map(|(worker, name)| {
                    let (mark, state) = worker.state.mark();
                    let gap = " ".repeat(column - shell::width(&name));
                    let detail = match worker.display_file() {
                        "" => state,
                        file => file,
                    };
                    Line::from(shell::truncate_end(
                        &format!("{mark} {name}{gap}{detail}"),
                        usize::from(width),
                    ))
                });
            lines.splice(0..0, rows);
        }
        if lines.len() > available {
            let overflow = lines.len() - available;
            lines.drain(..overflow);
        }
        lines
    }

    #[cfg(test)]
    pub(crate) fn dialog_open(&self) -> bool {
        self.card.is_some()
    }

    pub(crate) fn chosen_tools(&self) -> Vec<usize> {
        self.card
            .as_ref()
            .map(Onboarding::chosen_ids)
            .unwrap_or_default()
    }

    fn foreground(&self) -> Option<usize> {
        self.pending.iter().rposition(|job| job.cancel.is_some())
    }

    pub(crate) fn key(&mut self, key: KeyEvent) -> Effect {
        if let Some(offset) = self.status_offset {
            let page = usize::from(self.rows)
                .saturating_sub(self.live_lines(self.columns).len())
                .max(1);
            let last = self.app.data().workers.len().saturating_sub(page);
            let offset = offset.min(last);
            let next = match key.code {
                KeyCode::Down => Some(offset.saturating_add(1)),
                KeyCode::PageDown => Some(offset.saturating_add(page)),
                KeyCode::Up => Some(offset.saturating_sub(1)),
                KeyCode::PageUp => Some(offset.saturating_sub(page)),
                _ => None,
            };
            self.status_offset = next.map(|n| n.min(last));
            if next.is_some() || key.code == KeyCode::Esc {
                return Effect::Stay;
            }
        }
        let quit_prompt = self.card.is_none()
            && self.install.is_none()
            && self.input.is_empty()
            && matches!(
                (key.code, key.modifiers),
                (KeyCode::Char('q'), KeyModifiers::NONE)
                    | (KeyCode::Char('d'), KeyModifiers::CONTROL)
            );
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        let armed = std::mem::take(&mut self.armed);
        if ctrl_c && !armed {
            self.armed = true;
            return Effect::Stay;
        }
        if quit_prompt || ctrl_c {
            return if self.quit() {
                Effect::Quit
            } else {
                Effect::Stay
            };
        }
        if self.install.is_some() {
            return Effect::Stay;
        }
        if self.card.is_some() {
            return self.setup_key(key.code);
        }
        if key.code == KeyCode::Esc
            && self.input.is_empty()
            && !self.help
            && self.pick.is_none()
            && let Some(at) = self.foreground()
        {
            let job = self.pending.remove(at);
            match job.result.try_recv() {
                Ok(item) => self.items.push(item),
                Err(mpsc::TryRecvError::Empty) => {
                    if let Some(cancel) = job.cancel {
                        cancel.store(true, Ordering::Release);
                    }
                    self.items.push(Item::new(Tone::Hint, "Interrupted"));
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            return Effect::Stay;
        }
        if matches!(key.code, KeyCode::Char(_)) && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Effect::Stay;
        }
        self.prompt_key(key.code);
        if self.quit_ready() {
            Effect::Quit
        } else {
            Effect::Stay
        }
    }

    fn setup_key(&mut self, code: KeyCode) -> Effect {
        if code == KeyCode::Char('/') {
            self.card = None;
            self.choosing = false;
            self.input.clear();
            self.prompt_key(code);
            return Effect::Stay;
        }
        let Some(card) = self.card.as_mut() else {
            return Effect::Stay;
        };
        let was_approve = card.phase == Phase::Approve;
        let mut code = code;
        if was_approve && code == KeyCode::Esc && self.choosing {
            self.choosing = false;
            card.selected = 1;
            return Effect::Stay;
        }
        if was_approve && self.choosing {
            if matches!(code, KeyCode::Char(c) if !matches!(c, ' ' | '1'..='5')) {
                return Effect::Stay;
            }
            if let KeyCode::Char(n @ '1'..='5') = code {
                let row = usize::from(n as u8 - b'1');
                if row >= card.tools.len() {
                    return Effect::Stay;
                }
                card.selected = row;
                code = KeyCode::Char(' ');
            }
        } else if was_approve && !card.tools.is_empty() {
            match code {
                KeyCode::Down => card.selected = (card.selected + 1).min(2),
                KeyCode::Up => card.selected = card.selected.saturating_sub(1),
                KeyCode::Char(n @ '1'..='3') => card.selected = usize::from(n as u8 - b'1'),
                KeyCode::Enter if card.selected == 1 => {
                    card.selected = 0;
                    self.choosing = true;
                    return Effect::Stay;
                }
                KeyCode::Enter => {
                    for (row, (_, on)) in card.tools.iter_mut().enumerate() {
                        *on = card.selected == 0 || row == 0;
                    }
                }
                _ => {}
            }
            if !matches!(code, KeyCode::Enter | KeyCode::Esc) {
                return Effect::Stay;
            }
        }
        let outcome = card.key(code);
        if matches!(outcome, Outcome::Skip | Outcome::Open) {
            self.card = None;
            self.choosing = false;
            return Effect::Stay;
        }
        if was_approve && card.phase == Phase::Connecting {
            return Effect::Install;
        }
        Effect::Stay
    }

    fn prompt_key(&mut self, code: KeyCode) {
        let menu = slash::choices(&self.input, &self.app.data().workers);
        let workers = &self.app.data().workers;
        let last = |n: usize| n.saturating_sub(1);
        let agent = |at: usize| workers.get(at).map(|w| Pick::Agent(w.session.clone()));
        let slot = |session: &str| workers.iter().position(|w| w.session == session);
        let waiting = (self.promised.iter().chain(&self.asked))
            .find(|session| waits(workers, session))
            .map(|session| Pick::Agent(session.clone()));
        self.pick = match (code, self.pick.take()) {
            (KeyCode::Down, Some(Pick::Menu(at))) => Some(Pick::Menu((at + 1) % menu.len().max(1))),
            (KeyCode::Down, None) if !menu.is_empty() => {
                let next = if self.input.contains(' ') { 0 } else { 1 };
                Some(Pick::Menu(next.min(last(menu.len()))))
            }
            (KeyCode::Up, Some(Pick::Menu(at))) => {
                Some(Pick::Menu(at.checked_sub(1).unwrap_or(last(menu.len()))))
            }
            (KeyCode::Up, None) if !menu.is_empty() => Some(Pick::Menu(last(menu.len()))),
            (KeyCode::Up, None) if self.input.is_empty() => waiting.or_else(|| agent(0)),
            (KeyCode::Right, Some(Pick::Agent(session))) => {
                slot(&session).and_then(|at| agent((at + 1).min(last(workers.len()))))
            }
            (KeyCode::Left, Some(Pick::Agent(session))) => {
                slot(&session).and_then(|at| agent(at.saturating_sub(1)))
            }
            (KeyCode::Up, pick @ Some(Pick::Agent(_))) => pick,
            (KeyCode::Enter, None)
                if !self.input.contains(' ')
                    && menu.first().is_some_and(|(name, _)| *name != self.input) =>
            {
                Some(Pick::Menu(0))
            }
            (KeyCode::Tab | KeyCode::Enter, pick) => pick,
            _ => None,
        };
        match code {
            KeyCode::Char('?') if self.input.is_empty() => self.help = !self.help,
            KeyCode::Char(typed) => {
                self.help = false;
                self.input.push(typed);
            }
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Esc => {
                self.input.clear();
                self.help = false;
            }
            KeyCode::Tab => {
                let at = match self.pick.take() {
                    Some(Pick::Menu(at)) => at,
                    _ => 0,
                };
                if let Some((name, _)) = menu.get(at) {
                    self.input = completed(name);
                }
            }
            KeyCode::Enter => match self.pick.take() {
                Some(Pick::Agent(session)) => self.inspect(&session),
                Some(Pick::Menu(at)) => match menu.get(at) {
                    Some((name, _)) if matches!(name.as_str(), "/why" | "/swarm") => {
                        self.input = completed(name);
                    }
                    Some((name, _)) => {
                        self.input = name.clone();
                        self.submit();
                    }
                    None => self.submit(),
                },
                None => self.submit(),
            },
            _ => {}
        }
    }

    fn inspect(&mut self, session: &str) {
        let workers = &self.app.data().workers;
        let Some(at) = workers.iter().position(|w| w.session == session) else {
            return;
        };
        let worker = &workers[at];
        let (pane, hold) = (worker.live.pane.clone(), worker.state == State::Hold);
        let label = shell::labels(workers).swap_remove(at);
        match (pane, self.opener.clone()) {
            (Some((swarm, pane)), Some(open)) if hold => {
                self.items
                    .push(Item::new(Tone::Echo, format!("Open {label}")));
                self.background(None, move || open(&swarm, &pane));
            }
            _ => {
                self.items
                    .push(Item::new(Tone::Echo, format!("/why {label}")));
                (self.items).push(slash::why(at, workers, self.columns));
            }
        }
    }

    fn submit(&mut self) {
        let input = std::mem::take(&mut self.input);
        self.help = false;
        match input.trim() {
            "/status" if !self.app.data().workers.is_empty() => {
                self.status_offset = Some(0);
                return;
            }
            "/why"
                if self
                    .app
                    .data()
                    .workers
                    .iter()
                    .filter(|w| w.state == State::Waiting)
                    .count()
                    > 1 =>
            {
                let workers = &self.app.data().workers;
                let mut all_file_waits = true;
                for (at, worker) in workers.iter().enumerate() {
                    if worker.state == State::Waiting {
                        let mut answer = slash::why(at, workers, self.columns);
                        all_file_waits &= worker.wait.is_some();
                        answer.head = shell::truncate_end(
                            &answer.head,
                            usize::from(self.columns.saturating_sub(2)),
                        );
                        answer.details.clear();
                        self.items.push(answer);
                    }
                }
                if all_file_waits && let Some(last) = self.items.last_mut() {
                    last.details
                        .push("Each resumes when that edit finishes.".into());
                }
                return;
            }
            "/quit" | "/exit" => {
                self.quit();
                return;
            }
            "/help" => {
                self.help = true;
                return;
            }
            "/log" => {
                self.items.push(Item::new(Tone::Echo, "/log"));
                self.items.extend(self.log.iter().cloned());
                return;
            }
            _ => {}
        }
        let workers = &self.app.data().workers;
        let goal = input.trim();
        if !goal.is_empty() && !goal.starts_with('/') {
            if let Some((workspace, lead)) = self.app.swarm_destination() {
                self.items.push(Item::new(Tone::Echo, goal));
                let request = langspan_core::Request::new(
                    follow_up_id(),
                    langspan_core::Command::SendMessage {
                        workspace_id: workspace,
                        from: None,
                        to: Some(lead),
                        text: goal.into(),
                        paths: Vec::new(),
                        to_paths: Vec::new(),
                        to_symbol: None,
                        remote: false,
                        sender_source: None,
                        now: false,
                    },
                );
                match serde_json::to_string(&request) {
                    Ok(json) => self.spawn(vec!["request".into(), json]),
                    Err(error) => self.items.push(Item::new(Tone::Bad, error.to_string())),
                }
            } else {
                self.input = input;
                if self.app.launch_pending() {
                    self.items
                        .push(Item::new(Tone::Hint, "A swarm is already starting"));
                    return;
                }
                let card = Onboarding::new(std::array::from_fn(|tool| {
                    let seen = self.detected.get(tool) == Some(&true)
                        || self.app.connected.get(tool) == Some(&true);
                    seen && super::model::tool_can_launch(tool)
                }));
                if card.tools.is_empty() {
                    self.items.push(Item::new(Tone::Hint, "No AI coding tools found").detail(
                        "Install Claude Code, Codex, Grok Build, or Antigravity, then open LangSpan again."));
                    return;
                }
                self.card = Some(card);
                self.choosing = false;
            }
            return;
        }
        let Some(slash) = slash::parse(&input, workers, self.columns) else {
            return;
        };
        if input.trim().starts_with('/') {
            self.items.push(Item::new(Tone::Echo, input.trim()));
        }
        match slash {
            Slash::Say(item) => self.items.push(item),
            Slash::Swarm(goal) => {
                self.app.start_swarm(&goal);
                self.items.append(&mut self.app.said);
            }
            Slash::Run(args) => self.spawn(args),
        }
    }

    fn spawn(&mut self, args: Vec<String>) {
        let Some(run) = self.run.clone() else {
            self.items
                .push(Item::new(Tone::Bad, "Commands are not available here"));
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.background(Some(Arc::clone(&cancel)), move || run(&args, &cancel));
    }

    fn background(
        &mut self,
        cancel: Option<Arc<AtomicBool>>,
        work: impl FnOnce() -> Item + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("langspan-tui-command".into())
            .spawn(move || {
                let _ = tx.send(work());
            });
        match started {
            Ok(_) => self.pending.push(Pending {
                result: rx,
                started: Instant::now(),
                cancel,
            }),
            Err(error) => self.items.push(Item::new(Tone::Bad, error.to_string())),
        }
    }

    pub(crate) fn quit(&mut self) -> bool {
        self.quitting = true;
        self.install.is_none()
    }

    pub(crate) fn quit_ready(&self) -> bool {
        self.quitting && self.install.is_none()
    }

    pub(crate) fn installed(&mut self, steps: &[(usize, u8)], note: Option<String>) {
        let Some(mut card) = self.card.take() else {
            return;
        };
        card.finish(steps, note);
        self.choosing = false;
        let ready: Vec<&str> = steps
            .iter()
            .filter(|(_, step)| *step > 0)
            .filter_map(|(tool, _)| TOOLS.get(*tool).map(|t| t.0))
            .collect();
        let mut item = self.attempt(match ready.is_empty() {
            true => Item::new(Tone::Bad, "Nothing was connected"),
            false => Item::new(Tone::Good, format!("Connected {}", joined(ready))),
        });
        let selected = card.chosen_ids();
        if let Some(fault) = card.fault {
            item = item.detail(fault);
        }
        self.items.push(item);
        if !self.quitting && selected.iter().all(|tool| steps.contains(&(*tool, 2))) {
            let goal = std::mem::take(&mut self.input);
            self.app.start_selected(&goal, selected);
            self.items.append(&mut self.app.said);
        }
    }

    fn attempt(&mut self, item: Item) -> Item {
        std::mem::take(&mut self.output)
            .into_iter()
            .fold(item, Item::detail)
    }

    pub(crate) fn install_failed(&mut self, message: String) {
        let item = self.attempt(Item::new(Tone::Bad, "Could not connect"));
        self.items.push(item.detail(message.clone()));
        if let Some(card) = self.card.as_mut() {
            card.fail(message);
        }
    }
}
