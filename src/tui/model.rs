use std::{
    collections::{BTreeMap, VecDeque},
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
use crate::install::user_install::detect::UserHome;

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

const SWARM_HOST_IDS: [&str; 5] = [
    langspan_core::CLAUDE_CODE_HOST,
    langspan_core::CODEX_HOST,
    "grok",
    langspan_core::ANTIGRAVITY_HOST,
    langspan_core::CURSOR_HOST,
];

fn tool_vendor(tool: usize) -> Option<crate::install::Vendor> {
    match tool {
        0 => Some(crate::install::Vendor::ClaudeCode),
        1 => Some(crate::install::Vendor::Codex),
        3 => Some(crate::install::Vendor::Antigravity),
        4 => Some(crate::install::Vendor::Cursor),
        _ => None,
    }
}

fn binary_present(home: &UserHome, binary: &str) -> bool {
    let name = format!("{binary}{}", std::env::consts::EXE_SUFFIX);
    let is_exec = |path: PathBuf| {
        std::fs::metadata(path).is_ok_and(|meta| crate::fs::local::is_executable(&meta))
    };
    if is_exec(home.home.join(".local/bin").join(&name)) {
        return true;
    }
    home.env_path("PATH").is_some_and(|path| {
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .any(|dir| is_exec(dir.join(&name)))
    })
}

fn grok_connected(dir: &Path, state_dir: &Path) -> bool {
    use crate::install::{self, Vendor, grok};
    let Ok(Some(settings)) = install::read(&grok::hooks_path(dir)) else {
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
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HostStatus {
    pub detected: [bool; 5],
    pub connected: [bool; 5],
}

pub(crate) type CoordinatorProbe =
    Arc<dyn Fn(&Path) -> crate::ipc::autostart::Outcome + Send + Sync>;
pub(crate) type VerifyHook = Arc<dyn Fn(usize) + Send + Sync>;
pub(crate) type SwarmLaunchFn = Arc<dyn Fn(&SwarmLaunch) -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub struct SetupTarget {
    pub home: PathBuf,
    pub state_dir: PathBuf,
    pub explicit_home: bool,
    pub start_coordinator: bool,
    pub(crate) coordinator_probe: Option<CoordinatorProbe>,
    pub(crate) verify_hook: Option<VerifyHook>,
}

impl std::fmt::Debug for SetupTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupTarget")
            .field("home", &self.home)
            .field("state_dir", &self.state_dir)
            .field("explicit_home", &self.explicit_home)
            .field("start_coordinator", &self.start_coordinator)
            .finish()
    }
}

impl PartialEq for SetupTarget {
    fn eq(&self, other: &Self) -> bool {
        self.home == other.home
            && self.state_dir == other.state_dir
            && self.explicit_home == other.explicit_home
            && self.start_coordinator == other.start_coordinator
    }
}

impl Eq for SetupTarget {}

impl SetupTarget {
    pub fn for_home(home: &UserHome, state_dir: &Path) -> Self {
        Self {
            home: home.home.clone(),
            state_dir: state_dir.to_path_buf(),
            explicit_home: home.explicit(),
            start_coordinator: true,
            coordinator_probe: None,
            verify_hook: None,
        }
    }

    pub fn from_env() -> Option<Self> {
        let home = UserHome::new(None).ok()?;
        let state_dir = home.state_dir(None);
        Some(Self::for_home(&home, &state_dir))
    }

    pub fn without_coordinator(mut self) -> Self {
        self.start_coordinator = false;
        self
    }

    fn user_home(&self) -> Result<UserHome, crate::Error> {
        UserHome::new(self.explicit_home.then(|| self.home.clone()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SetupStep {
    Install(usize),
    Verify(usize),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SwarmLaunch {
    pub goal: String,
    pub agents: Vec<(usize, u8)>,
}

impl SwarmLaunch {
    pub fn host_counts(&self) -> Vec<(&'static str, u8)> {
        self.agents
            .iter()
            .filter(|(_, count)| *count > 0)
            .filter_map(|(tool, count)| SWARM_HOST_IDS.get(*tool).map(|host| (*host, *count)))
            .collect()
    }

    pub fn to_swarm_choice(&self) -> Option<crate::swarm::Choice> {
        let mut expanded = self
            .host_counts()
            .into_iter()
            .flat_map(|(host, count)| std::iter::repeat_n(host.to_owned(), usize::from(count)));
        let lead = expanded.next()?;
        Some(crate::swarm::Choice {
            lead,
            with: expanded.collect(),
        })
    }

    pub fn launch(
        &self,
        state_dir: &Path,
        workspace_id: &str,
        root: &Path,
        exe: &Path,
        size: (u16, u16),
    ) -> Result<crate::swarm::Launched, crate::Error> {
        let choice = self
            .to_swarm_choice()
            .ok_or("pick at least one agent to launch a swarm")?;
        let launched = crate::swarm::start(&crate::swarm::StartRequest {
            state_dir,
            workspace_id,
            root,
            exe,
            lead: &choice.lead,
            with: &choice.with,
            size,
        })?;
        let _ = crate::swarm::save_choice(state_dir, &choice);
        Ok(launched)
    }

    pub(crate) fn goal_message_request(
        &self,
        _workspace_id: &str,
        _swarm_id: &str,
    ) -> Option<crate::protocol::Request> {
        None
    }
}

pub fn detect_hosts(home: &UserHome, state_dir: &Path) -> HostStatus {
    use crate::install::{grok, user_install::detect};
    let mut status = HostStatus::default();
    for tool in 0..5 {
        if let Some(vendor) = tool_vendor(tool) {
            let report = detect::inspect(vendor, home, state_dir);
            status.detected[tool] = report.present == Some(true);
            status.connected[tool] = report.user_install == detect::UserInstall::Current;
        } else if tool == 2 {
            let dir = grok::home(&home.home, home.env_path("GROK_HOME"));
            status.detected[tool] = dir.is_some() || binary_present(home, "grok");
            status.connected[tool] = dir
                .as_deref()
                .is_some_and(|grok_dir| grok_connected(grok_dir, state_dir));
        }
    }
    status
}

fn format_setup_error(error: &str, target: &SetupTarget) -> String {
    let home = target.home.to_string_lossy();
    let shortened = if !home.is_empty() {
        error.replace(home.as_ref(), "~")
    } else {
        error.to_owned()
    };
    shortened.lines().next().unwrap_or(&shortened).to_owned()
}

fn connect_tool(tool: usize, target: &SetupTarget) -> Result<(), crate::Error> {
    if let Some(vendor) = tool_vendor(tool) {
        let mut options = BTreeMap::from([
            (
                "--state-dir".into(),
                target.state_dir.to_string_lossy().into_owned(),
            ),
            ("--hosts".into(), vendor.name().into()),
            ("--skill".into(), String::new()),
        ]);
        if target.explicit_home {
            options.insert("--home".into(), target.home.to_string_lossy().into_owned());
        }
        crate::cli::setup::user_install(true, &mut options, crate::cli::setup::Mode::GuideApply)?;
        return Ok(());
    }
    if tool == 2 {
        let home = target.user_home()?;
        let dir = crate::install::grok::home(&home.home, home.env_path("GROK_HOME")).ok_or(
            "Grok Build configuration directory (~/.grok) is missing; start grok once, then connect again",
        )?;
        let state_dir = std::path::absolute(&target.state_dir)?;
        let executable = crate::install::installed_executable(&std::env::current_exe()?)?;
        let registration = crate::install::UserRegistration {
            executable,
            state_dir,
            share_prompt: false,
            presence: crate::install::Presence::default(),
            outline_reads: false,
            usage: true,
        };
        let path = crate::install::grok::hooks_path(&dir);
        let original = crate::fs::settings_file::read_bytes(&path)?;
        let existing = crate::install::parse_json(&path, original.as_deref())?;
        let planned = crate::install::grok::plan(existing.clone(), Some(&registration))?;
        if existing.as_ref() != Some(&planned) {
            let target_path = path.clone();
            let replan = move |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
                let existing = crate::install::parse_json(&target_path, now)?;
                let planned = crate::install::grok::plan(existing, Some(&registration))?;
                crate::install::json_bytes(&planned)
            };
            crate::install::write_planned(&path, original.as_deref(), &replan)?;
        }
        return Ok(());
    }
    Err(format!("unknown tool index {tool}").into())
}

fn verify_tool(tool: usize, target: &SetupTarget) -> Result<(), crate::Error> {
    let home = target.user_home()?;
    let state_dir = std::path::absolute(&target.state_dir)?;
    let status = detect_hosts(&home, &state_dir);
    if !status.connected.get(tool).copied().unwrap_or(false) {
        let name = SWARM_HOST_IDS.get(tool).copied().unwrap_or("tool");
        return Err(format!(
            "hooks or MCP settings for {name} are incomplete; run `langspan setup` for details"
        )
        .into());
    }
    crate::ipc::autostart::check_state_dir(&state_dir)?;
    crate::ipc::autostart::prepare_state_dir(&state_dir)?;
    if let Some(hook) = &target.verify_hook {
        hook(tool);
    }
    if target.start_coordinator {
        let probe = Instant::now() + Duration::from_millis(200);
        if !crate::ipc::client::accepts(&state_dir, probe) {
            let outcome = if let Some(custom) = &target.coordinator_probe {
                custom(&state_dir)
            } else {
                let executable = crate::install::installed_executable(&std::env::current_exe()?)?;
                let service = !target.explicit_home
                    && crate::install::service::installed_for(&home, &state_dir);
                let deadline = Instant::now() + Duration::from_secs(5);
                crate::ipc::autostart::ensure(
                    &state_dir,
                    &executable,
                    target.explicit_home.then_some(home.home.as_path()),
                    service,
                    deadline,
                )
            };
            match outcome {
                crate::ipc::autostart::Outcome::Running
                | crate::ipc::autostart::Outcome::Started { ready: true, .. }
                | crate::ipc::autostart::Outcome::Skipped(_) => {}
                crate::ipc::autostart::Outcome::Started { ready: false, .. } => {
                    return Err("coordinator did not accept connections within 5 seconds".into());
                }
                crate::ipc::autostart::Outcome::Failed(error) => {
                    return Err(format!("coordinator could not start: {error}").into());
                }
            }
        }
    }
    Ok(())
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
    pub onboarding: Option<onboarding::Onboarding>,
    pub new_swarm: Option<new_swarm::NewSwarm>,
    pub connected: [bool; 5],
    pub pending_setup: VecDeque<SetupStep>,
    pub setup_target: Option<SetupTarget>,
    pub setup_error: Option<String>,
    pub pending_launch: Option<SwarmLaunch>,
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
            pending_setup: VecDeque::new(),
            setup_target: None,
            setup_error: None,
            pending_launch: None,
        }
    }
}

impl App {
    pub fn from_env() -> Self {
        let no_animation = std::env::var("LANGSPAN_NO_ANIMATION").ok();
        let no_color = std::env::var("NO_COLOR").ok();
        Self::from_env_with(no_animation.as_deref(), no_color.as_deref(), UserHome::new(None))
    }

    pub(crate) fn from_env_with(
        no_animation: Option<&str>,
        no_color: Option<&str>,
        home: Result<UserHome, crate::Error>,
    ) -> Self {
        let app = Self::with_env(no_animation, no_color);
        match home {
            Ok(home) => {
                let state_dir = home.state_dir(None);
                app.with_home(&home, &state_dir)
            }
            Err(_) => app,
        }
    }

    pub fn with_env(no_animation: Option<&str>, no_color: Option<&str>) -> Self {
        Self {
            motion: Motion::from_env_values(no_animation, no_color),
            palette: Palette::from_env_value(no_color),
            ..Self::default()
        }
    }

    pub fn with_summary(mut self, summary: StateSummary) -> Self {
        self.summary = Some(summary);
        self
    }

    pub fn with_hosts(mut self, status: HostStatus) -> Self {
        self.connected = status.connected;
        self.onboarding = if status.connected.iter().any(|&ready| ready) {
            None
        } else {
            Some(onboarding::Onboarding::new(status.detected))
        };
        self.pending_setup.clear();
        self.setup_error = None;
        self
    }

    pub fn with_home(mut self, home: &UserHome, state_dir: &Path) -> Self {
        let status = detect_hosts(home, state_dir);
        self.setup_target = Some(SetupTarget::for_home(home, state_dir));
        self.with_hosts(status)
    }

    pub fn without_coordinator(mut self) -> Self {
        if let Some(target) = self.setup_target.as_mut() {
            target.start_coordinator = false;
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with_coordinator_probe(mut self, probe: CoordinatorProbe) -> Self {
        if let Some(target) = self.setup_target.as_mut() {
            target.coordinator_probe = Some(probe);
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with_verify_hook(mut self, hook: VerifyHook) -> Self {
        if let Some(target) = self.setup_target.as_mut() {
            target.verify_hook = Some(hook);
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with_launcher(self, _launcher: SwarmLaunchFn) -> Self {
        self
    }

    pub(crate) fn launch_error(&self) -> Option<&str> {
        None
    }

    pub fn take_launch(&mut self) -> Option<SwarmLaunch> {
        self.pending_launch.take()
    }

    pub fn launch_pending(
        &mut self,
        workspace_id: &str,
        root: &Path,
        exe: &Path,
        size: (u16, u16),
    ) -> Option<Result<crate::swarm::Launched, crate::Error>> {
        let launch = self.pending_launch.take()?;
        let state_dir = self
            .setup_target
            .as_ref()
            .map(|target| target.state_dir.clone())
            .or_else(|| UserHome::new(None).ok().map(|home| home.state_dir(None)));
        let Some(state_dir) = state_dir else {
            return Some(Err("cannot resolve state directory for swarm launch".into()));
        };
        Some(launch.launch(&state_dir, workspace_id, root, exe, size))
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

    fn start_onboarding_connect(&mut self, chosen: &[usize]) {
        self.pending_setup.clear();
        self.setup_error = None;
        for &tool in chosen {
            self.pending_setup.push_back(SetupStep::Install(tool));
            self.pending_setup.push_back(SetupStep::Verify(tool));
        }
    }

    fn step_setup(&mut self) {
        let Some(step) = self.pending_setup.pop_front() else {
            return;
        };
        if self
            .onboarding
            .as_ref()
            .is_none_or(|setup| setup.phase != onboarding::Phase::Connecting)
        {
            self.pending_setup.clear();
            return;
        }
        let Some(target) = self.setup_target.clone() else {
            self.pending_setup.clear();
            self.setup_error = Some("setup target is not configured".into());
            return;
        };
        let (tool, result, mark_connected) = match step {
            SetupStep::Install(tool) => (tool, connect_tool(tool, &target), false),
            SetupStep::Verify(tool) => (tool, verify_tool(tool, &target), true),
        };
        match result {
            Ok(()) => {
                if mark_connected && let Some(slot) = self.connected.get_mut(tool) {
                    *slot = true;
                }
                if let Some(setup) = self.onboarding.as_mut() {
                    setup.confirm(tool);
                }
            }
            Err(error) => {
                self.pending_setup.clear();
                self.setup_error = Some(format_setup_error(&error.to_string(), &target));
            }
        }
    }

    pub fn on_tick(&mut self) {
        self.motion.on_tick();
        if let Some(setup) = self.onboarding.as_mut() {
            setup.on_tick();
        }
        self.step_setup();
    }

    pub fn handle_key(&mut self, key: KeyCode) -> bool {
        if let Some(setup) = self.onboarding.as_mut() {
            let was_approve = setup.phase == onboarding::Phase::Approve;
            let outcome = setup.key(key);
            let start_connecting = was_approve && setup.phase == onboarding::Phase::Connecting;
            let chosen = if start_connecting {
                setup.chosen_ids()
            } else {
                Vec::new()
            };
            match outcome {
                onboarding::Outcome::Skip | onboarding::Outcome::Open => {
                    self.onboarding = None;
                    self.pending_setup.clear();
                    self.setup_error = None;
                    self.layout = 0;
                }
                onboarding::Outcome::Stay => {
                    if start_connecting {
                        self.start_onboarding_connect(&chosen);
                    }
                }
            }
            return false;
        }
        if let Some(dialog) = self.new_swarm.as_mut() {
            match dialog.key(key) {
                new_swarm::Choice::Stay => {}
                new_swarm::Choice::Cancel => {
                    self.new_swarm = None;
                }
                new_swarm::Choice::Launch => {
                    let goal = dialog.goal.trim().to_owned();
                    let agents: Vec<(usize, u8)> = dialog
                        .agents
                        .iter()
                        .copied()
                        .filter(|(_, count)| *count > 0)
                        .collect();
                    self.new_swarm = None;
                    self.pending_launch = Some(SwarmLaunch { goal, agents });
                }
            }
            return false;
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
            KeyCode::Char('n') => {
                self.new_swarm = Some(new_swarm::NewSwarm::new(self.connected));
                return false;
            }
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
