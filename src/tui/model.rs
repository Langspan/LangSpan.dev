use std::{
    collections::VecDeque,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use crossterm::event::KeyCode;
use langspan_core::StateSummary;
use ratatui::style::Color;

use super::{
    fixtures,
    motion::{Motion, Palette},
    new_swarm, onboarding,
};
use crate::{
    hosts::port::Config,
    install::{
        self, Presence, UserRegistration, Vendor, grok,
        user_install::{
            self, McpServer,
            detect::{self, UserHome, UserInstall},
        },
    },
    ipc::{autostart, client},
    swarm::{self, StartRequest},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bucket {
    Active,
    Waiting,
    NeedsYou,
    Settled,
    Snoozed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Moving,
    Waiting,
    Soaking,
    Hold,
    Failed,
    Settled,
    Stalled,
}

impl State {
    pub fn mark(self) -> (char, &'static str, Option<Color>) {
        match self {
            Self::Moving => ('●', "moving", Some(Color::Green)),
            Self::Waiting => ('◐', "waiting", Some(Color::Yellow)),
            Self::Soaking => ('◷', "soaking", Some(Color::Yellow)),
            Self::Hold => ('!', "needs your OK", Some(Color::Magenta)),
            Self::Failed => ('✗', "failed", Some(Color::Red)),
            Self::Settled => ('✓', "settled", None),
            Self::Stalled => ('■', "stalled", Some(Color::Red)),
        }
    }

    pub fn bucket(self) -> Bucket {
        match self {
            Self::Moving => Bucket::Active,
            Self::Waiting => Bucket::Waiting,
            Self::Settled => Bucket::Settled,
            Self::Soaking => Bucket::Snoozed,
            Self::Hold | Self::Failed | Self::Stalled => Bucket::NeedsYou,
        }
    }

    pub fn hidden(self) -> bool {
        matches!(self, Self::Soaking | Self::Settled)
    }
}

pub const STAGES: [&str; 5] = ["Claimed", "Coding", "Review", "CI", "Queue"];
pub const LAYOUTS: [&str; 2] = ["Progress", "Map"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Relation {
    SameFile,
    Uses(&'static str),
}

impl Relation {
    pub fn label(self) -> String {
        match self {
            Self::SameFile => "same file".into(),
            Self::Uses(symbol) => format!("uses {symbol}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Wait {
    pub owner: usize,
    pub relation: Relation,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Proof {
    pub command: &'static str,
    pub passed: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Worker {
    pub name: &'static str,
    pub harness: usize,
    pub branch: String,
    pub worktree: String,
    pub stage: usize,
    pub state: State,
    pub minutes_in_stage: usize,
    pub tokens_per_min: usize,
    pub file: &'static str,
    pub symbol: Option<&'static str>,
    pub wait: Option<Wait>,
    pub switching_owner: bool,
    pub door: &'static str,
    pub blast_radius: &'static str,
    pub files_touched: usize,
    pub proofs: Vec<Proof>,
    pub error: Option<String>,
    pub pr: Option<u32>,
    pub pr_title: Option<String>,
}

impl Worker {
    pub fn priority(&self) -> u8 {
        match self.state {
            State::Hold => 0,
            State::Stalled => 1,
            State::Failed => 2,
            State::Waiting => 3,
            _ => 4,
        }
    }

    pub fn safety(&self) -> &'static str {
        if self.door == "ONE-WAY" {
            "Safety check · Needs your OK (sensitive change)"
        } else {
            "Safety check · Low risk (auto-ships when checks pass)"
        }
    }

    pub fn explanation(&self) -> String {
        match self.state {
            State::Hold => format!("Needs your OK · Sensitive change ({})", self.blast_radius),
            State::Stalled => format!("Stuck {}m · still using tokens", self.minutes_in_stage),
            State::Failed => format!(
                "Checks failed · {}",
                self.error
                    .as_deref()
                    .unwrap_or("test failed")
                    .split(" in ")
                    .next()
                    .unwrap_or("test failed")
            ),
            State::Waiting if self.switching_owner => "Switching task owner".into(),
            _ => self.state.mark().1.into(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Fixture {
    pub past_collisions: usize,
    pub history: [u64; 24],
    pub detected: [bool; 5],
    pub landed_earlier: usize,
    pub broken_builds: usize,
    pub name: &'static str,
    pub workers: Vec<Worker>,
    pub cap_percent: u8,
    pub tokens_per_min: usize,
    pub summary: StateSummary,
}

impl Fixture {
    pub fn conflicts(&self) -> usize {
        self.workers.iter().filter(|w| w.wait.is_some()).count()
    }

    pub fn collisions_avoided(&self) -> usize {
        self.past_collisions + self.conflicts()
    }

    pub fn map_order(&self) -> Vec<usize> {
        let mut contested = Vec::new();
        let mut independent = Vec::new();
        for (id, worker) in self.workers.iter().enumerate() {
            if worker.state.hidden() || worker.wait.is_some() {
                continue;
            }
            let mut children: Vec<usize> = self
                .workers
                .iter()
                .enumerate()
                .filter_map(|(i, w)| w.wait.is_some_and(|edge| edge.owner == id).then_some(i))
                .collect();
            children.sort_by_key(|i| {
                self.workers
                    .get(*i)
                    .and_then(|w| w.wait)
                    .is_some_and(|edge| matches!(edge.relation, Relation::Uses(_)))
            });
            if !children.is_empty() {
                contested.push(id);
                contested.extend(children);
            } else {
                independent.push(id);
            }
        }
        contested.extend(independent);
        contested
    }

    pub fn summary(&self) -> StateSummary {
        self.summary.clone()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct HostStatus {
    pub(crate) detected: [bool; 5],
    pub(crate) connected: [bool; 5],
}

impl HostStatus {
    pub(crate) fn any_connected(&self) -> bool {
        self.connected.iter().any(|&on| on)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SwarmLaunch {
    pub(crate) goal: String,
    pub(crate) counts: Vec<(usize, u8)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ConnectStep {
    Install(usize),
    Ready(usize),
}

type CoordinatorHook = Arc<dyn Fn(&UserHome, &Path) -> Result<(), crate::Error> + Send + Sync>;
type LaunchHook = Arc<dyn Fn(&SwarmLaunch) -> Result<(), crate::Error> + Send + Sync>;

#[derive(Clone, Default)]
pub(crate) struct HostOps {
    home: Option<(UserHome, PathBuf)>,
    coordinator: Option<CoordinatorHook>,
    launcher: Option<LaunchHook>,
}

impl fmt::Debug for HostOps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostOps")
            .field("has_home", &self.home.is_some())
            .field("has_coordinator", &self.coordinator.is_some())
            .field("has_launcher", &self.launcher.is_some())
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct App {
    pub fixtures: Vec<Fixture>,
    pub layout: usize,
    pub fixture: usize,
    pub selection: usize,
    pub expanded: bool,
    pub show_hidden: bool,
    pub help: bool,
    pub preview: bool,
    pub detail_scroll: u16,
    pub motion: Motion,
    pub palette: Palette,
    pub summary: Option<StateSummary>,
    pub(crate) onboarding: Option<onboarding::Onboarding>,
    pub(crate) new_swarm: Option<new_swarm::NewSwarm>,
    pub(crate) connected: [bool; 5],
    pub(crate) onboarding_error: Option<String>,
    pub(crate) launched: Option<SwarmLaunch>,
    pub(crate) launch_error: Option<String>,
    pub(crate) connect_queue: VecDeque<ConnectStep>,
    pub(crate) coordinator_ready: bool,
    pub(crate) host_ops: HostOps,
}

impl Default for App {
    fn default() -> Self {
        Self {
            fixtures: fixtures::all(),
            layout: 0,
            fixture: 2,
            selection: 0,
            expanded: false,
            show_hidden: false,
            help: false,
            preview: false,
            detail_scroll: 0,
            motion: Motion::frozen(),
            palette: Palette::color(),
            summary: None,
            onboarding: None,
            new_swarm: None,
            connected: [true; 5],
            onboarding_error: None,
            launched: None,
            launch_error: None,
            connect_queue: VecDeque::new(),
            coordinator_ready: false,
            host_ops: HostOps::default(),
        }
    }
}

impl App {
    pub fn from_env() -> Self {
        let no_animation = std::env::var("LANGSPAN_NO_ANIMATION").ok();
        let no_color = std::env::var("NO_COLOR").ok();
        match UserHome::new(None) {
            Ok(home) => {
                let raw = home.state_dir(None);
                let state_dir = std::path::absolute(&raw).unwrap_or(raw);
                Self::for_home(
                    home,
                    state_dir,
                    no_animation.as_deref(),
                    no_color.as_deref(),
                )
            }
            Err(_) => {
                let mut app = Self::with_env(no_animation.as_deref(), no_color.as_deref());
                app.connected = [false; 5];
                app.onboarding = Some(onboarding::Onboarding::new([false; 5]));
                app
            }
        }
    }

    pub fn with_env(no_animation: Option<&str>, no_color: Option<&str>) -> Self {
        Self {
            motion: Motion::from_env_values(no_animation, no_color),
            palette: Palette::from_env_value(no_color),
            ..Self::default()
        }
    }

    pub(crate) fn for_home(
        home: UserHome,
        state_dir: PathBuf,
        no_animation: Option<&str>,
        no_color: Option<&str>,
    ) -> Self {
        let status = detect_hosts(&home, &state_dir);
        let onboarding =
            (!status.any_connected()).then(|| onboarding::Onboarding::new(status.detected));
        Self {
            motion: Motion::from_env_values(no_animation, no_color),
            palette: Palette::from_env_value(no_color),
            onboarding,
            connected: status.connected,
            host_ops: HostOps {
                home: Some((home, state_dir)),
                ..HostOps::default()
            },
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn with_coordinator_hook(
        mut self,
        hook: impl Fn(&UserHome, &Path) -> Result<(), crate::Error> + Send + Sync + 'static,
    ) -> Self {
        self.host_ops.coordinator = Some(Arc::new(hook));
        self
    }

    #[cfg(test)]
    pub(crate) fn with_launcher(
        mut self,
        hook: impl Fn(&SwarmLaunch) -> Result<(), crate::Error> + Send + Sync + 'static,
    ) -> Self {
        self.host_ops.launcher = Some(Arc::new(hook));
        self
    }

    pub fn with_summary(mut self, summary: StateSummary) -> Self {
        self.summary = Some(summary);
        self
    }

    pub fn data(&self) -> &Fixture {
        static EMPTY: LazyLock<Fixture> =
            LazyLock::new(|| fixtures::fixture("empty", 0, 0, 0, Vec::new()));
        self.fixtures
            .get(self.fixture)
            .or_else(|| self.fixtures.first())
            .unwrap_or(&EMPTY)
    }

    pub fn summary(&self) -> StateSummary {
        self.summary
            .clone()
            .unwrap_or_else(|| self.data().summary.clone())
    }

    pub fn visible(&self) -> Vec<usize> {
        if self.layout == 1 {
            return self.data().map_order();
        }
        let workers = &self.data().workers;
        let mut ids: Vec<usize> = workers
            .iter()
            .enumerate()
            .filter_map(|(i, w)| (self.show_hidden || !w.state.hidden()).then_some(i))
            .collect();
        ids.sort_by_key(|i| workers.get(*i).map_or(usize::MAX, |w| w.stage));
        ids
    }

    pub fn on_tick(&mut self) {
        self.motion.on_tick();
        if let Some(setup) = self.onboarding.as_mut() {
            setup.on_tick();
        }
        self.step_onboarding();
    }

    fn start_onboarding_connect(&mut self) {
        self.onboarding_error = None;
        self.coordinator_ready = false;
        self.connect_queue.clear();
        let chosen: Vec<usize> = self
            .onboarding
            .as_ref()
            .map(|setup| {
                setup
                    .tools
                    .iter()
                    .filter(|(_, on)| *on)
                    .map(|(tool, _)| *tool)
                    .collect()
            })
            .unwrap_or_default();
        for &tool in &chosen {
            self.connect_queue.push_back(ConnectStep::Install(tool));
        }
        for &tool in &chosen {
            self.connect_queue.push_back(ConnectStep::Ready(tool));
        }
    }

    fn step_onboarding(&mut self) {
        if self
            .onboarding
            .as_ref()
            .is_none_or(|setup| setup.phase != onboarding::Phase::Connecting)
        {
            return;
        }
        let Some(step) = self.connect_queue.pop_front() else {
            return;
        };
        let result = match step {
            ConnectStep::Install(tool) => self.run_install_tool(tool),
            ConnectStep::Ready(_) => self.run_ready_coordinator(),
        };
        match result {
            Ok(()) => {
                let tool = match step {
                    ConnectStep::Install(tool) | ConnectStep::Ready(tool) => tool,
                };
                if matches!(step, ConnectStep::Install(_))
                    && let Some(slot) = self.connected.get_mut(tool)
                {
                    *slot = true;
                }
                if let Some(setup) = self.onboarding.as_mut() {
                    setup.confirm(tool);
                }
            }
            Err(error) => {
                self.onboarding_error = Some(error.to_string());
                self.connect_queue.clear();
            }
        }
    }

    fn run_install_tool(&self, tool: usize) -> Result<(), crate::Error> {
        let Some((home, state_dir)) = &self.host_ops.home else {
            return Err("cannot install hooks or MCP: home directory is not configured".into());
        };
        install_tool(home, state_dir, tool)
    }

    fn run_ready_coordinator(&mut self) -> Result<(), crate::Error> {
        if self.coordinator_ready {
            return Ok(());
        }
        let Some((home, state_dir)) = &self.host_ops.home else {
            return Err("cannot start coordinator: home directory is not configured".into());
        };
        let result = match &self.host_ops.coordinator {
            Some(hook) => hook(home, state_dir),
            None => ensure_coordinator_real(home, state_dir),
        };
        if result.is_ok() {
            self.coordinator_ready = true;
        }
        result
    }

    fn launch_swarm(&mut self, swarm: new_swarm::NewSwarm) {
        let counts: Vec<(usize, u8)> = swarm
            .agents
            .into_iter()
            .filter(|(_, count)| *count > 0)
            .collect();
        let launch = SwarmLaunch {
            goal: swarm.goal.trim().to_owned(),
            counts,
        };
        let result = if let Some(hook) = &self.host_ops.launcher {
            hook(&launch)
        } else if let Some((_, state_dir)) = &self.host_ops.home {
            launch_swarm_real(state_dir, &launch)
        } else {
            Ok(())
        };
        match result {
            Ok(()) => {
                self.launched = Some(launch);
                self.launch_error = None;
            }
            Err(error) => {
                self.launch_error = Some(error.to_string());
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyCode) -> bool {
        if let Some(setup) = self.onboarding.as_mut() {
            let was_approve = setup.phase == onboarding::Phase::Approve;
            match setup.key(key) {
                onboarding::Outcome::Skip | onboarding::Outcome::Open => {
                    self.onboarding = None;
                    self.connect_queue.clear();
                    self.onboarding_error = None;
                    return false;
                }
                onboarding::Outcome::Stay => {
                    if was_approve && setup.phase == onboarding::Phase::Connecting {
                        self.start_onboarding_connect();
                    }
                    return false;
                }
            }
        }
        if let Some(swarm) = self.new_swarm.as_mut() {
            match swarm.key(key) {
                new_swarm::Choice::Stay => return false,
                new_swarm::Choice::Cancel => {
                    self.new_swarm = None;
                    return false;
                }
                new_swarm::Choice::Launch => {
                    if let Some(swarm) = self.new_swarm.take() {
                        self.launch_swarm(swarm);
                    }
                    return false;
                }
            }
        }
        if self.preview {
            if matches!(key, KeyCode::Esc | KeyCode::Char('b')) {
                self.preview = false;
            }
            return key == KeyCode::Char('q');
        }
        if key == KeyCode::Char('b') {
            self.preview = true;
            return false;
        }
        if key == KeyCode::Char('?') {
            self.help = !self.help;
            return false;
        }
        if self.help {
            if key == KeyCode::Esc {
                self.help = false;
            }
            return key == KeyCode::Char('q');
        }
        if key == KeyCode::Char('n') {
            self.new_swarm = Some(new_swarm::NewSwarm::new(self.connected));
            self.launch_error = None;
            return false;
        }
        if key == KeyCode::Char('f') {
            if !self.fixtures.is_empty() {
                self.fixture = (self.fixture + 1) % self.fixtures.len();
            }
            self.selection = 0;
            self.detail_scroll = 0;
            self.expanded = false;
            self.motion.recent_change = None;
            self.summary = None;
            return false;
        }
        if self.expanded {
            match key {
                KeyCode::PageDown => {
                    self.detail_scroll = (self.detail_scroll + 1).min(4);
                    return false;
                }
                KeyCode::PageUp => {
                    self.detail_scroll = self.detail_scroll.saturating_sub(1);
                    return false;
                }
                _ => {}
            }
        }
        self.detail_scroll = 0;
        let old = self.visible();
        let selected = old.get(self.selection).copied();
        match key {
            KeyCode::Char('q') => return true,
            KeyCode::Char(digit @ '1'..='2') => {
                self.layout = digit as usize - '1' as usize;
                self.expanded = false;
            }
            KeyCode::Char('s') => self.show_hidden = !self.show_hidden,
            KeyCode::Enter => self.expanded = selected.is_some() && !self.expanded,
            KeyCode::Esc => self.expanded = false,
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Up | KeyCode::Char('k') => {
                let pos = old.iter().position(|id| Some(*id) == selected).unwrap_or(0);
                let next = if matches!(key, KeyCode::Down | KeyCode::Char('j')) {
                    (pos + 1).min(old.len().saturating_sub(1))
                } else {
                    pos.saturating_sub(1)
                };
                self.selection = next;
                return false;
            }
            _ => return false,
        }
        let visible = self.visible();
        self.selection = visible
            .iter()
            .position(|id| Some(*id) == selected)
            .unwrap_or(0);
        false
    }
}

pub(crate) fn detect_hosts(home: &UserHome, state_dir: &Path) -> HostStatus {
    let mut detected = [false; 5];
    let mut connected = [false; 5];
    let claude_plugin = claude_plugin_enabled(home);
    for (slot, vendor) in [
        (0usize, Vendor::ClaudeCode),
        (1, Vendor::Codex),
        (3, Vendor::Antigravity),
        (4, Vendor::Cursor),
    ] {
        let report = detect::inspect(vendor, home, state_dir);
        let is_connected = (vendor == Vendor::ClaudeCode && claude_plugin)
            || report.user_install == UserInstall::Current;
        let is_detected = report.present == Some(true) || is_connected;
        if let Some(cell) = detected.get_mut(slot) {
            *cell = is_detected;
        }
        if let Some(cell) = connected.get_mut(slot) {
            *cell = is_connected;
        }
    }
    let (grok_detected, grok_connected) = detect_grok(home, state_dir);
    if let Some(cell) = detected.get_mut(2) {
        *cell = grok_detected;
    }
    if let Some(cell) = connected.get_mut(2) {
        *cell = grok_connected;
    }
    HostStatus {
        detected,
        connected,
    }
}

fn claude_plugin_enabled(home: &UserHome) -> bool {
    let files = home.files(Vendor::ClaudeCode);
    install::read(&files.hooks)
        .ok()
        .flatten()
        .is_some_and(|settings| {
            settings
                .pointer("/enabledPlugins/langspan@langspan")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
        })
}

fn detect_grok(home: &UserHome, state_dir: &Path) -> (bool, bool) {
    let dir = grok::home(&home.home, home.env_path("GROK_HOME"));
    let binary = grok_binary_present(home);
    let connected = dir.as_deref().is_some_and(|dir| {
        let file = grok::hooks_path(dir);
        let Ok(Some(settings)) = install::read(&file) else {
            return false;
        };
        let ours = |entry: &serde_json::Value| {
            grok::registration(entry).is_some_and(|hook| {
                install::same_directory(&hook.state_dir, state_dir) && hook.executable.is_file()
            })
        };
        install::missing_events(Vendor::ClaudeCode, &settings, ours)
            .into_iter()
            .all(|event| !grok::supports_event(event))
            && install::stale_matchers(Vendor::ClaudeCode, &settings, ours).is_empty()
    });
    (dir.is_some() || binary || connected, connected)
}

fn grok_binary_present(home: &UserHome) -> bool {
    let name = format!("grok{}", std::env::consts::EXE_SUFFIX);
    let is_exec = |path: &Path| {
        std::fs::metadata(path).is_ok_and(|meta| crate::fs::local::is_executable(&meta))
    };
    if is_exec(&home.home.join(".local/bin").join(&name)) {
        return true;
    }
    home.env_path("PATH").is_some_and(|path| {
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .any(|dir| is_exec(&dir.join(&name)))
    })
}

fn install_tool(home: &UserHome, state_dir: &Path, tool: usize) -> Result<(), crate::Error> {
    let executable = install::installed_executable(&std::env::current_exe()?)?;
    let state_dir = std::path::absolute(state_dir)?;
    let registration = UserRegistration {
        executable: executable.clone(),
        state_dir: state_dir.clone(),
        share_prompt: true,
        presence: Presence::default(),
        outline_reads: false,
        usage: true,
    };
    let server = McpServer {
        executable,
        state_dir,
        hooked_host: None,
        accept_push: false,
    };
    if tool == 2 {
        let dir = grok::home(&home.home, home.env_path("GROK_HOME"))
            .unwrap_or_else(|| home.home.join(".grok"));
        return install_grok_hooks(home, &dir, &registration);
    }
    let vendor = match tool {
        0 => Vendor::ClaudeCode,
        1 => Vendor::Codex,
        3 => Vendor::Antigravity,
        4 => Vendor::Cursor,
        _ => return Err(format!("unknown tool index {tool}").into()),
    };
    let files = home.files(vendor);
    install_vendor_hooks(home, vendor, &files.hooks, &registration)?;
    if vendor == Vendor::ClaudeCode
        && let Some(dir) = grok::home(&home.home, home.env_path("GROK_HOME"))
    {
        install_grok_hooks(home, &dir, &registration)?;
    }
    install_vendor_mcp(home, vendor, &files.mcp, &server)
}

fn short_path(home: &UserHome, path: &Path) -> String {
    match path.strip_prefix(&home.home) {
        Ok(rel) => Path::new("~").join(rel).display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

fn install_grok_hooks(
    home: &UserHome,
    dir: &Path,
    registration: &UserRegistration,
) -> Result<(), crate::Error> {
    let path = grok::hooks_path(dir);
    let label = short_path(home, &path);
    let original = crate::fs::settings_file::read_bytes(&path)?;
    let existing =
        install::parse_json(&path, original.as_deref()).map_err(|e| format!("{label}: {e}"))?;
    let planned =
        grok::plan(existing.clone(), Some(registration)).map_err(|e| format!("{label}: {e}"))?;
    if existing.as_ref() == Some(&planned) {
        return Ok(());
    }
    let target = path.clone();
    install::write_planned(&path, original.as_deref(), &move |now| {
        let existing = install::parse_json(&target, now).map_err(|e| format!("{label}: {e}"))?;
        let planned =
            grok::plan(existing, Some(registration)).map_err(|e| format!("{label}: {e}"))?;
        install::json_bytes(&planned)
    })
    .map(|_| ())
}

fn install_vendor_hooks(
    home: &UserHome,
    vendor: Vendor,
    path: &Path,
    registration: &UserRegistration,
) -> Result<(), crate::Error> {
    let label = short_path(home, path);
    let original = crate::fs::settings_file::read_bytes(path)?;
    let existing =
        install::parse_json(path, original.as_deref()).map_err(|e| format!("{label}: {e}"))?;
    let planned = install::plan_user_for(vendor, existing.clone(), Some(registration))
        .map_err(|e| format!("{label}: {e}"))?;
    if existing.as_ref() == Some(&planned) {
        return Ok(());
    }
    let target = path.to_path_buf();
    install::write_planned(path, original.as_deref(), &move |now| {
        let existing = install::parse_json(&target, now).map_err(|e| format!("{label}: {e}"))?;
        let planned = install::plan_user_for(vendor, existing, Some(registration))
            .map_err(|e| format!("{label}: {e}"))?;
        install::json_bytes(&planned)
    })
    .map(|_| ())
}

fn install_vendor_mcp(
    home: &UserHome,
    vendor: Vendor,
    path: &Path,
    server: &McpServer,
) -> Result<(), crate::Error> {
    let label = short_path(home, path);
    let original = crate::fs::settings_file::read_bytes(path)?;
    match vendor {
        Vendor::ClaudeCode => {
            let Some(existing) = install::parse_json(path, original.as_deref())
                .map_err(|e| format!("{label}: {e}"))?
            else {
                return Ok(());
            };
            let planned = user_install::plan_claude(existing.clone(), Some(server))
                .map_err(|e| format!("{label}: {e}"))?;
            if existing == planned {
                return Ok(());
            }
            let target = path.to_path_buf();
            install::write_planned(path, original.as_deref(), &move |now| {
                let existing = install::parse_json(&target, now)
                    .map_err(|e| format!("{label}: {e}"))?
                    .ok_or_else(|| format!("{label} was removed while writing MCP settings"))?;
                let planned = user_install::plan_claude(existing, Some(server))
                    .map_err(|e| format!("{label}: {e}"))?;
                install::json_bytes(&planned)
            })
            .map(|_| ())
        }
        Vendor::Cursor | Vendor::Antigravity => {
            let plan = |existing: Option<serde_json::Value>| {
                if vendor == Vendor::Antigravity {
                    user_install::plan_antigravity(existing, Some(server))
                } else {
                    user_install::plan_claude(
                        existing.unwrap_or_else(|| serde_json::json!({})),
                        Some(server),
                    )
                }
            };
            let existing = install::parse_mcp_json(vendor, path, original.as_deref())
                .map_err(|e| format!("{label}: {e}"))?;
            let planned = plan(existing.clone()).map_err(|e| format!("{label}: {e}"))?;
            if existing.as_ref() == Some(&planned) {
                return Ok(());
            }
            let target = path.to_path_buf();
            install::write_planned(path, original.as_deref(), &move |now| {
                let existing = install::parse_mcp_json(vendor, &target, now)
                    .map_err(|e| format!("{label}: {e}"))?;
                let planned = plan(existing).map_err(|e| format!("{label}: {e}"))?;
                install::json_bytes(&planned)
            })
            .map(|_| ())
        }
        Vendor::Codex => {
            let existing = install::parse_text(path, original.as_deref())
                .map_err(|e| format!("{label}: {e}"))?;
            let planned = user_install::plan_codex(existing.as_deref(), Some(server))
                .map_err(|e| format!("{label}: {e}"))?;
            if existing.as_deref() == Some(planned.as_str()) {
                return Ok(());
            }
            let target = path.to_path_buf();
            install::write_planned(path, original.as_deref(), &move |now| {
                let existing =
                    install::parse_text(&target, now).map_err(|e| format!("{label}: {e}"))?;
                Ok(user_install::plan_codex(existing.as_deref(), Some(server))
                    .map_err(|e| format!("{label}: {e}"))?
                    .into_bytes())
            })
            .map(|_| ())
        }
        Vendor::Hermes => Err("Hermes hooks use a separate profile".into()),
    }
}

fn ensure_coordinator_real(home: &UserHome, state_dir: &Path) -> Result<(), crate::Error> {
    let state_dir = std::path::absolute(state_dir)?;
    autostart::prepare_state_dir(&state_dir)?;
    if client::accepts(&state_dir, Instant::now() + Duration::from_millis(100)) {
        return Ok(());
    }
    if autostart::disabled() {
        return Ok(());
    }
    let executable = install::installed_executable(&std::env::current_exe()?)?;
    let service_installed = !home.explicit() && install::service::installed_for(home, &state_dir);
    let outcome = autostart::ensure(
        &state_dir,
        &executable,
        home.explicit().then_some(home.home.as_path()),
        service_installed,
        Instant::now() + Duration::from_secs(5),
    );
    match outcome {
        autostart::Outcome::Running
        | autostart::Outcome::Started { ready: true, .. }
        | autostart::Outcome::Skipped(_) => Ok(()),
        autostart::Outcome::Started { ready: false, .. } => {
            Err("coordinator did not accept connections in time".into())
        }
        autostart::Outcome::Failed(reason) => {
            Err(format!("coordinator could not start: {reason}").into())
        }
    }
}

fn swarm_host_id(tool: usize) -> Option<&'static str> {
    match tool {
        0 => Some(langspan_core::CLAUDE_CODE_HOST),
        1 => Some(langspan_core::CODEX_HOST),
        2 => Some("grok"),
        3 => Some(langspan_core::ANTIGRAVITY_HOST),
        4 => Some(langspan_core::CURSOR_HOST),
        _ => None,
    }
}

fn resolve_swarm_workspace(state: &Path) -> Result<Config, crate::Error> {
    if cfg!(windows) {
        return Err("Swarms require tmux on macOS, Linux or WSL (ADR 0055).".into());
    }
    let cwd = std::env::current_dir()?.canonicalize()?;
    #[cfg(unix)]
    let budget = crate::tmux::TmuxEnv::current().call_timeout();
    #[cfg(not(unix))]
    let budget = Duration::from_secs(3);
    let deadline = Instant::now() + budget;
    let git = if cwd.ancestors().any(|dir| dir.join(".git").exists()) {
        Some(crate::git::identity(&cwd, deadline)?)
    } else {
        None
    };
    let main = git
        .as_ref()
        .filter(|git| git.common_dir.ends_with(".git"))
        .and_then(|git| git.common_dir.parent());
    let cwd_text = cwd.to_str().ok_or("The workspace path must be UTF-8.")?;
    let resolve = |config: Config| {
        crate::hook_workspace::resolve_workspace(&config, Some(cwd_text), deadline)
            .map_err(|reply| crate::Error::from(reply.detail))
    };
    for vendor in Vendor::ALL.into_iter().filter(|v| v.supports_swarm()) {
        let main_only = vendor.worktree_hooks() == install::WorktreeHooks::MainOnly
            && git
                .as_ref()
                .zip(main)
                .is_some_and(|(git, main)| git.root != main);
        if let Some((_, reg)) = cwd
            .ancestors()
            .take_while(|dir| {
                !main_only && git.as_ref().is_none_or(|git| dir.starts_with(&git.root))
            })
            .chain(main.filter(|_| !vendor.project_hooks_at_cwd_only()))
            .find_map(|dir| install::install_at(vendor, state, dir))
        {
            return resolve(Config::new(
                state.into(),
                reg.workspace_id,
                reg.root,
                vendor,
            ));
        }
    }
    resolve(Config {
        user_level: true,
        ..Config::new(state.into(), "", PathBuf::new(), Vendor::ClaudeCode)
    })
}

fn launch_swarm_real(state_dir: &Path, launch: &SwarmLaunch) -> Result<(), crate::Error> {
    let mut members: Vec<String> = Vec::new();
    for &(tool, count) in &launch.counts {
        if let Some(host) = swarm_host_id(tool) {
            for _ in 0..count {
                members.push(host.to_owned());
            }
        }
    }
    let Some((lead, with)) = members.split_first() else {
        return Err("Pick at least one agent to launch.".into());
    };
    let workspace = resolve_swarm_workspace(state_dir)?;
    let exe = std::env::current_exe()?;
    let size = crossterm::terminal::size().unwrap_or((80, 24));
    swarm::start(&StartRequest {
        state_dir,
        workspace_id: &workspace.workspace_id,
        root: &workspace.root,
        exe: &exe,
        lead,
        with,
        size,
    })?;
    let _ = swarm::save_choice(
        state_dir,
        &swarm::Choice {
            lead: lead.clone(),
            with: with.to_vec(),
        },
    );
    Ok(())
}
