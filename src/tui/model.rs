use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, mpsc},
};

use langspan_core::StateSummary;

use super::{
    fixtures,
    motion::Palette,
    onboarding,
    shell::{Item, Tone},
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
    pub fn mark(self) -> (char, &'static str) {
        match self {
            Self::Moving => ('●', "moving"),
            Self::Waiting => ('◐', "waiting"),
            Self::Soaking => ('◷', "soaking"),
            Self::Hold => ('!', "needs your OK"),
            Self::Failed => ('✗', "failed"),
            Self::Settled => ('✓', "settled"),
            Self::Stalled => ('■', "stalled"),
        }
    }

    pub(crate) fn bucket(self) -> Bucket {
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

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct LiveText {
    pub(crate) session_id: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) file: Option<String>,
    pub(crate) symbol: Option<String>,
    pub(crate) wait_symbol: Option<String>,
    pub(crate) proofs: Vec<(String, bool)>,
    pub(crate) receipt: Option<String>,
    pub(crate) live: bool,
    pub(crate) refusal: Option<langspan_core::Outcome>,
    pub(crate) deferred_landing: bool,
    pub(crate) collision: Option<(langspan_core::CollisionKind, String)>,
    pub(crate) leases: Vec<String>,
    pub(crate) pane: Option<(String, String)>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Worker {
    pub name: &'static str,
    pub(crate) session: String,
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
    pub(crate) retry_after_ms: u64,
    pub switching_owner: bool,
    pub door: &'static str,
    pub blast_radius: &'static str,
    pub files_touched: usize,
    pub proofs: Vec<Proof>,
    pub error: Option<String>,
    pub pr: Option<u32>,
    pub pr_title: Option<String>,
    pub(crate) live: LiveText,
}

impl Worker {
    pub(crate) fn display_name(&self) -> &str {
        self.live.name.as_deref().unwrap_or(self.name)
    }

    pub(crate) fn display_file(&self) -> &str {
        self.live.file.as_deref().unwrap_or(self.file)
    }

    pub(crate) fn display_symbol(&self) -> Option<&str> {
        self.live.symbol.as_deref().or(self.symbol)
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
    pub notice: Option<String>,
}

impl Fixture {
    pub fn conflicts(&self) -> usize {
        self.workers.iter().filter(|w| w.wait.is_some()).count()
    }

    pub fn collisions_avoided(&self) -> usize {
        self.past_collisions + self.conflicts()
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

pub(crate) fn binary_present(home: &UserHome, binary: &str) -> bool {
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
pub(crate) struct HostStatus {
    pub(crate) detected: [bool; 5],
    pub(crate) connected: [bool; 5],
}

pub(crate) type SwarmLaunchFn = Arc<dyn Fn(&SwarmLaunch) -> Result<(), crate::Error> + Send + Sync>;
pub(crate) type RealLaunchStartFn =
    Arc<dyn Fn(&SwarmLaunch, &Path, &str, &Path) -> Result<(), LaunchFailure> + Send + Sync>;
pub(crate) type GoalSendFn = Arc<dyn Fn(&str, &Started) -> Result<(), crate::Error> + Send + Sync>;
pub(crate) use crate::swarm::launch::{Failure as LaunchFailure, Started};

#[derive(Clone)]
pub(crate) struct SetupTarget {
    pub(crate) home: PathBuf,
    pub(crate) state_dir: PathBuf,
    pub(crate) explicit_home: bool,
    pub(crate) launch_cwd: Option<PathBuf>,
    pub(crate) launch_start: Option<RealLaunchStartFn>,
    pub(crate) goal_send: Option<GoalSendFn>,
}

impl std::fmt::Debug for SetupTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupTarget")
            .field("home", &self.home)
            .field("state_dir", &self.state_dir)
            .field("explicit_home", &self.explicit_home)
            .finish()
    }
}

impl PartialEq for SetupTarget {
    fn eq(&self, other: &Self) -> bool {
        self.home == other.home
            && self.state_dir == other.state_dir
            && self.explicit_home == other.explicit_home
    }
}

impl Eq for SetupTarget {}

impl SetupTarget {
    pub(crate) fn for_home(home: &UserHome, state_dir: &Path) -> Self {
        Self {
            home: home.home.clone(),
            state_dir: state_dir.to_path_buf(),
            explicit_home: home.explicit(),
            launch_cwd: None,
            launch_start: None,
            goal_send: None,
        }
    }

    fn user_home(&self) -> Result<UserHome, crate::Error> {
        UserHome::new(self.explicit_home.then(|| self.home.clone()))
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SwarmLaunch {
    pub(crate) goal: String,
    pub(crate) agents: Vec<(usize, u8)>,
}

pub(crate) fn tool_can_launch(tool: usize) -> bool {
    SWARM_HOST_IDS
        .get(tool)
        .is_some_and(|id| crate::swarm::supports_host(id))
}

fn launchable_connected(connected: [bool; 5]) -> [bool; 5] {
    std::array::from_fn(|tool| {
        connected.get(tool).copied().unwrap_or(false) && tool_can_launch(tool)
    })
}

fn validate_launch(agents: &[(usize, u8)]) -> Result<(), crate::Error> {
    for &(tool, count) in agents {
        if count > 0 && !tool_can_launch(tool) {
            let name = onboarding::TOOLS.get(tool).map_or("This tool", |t| t.0);
            return Err(format!(
                "{name} cannot launch in a swarm yet. Lower its count to 0 or pick another tool."
            )
            .into());
        }
    }
    let hosts = SwarmLaunch {
        goal: String::new(),
        agents: agents.to_vec(),
    }
    .hosts();
    crate::swarm::launch::validate(&hosts)
}

impl SwarmLaunch {
    pub(crate) fn host_counts(&self) -> Vec<(&'static str, u8)> {
        self.agents
            .iter()
            .filter(|(_, count)| *count > 0)
            .filter_map(|(tool, count)| SWARM_HOST_IDS.get(*tool).map(|host| (*host, *count)))
            .collect()
    }

    fn hosts(&self) -> Vec<(String, u8)> {
        self.host_counts()
            .into_iter()
            .map(|(host, count)| (host.to_owned(), count))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn to_swarm_choice(&self) -> Option<crate::swarm::Choice> {
        validate_launch(&self.agents).ok()?;
        crate::swarm::launch::choice(&self.hosts()).ok()
    }
}

pub(crate) fn detect_hosts(home: &UserHome, state_dir: &Path) -> HostStatus {
    detect_hosts_at(home, state_dir, None)
}

fn detect_hosts_at(home: &UserHome, state_dir: &Path, workspace: Option<&Path>) -> HostStatus {
    use crate::install::{grok, user_install::detect};
    let mut status = HostStatus::default();
    for tool in 0..5 {
        if let Some(vendor) = tool_vendor(tool) {
            let report = detect::inspect(vendor, home, state_dir);
            if let Some(slot) = status.detected.get_mut(tool) {
                *slot = report.present == Some(true);
            }
            if let Some(slot) = status.connected.get_mut(tool) {
                *slot = if tool == 0 && cfg!(unix) {
                    let (state, cwd) = (state_dir.to_owned(), workspace.map(Path::to_owned));
                    let explicit = home.explicit().then(|| home.home.clone());
                    let (sent, ready) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let _ =
                            sent.send(crate::swarm::claude_ready(&state, cwd.as_deref(), explicit));
                    });
                    ready
                        .recv_timeout(std::time::Duration::from_millis(300))
                        .unwrap_or(report.user_install == detect::UserInstall::Current)
                } else {
                    report.user_install == detect::UserInstall::Current
                };
            }
        } else if tool == 2 {
            let dir = grok::home(&home.home, home.env_path("GROK_HOME"));
            if let Some(slot) = status.detected.get_mut(tool) {
                *slot = dir.is_some() || binary_present(home, "grok");
            }
            if let Some(slot) = status.connected.get_mut(tool) {
                *slot = dir
                    .as_deref()
                    .is_some_and(|grok_dir| grok_connected(grok_dir, state_dir));
            }
        }
    }
    status
}

pub(crate) fn claude_plugin_enabled(home: &UserHome) -> bool {
    crate::install::read(&home.files(crate::install::Vendor::ClaudeCode).hooks)
        .ok()
        .flatten()
        .is_some_and(|settings| crate::swarm::launch::plugin_enabled(&[&settings]))
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or(text).to_owned()
}

pub(crate) enum SetupUpdate {
    Saved(Vec<usize>),
    Output(Vec<String>),
    Finished(Vec<(usize, u8)>, Option<String>),
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct SetupRunner {
    rx: Arc<Mutex<mpsc::Receiver<SetupUpdate>>>,
    worker: Arc<Mutex<Option<std::thread::JoinHandle<()>>>>,
}

impl SetupRunner {
    pub(crate) fn run(
        job: impl FnOnce(mpsc::Sender<SetupUpdate>) + Send + 'static,
    ) -> Result<Self, crate::Error> {
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("langspan-tui-setup".into())
            .spawn(move || job(tx))?;
        Ok(Self {
            rx: Arc::new(Mutex::new(rx)),
            worker: Arc::new(Mutex::new(Some(worker))),
        })
    }

    pub(crate) fn drain(&self) -> (Vec<SetupUpdate>, bool) {
        let mut updates = Vec::new();
        let Ok(rx) = self.rx.lock() else {
            return (updates, false);
        };
        loop {
            match rx.try_recv() {
                Ok(update) => updates.push(update),
                Err(mpsc::TryRecvError::Empty) => return (updates, false),
                Err(mpsc::TryRecvError::Disconnected) => return (updates, true),
            }
        }
    }

    pub(crate) fn join(&self) {
        let worker = self.worker.lock().ok().and_then(|mut slot| slot.take());
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}

const NO_LAUNCH_TARGET: &str =
    "Could not start a swarm from here. Run langspan swarm start instead.";
const LAUNCH_STOPPED: &str = "The swarm launch stopped before it finished.";

type LaunchOutcome = Result<Option<Started>, LaunchFailure>;

#[derive(Clone)]
struct LaunchRunner {
    rx: Arc<Mutex<mpsc::Receiver<LaunchOutcome>>>,
}

impl LaunchRunner {
    fn spawn(work: impl FnOnce() -> LaunchOutcome + Send + 'static) -> Result<Self, crate::Error> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("langspan-tui-launch".into())
            .spawn(move || {
                let _ = tx.send(work());
            })?;
        Ok(Self {
            rx: Arc::new(Mutex::new(rx)),
        })
    }
}

fn run_goal(goal: &str, started: &Started, target: &SetupTarget) -> Result<(), LaunchFailure> {
    if let Some(send) = &target.goal_send {
        return send(goal, started).map_err(|error| LaunchFailure {
            started: Some(started.clone()),
            error,
        });
    }
    crate::swarm::launch::send_goal(
        &target.state_dir,
        started,
        goal,
        std::time::Instant::now() + std::time::Duration::from_secs(60),
    )
    .map_err(|error| LaunchFailure {
        started: Some(started.clone()),
        error,
    })
}

fn run_real_launch(launch: &SwarmLaunch, target: &SetupTarget) -> LaunchOutcome {
    validate_launch(&launch.agents)?;
    let workspace =
        crate::swarm::launch::workspace(&target.state_dir, target.launch_cwd.as_deref())?;
    if let Some(start) = &target.launch_start {
        return start(
            launch,
            &target.state_dir,
            &workspace.workspace_id,
            &workspace.root,
        )
        .map(|()| None);
    }
    let launched = crate::swarm::launch::start(&crate::swarm::launch::Launch {
        state_dir: &target.state_dir,
        workspace_id: &workspace.workspace_id,
        root: &workspace.root,
        exe: &std::env::current_exe().map_err(crate::Error::from)?,
        size: crossterm::terminal::size().unwrap_or((80, 24)),
        goal: &launch.goal,
        hosts: &launch.hosts(),
    })?;
    Ok(launched
        .members
        .iter()
        .find(|m| m.lead)
        .map(|lead| Started {
            workspace_id: launched.workspace_id,
            swarm_id: launched.swarm_id,
            lead: lead.session_id.clone(),
        }))
}

#[derive(Clone, Default)]
pub struct Wiring {
    destination: Option<Started>,
    pub(crate) setup_target: Option<SetupTarget>,
    launch_runner: Option<LaunchRunner>,
    launcher: Option<SwarmLaunchFn>,
    pub(crate) launch_error: Option<String>,
    pub(crate) last_launch: Option<SwarmLaunch>,
    pub(crate) unsent: Option<Started>,
}

impl std::fmt::Debug for Wiring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wiring")
            .field("setup_target", &self.setup_target)
            .field("launch_error", &self.launch_error)
            .field("last_launch", &self.last_launch)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct App {
    pub fixtures: Vec<Fixture>,
    pub fixture: usize,
    pub palette: Palette,
    pub summary: Option<StateSummary>,
    pub checks_passed: u32,
    pub unavailable: bool,
    pub connected: [bool; 5],
    pub wiring: Wiring,
    pub(crate) said: Vec<Item>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            fixtures: fixtures::all(),
            fixture: 2,
            palette: Palette::color(),
            summary: None,
            checks_passed: 0,
            unavailable: false,
            connected: [true; 5],
            wiring: Wiring::default(),
            said: Vec::new(),
        }
    }
}

impl App {
    pub fn with_env(no_color: Option<&str>) -> Self {
        Self {
            palette: Palette::from_env_value(no_color),
            ..Self::default()
        }
    }

    pub fn with_summary(mut self, summary: StateSummary) -> Self {
        self.summary = Some(summary);
        self.unavailable = false;
        self
    }

    #[cfg(test)]
    pub(crate) fn workspace(summary: Option<StateSummary>) -> Self {
        Self::workspace_live(summary.map(|s| (s, Vec::new())))
    }

    pub(crate) fn workspace_live(live: Option<(StateSummary, Vec<Worker>)>) -> Self {
        let no_color = std::env::var("NO_COLOR").ok();
        let mut app = Self::with_env(no_color.as_deref());
        app.fixtures = vec![fixtures::fixture("workspace", 0, 0, 0, Vec::new())];
        app.fixture = 0;
        app.connected = [false; 5];
        app.set_live(live);
        app
    }

    pub(crate) fn set_live(&mut self, live: Option<(StateSummary, Vec<Worker>)>) {
        match live {
            Some((summary, workers)) => {
                self.unavailable = false;
                self.summary = Some(summary.clone());
                let canonical = summary.clone();
                let refusals: Vec<_> = workers
                    .iter()
                    .filter_map(|w| Some((w.session.clone(), w.live.refusal.clone()?)))
                    .collect();
                let updated = fixtures::fixture_with_summary("workspace", summary, workers);
                if let Some(slot) = self.fixtures.first_mut() {
                    *slot = updated;
                } else {
                    self.fixtures.push(updated);
                }
                for (requester, outcome) in &refusals {
                    super::live::semantic_conflict(self, requester, outcome);
                }
                if let Some(data) = self.fixtures.first_mut() {
                    data.summary = canonical;
                }
            }
            None => {
                self.unavailable = true;
                self.summary = None;
                let empty = fixtures::fixture("workspace", 0, 0, 0, Vec::new());
                if let Some(slot) = self.fixtures.first_mut() {
                    *slot = empty;
                } else {
                    self.fixtures.push(empty);
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn with_hosts(mut self, status: HostStatus) -> Self {
        self.connected = status.connected;
        self
    }

    pub(crate) fn with_home(mut self, home: &UserHome, state_dir: &Path) -> Self {
        self.connected = detect_hosts(home, state_dir).connected;
        self.wiring.setup_target = Some(SetupTarget::for_home(home, state_dir));
        self
    }

    #[cfg(test)]
    pub(crate) fn with_launcher(mut self, launcher: SwarmLaunchFn) -> Self {
        self.wiring.launcher = Some(launcher);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_launch_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        if let Some(target) = self.wiring.setup_target.as_mut() {
            target.launch_cwd = Some(cwd.into());
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with_launch_start(mut self, start: RealLaunchStartFn) -> Self {
        if let Some(target) = self.wiring.setup_target.as_mut() {
            target.launch_start = Some(start);
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with_goal_send(mut self, send: GoalSendFn) -> Self {
        if let Some(target) = self.wiring.setup_target.as_mut() {
            target.goal_send = Some(send);
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn launch_in_flight(&self) -> bool {
        self.wiring.launch_runner.is_some()
    }

    pub(crate) fn refresh_hosts(&mut self) {
        let Some(target) = &self.wiring.setup_target else {
            return;
        };
        if let Ok(home) = target.user_home() {
            self.connected =
                detect_hosts_at(&home, &target.state_dir, target.launch_cwd.as_deref()).connected;
        }
    }

    #[cfg(test)]
    pub(crate) fn launch_error(&self) -> Option<&str> {
        self.wiring.launch_error.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn take_launch(&mut self) -> Option<SwarmLaunch> {
        self.wiring.last_launch.take()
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

    fn poll_launch(&mut self) {
        let Some(runner) = self.wiring.launch_runner.clone() else {
            return;
        };
        let stopped = || Err(LaunchFailure::from(crate::Error::from(LAUNCH_STOPPED)));
        let outcome = match runner.rx.lock() {
            Ok(rx) => match rx.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(stopped()),
            },
            Err(_) => Some(stopped()),
        };
        if let Some(outcome) = outcome {
            self.wiring.launch_runner = None;
            self.finish_launch(outcome);
        }
    }

    fn submit_launch(&mut self, launch: SwarmLaunch) {
        self.wiring.last_launch = Some(launch.clone());
        let unsent = self.wiring.unsent.clone();
        if let Some(launcher) = self.wiring.launcher.clone() {
            let result = launcher(&launch)
                .map(|()| None)
                .map_err(LaunchFailure::from);
            self.finish_launch(result);
            return;
        }
        let Some(target) = self.wiring.setup_target.clone() else {
            self.finish_launch(Err(crate::Error::from(NO_LAUNCH_TARGET).into()));
            return;
        };
        let spawned = match unsent {
            Some(started) => LaunchRunner::spawn(move || {
                run_goal(&launch.goal, &started, &target).map(|()| Some(started))
            }),
            None => LaunchRunner::spawn(move || run_real_launch(&launch, &target)),
        };
        match spawned {
            Ok(runner) => self.wiring.launch_runner = Some(runner),
            Err(error) => self.finish_launch(Err(error.into())),
        }
    }

    pub(crate) fn start_swarm(&mut self, goal: &str) {
        if self.wiring.launch_runner.is_some() {
            self.said
                .push(Item::new(Tone::Hint, "A swarm is already starting"));
            return;
        }
        self.refresh_hosts();
        let launchable = launchable_connected(self.connected);
        let agents: Vec<(usize, u8)> = (0..launchable.len())
            .filter(|tool| launchable.get(*tool).copied().unwrap_or(false))
            .map(|tool| (tool, 1))
            .collect();
        let refused = if agents.is_empty() && self.connected.get(4).copied().unwrap_or(false) {
            Some("This tool cannot launch in a swarm. Connect Claude Code, Codex, Grok Build, or Antigravity.".to_owned())
        } else if agents.is_empty() {
            Some(
                "Connect Claude Code, Codex, Grok Build, or Antigravity first: /connect".to_owned(),
            )
        } else {
            validate_launch(&agents)
                .err()
                .map(|error| first_line(&error.to_string()))
        };
        if let Some(why) = refused {
            self.wiring.launch_error = Some(why.clone());
            self.said
                .push(Item::new(Tone::Bad, "Could not start a swarm").detail(why));
            return;
        }
        self.wiring.launch_error = None;
        self.submit_launch(SwarmLaunch {
            goal: goal.trim().to_owned(),
            agents,
        });
    }

    pub(crate) fn launch_pending(&self) -> bool {
        self.wiring.launch_runner.is_some()
    }

    pub(crate) fn swarm_destination(&self) -> Option<(String, String)> {
        self.wiring
            .destination
            .as_ref()
            .map(|d| (d.workspace_id.clone(), d.lead.clone()))
    }

    pub(crate) fn start_selected(&mut self, goal: &str, selected: Vec<usize>) {
        self.submit_launch(SwarmLaunch {
            goal: goal.to_owned(),
            agents: selected.into_iter().map(|i| (i, 1)).collect(),
        });
    }

    fn finish_launch(&mut self, outcome: LaunchOutcome) {
        let goal = self
            .wiring
            .last_launch
            .as_ref()
            .map(|launch| launch.goal.clone())
            .unwrap_or_default();
        match outcome {
            Ok(destination) => {
                self.wiring.destination = destination;
                self.wiring.unsent = None;
                self.wiring.launch_error = None;
                self.said
                    .push(Item::new(Tone::Good, "Swarm started").detail(goal));
            }
            Err(failure) => {
                self.wiring.launch_error = Some(failure.to_string());
                self.said.push(
                    Item::new(Tone::Bad, "Could not start a swarm").detail(failure.to_string()),
                );
                if failure.started.is_some() {
                    self.wiring.unsent = failure.started;
                }
            }
        }
    }

    pub fn on_tick(&mut self) {
        self.poll_launch();
    }
}
