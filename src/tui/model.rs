use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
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
    Idle,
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
            Self::Idle => ('◇', "idle", None),
        }
    }

    pub(crate) fn bucket(self) -> Bucket {
        match self {
            Self::Moving | Self::Idle => Bucket::Active,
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
pub const LAYOUTS: [&str; 2] = ["Agents", "Map"];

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
    pub(crate) leases: Vec<String>,
    pub(crate) lead: Option<bool>,
    pub(crate) pane_id: Option<String>,
    pub(crate) swarm_id: Option<String>,
    pub(crate) wait_kind: Option<langspan_core::WaitKind>,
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

    pub(crate) fn wait_symbol(&self) -> Option<&str> {
        self.live.wait_symbol.as_deref().or_else(|| {
            self.wait.and_then(|edge| match edge.relation {
                Relation::Uses(symbol) => Some(symbol),
                Relation::SameFile => None,
            })
        })
    }

    pub(crate) fn wait_label(&self) -> Option<String> {
        self.wait.map(|edge| {
            self.wait_symbol()
                .map_or_else(|| edge.relation.label(), |symbol| format!("uses {symbol}"))
        })
    }

    pub(crate) fn is_semantic_wait(&self) -> bool {
        self.wait_symbol().is_some()
    }

    pub(crate) fn priority(&self) -> u8 {
        match self.state {
            State::Hold => 0,
            State::Stalled => 1,
            State::Failed => 2,
            State::Waiting => 3,
            State::Moving => 4,
            State::Idle => 5,
            State::Soaking | State::Settled => 6,
        }
    }

    /// A sensitive change the coordinator actually recorded. The live snapshot
    /// does not invent one for a permission prompt.
    pub(crate) fn sensitive_change(&self) -> Option<&str> {
        let blast = self.blast_radius.trim();
        if self.door == "ONE-WAY" && !blast.is_empty() && blast != "local workspace" {
            Some(blast)
        } else {
            None
        }
    }

    pub(crate) fn role(&self) -> Option<&'static str> {
        self.live.lead.map(|lead| if lead { "lead" } else { "agent" })
    }

    pub(crate) fn focus_target(&self) -> Option<FocusTarget> {
        Some(FocusTarget {
            swarm_id: self.live.swarm_id.clone()?,
            pane_id: self.live.pane_id.clone()?,
            name: self.display_name().to_owned(),
        })
    }

    pub(crate) fn clause(&self, owner: Option<&str>) -> String {
        if self.switching_owner {
            return "switching task owner".into();
        }
        if let Some(kind) = self.live.wait_kind {
            return match kind {
                langspan_core::WaitKind::Permission => "permission prompt".into(),
                langspan_core::WaitKind::Question => "question".into(),
                langspan_core::WaitKind::NotJoined => "hasn't joined".into(),
                langspan_core::WaitKind::Idle => "idle at its input".into(),
            };
        }
        match self.state {
            State::Idle => "idle".into(),
            State::Moving => {
                let file = self.display_file();
                if file.is_empty() {
                    "working".into()
                } else {
                    format!("editing {file}")
                }
            }
            State::Waiting => match owner {
                Some(name) if self.display_file().is_empty() => format!("waiting for {name}"),
                Some(name) => format!("waiting for {name} · {}", self.display_file()),
                None => "waiting".into(),
            },
            State::Hold => match self.sensitive_change() {
                Some(blast) => format!("needs your OK · {blast}"),
                None => "needs your OK".into(),
            },
            State::Failed => "checks failed".into(),
            State::Stalled => format!("stuck {}m", self.minutes_in_stage),
            State::Settled => "finished".into(),
            State::Soaking => "watching".into(),
        }
    }

    pub fn explanation(&self) -> String {
        if let Some(kind) = self.live.wait_kind {
            return match kind {
                langspan_core::WaitKind::Permission => "permission prompt".into(),
                langspan_core::WaitKind::Question => "question".into(),
                langspan_core::WaitKind::NotJoined => "hasn't joined".into(),
                langspan_core::WaitKind::Idle => "idle at its input".into(),
            };
        }
        match self.state {
            State::Hold => match self.sensitive_change() {
                Some(blast) => format!("Needs your OK · Sensitive change ({blast})"),
                None => "needs your OK".into(),
            },
            State::Stalled if self.tokens_per_min > 0 => {
                format!("Stuck {}m · still using tokens", self.minutes_in_stage)
            }
            State::Stalled => format!("Stuck {}m", self.minutes_in_stage),
            State::Failed => format!(
                "Checks failed · {}",
                self.error
                    .as_deref()
                    .unwrap_or("a test failed")
                    .split(" in ")
                    .next()
                    .unwrap_or("a test failed")
            ),
            State::Waiting if self.switching_owner => "switching task owner".into(),
            _ => self.clause(None),
        }
    }
}

/// A swarm pane the home screen can focus, the same claim swarm control uses.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct FocusTarget {
    pub(crate) swarm_id: String,
    pub(crate) pane_id: String,
    pub(crate) name: String,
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
            children.sort_by_key(|i| self.workers.get(*i).is_some_and(Worker::is_semantic_wait));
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
pub(crate) struct HostStatus {
    pub(crate) detected: [bool; 5],
    pub(crate) connected: [bool; 5],
}

pub(crate) type CoordinatorProbe =
    Arc<dyn Fn(&Path) -> crate::ipc::autostart::Outcome + Send + Sync>;
pub(crate) type VerifyHook = Arc<dyn Fn(usize) + Send + Sync>;
pub(crate) type SwarmLaunchFn = Arc<dyn Fn(&SwarmLaunch) -> Result<(), crate::Error> + Send + Sync>;
pub(crate) type RealLaunchStartFn =
    Arc<dyn Fn(&SwarmLaunch, &Path, &str, &Path) -> Result<(), crate::Error> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct SetupTarget {
    pub(crate) home: PathBuf,
    pub(crate) state_dir: PathBuf,
    pub(crate) explicit_home: bool,
    pub(crate) start_coordinator: bool,
    pub(crate) coordinator_probe: Option<CoordinatorProbe>,
    pub(crate) verify_hook: Option<VerifyHook>,
    pub(crate) launch_cwd: Option<PathBuf>,
    pub(crate) launch_start: Option<RealLaunchStartFn>,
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
    pub(crate) fn for_home(home: &UserHome, state_dir: &Path) -> Self {
        Self {
            home: home.home.clone(),
            state_dir: state_dir.to_path_buf(),
            explicit_home: home.explicit(),
            start_coordinator: true,
            coordinator_probe: None,
            verify_hook: None,
            launch_cwd: None,
            launch_start: None,
        }
    }

    fn user_home(&self) -> Result<UserHome, crate::Error> {
        UserHome::new(self.explicit_home.then(|| self.home.clone()))
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SwarmLaunch {
    /// Tool indexes, lead first. The task is typed in the lead's pane.
    pub(crate) roster: Vec<usize>,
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

fn validate_launch(roster: &[usize]) -> Result<(), crate::Error> {
    if roster.is_empty() {
        return Err("Pick at least one agent to launch a swarm.".into());
    }
    if roster.len() > langspan_core::MAX_SWARM {
        return Err(format!(
            "Pick at most {} agents to launch a swarm (currently {}).",
            langspan_core::MAX_SWARM,
            roster.len()
        )
        .into());
    }
    for &tool in roster {
        if !tool_can_launch(tool) {
            let name = onboarding::TOOLS.get(tool).map_or("This tool", |t| t.0);
            return Err(format!("{name} cannot launch in a swarm yet. Pick another tool.").into());
        }
    }
    Ok(())
}

impl SwarmLaunch {
    pub(crate) fn to_swarm_choice(&self) -> Option<crate::swarm::Choice> {
        validate_launch(&self.roster).ok()?;
        let mut hosts = self
            .roster
            .iter()
            .filter_map(|tool| SWARM_HOST_IDS.get(*tool).map(|host| (*host).to_owned()));
        let lead = hosts.next()?;
        Some(crate::swarm::Choice {
            lead,
            with: hosts.collect(),
        })
    }

    pub(crate) fn launch(
        &self,
        state_dir: &Path,
        workspace_id: &str,
        root: &Path,
        exe: &Path,
        size: (u16, u16),
    ) -> Result<crate::swarm::Launched, crate::Error> {
        validate_launch(&self.roster)?;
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
}

pub(crate) fn detect_hosts(home: &UserHome, state_dir: &Path) -> HostStatus {
    use crate::install::{grok, user_install::detect};
    let mut status = HostStatus::default();
    for tool in 0..5 {
        if let Some(vendor) = tool_vendor(tool) {
            let report = detect::inspect(vendor, home, state_dir);
            if let Some(slot) = status.detected.get_mut(tool) {
                *slot = report.present == Some(true);
            }
            if let Some(slot) = status.connected.get_mut(tool) {
                *slot = report.user_install == detect::UserInstall::Current;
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

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or(text).to_owned()
}

fn format_setup_error(error: &str, target: &SetupTarget) -> String {
    let home = target.home.to_string_lossy();
    let shortened = if !home.is_empty() {
        error.replace(home.as_ref(), "~")
    } else {
        error.to_owned()
    };
    first_line(&shortened)
}

fn write_json_hook_file<'a>(
    path: &Path,
    plan: impl Fn(Option<serde_json::Value>) -> Result<serde_json::Value, crate::Error> + 'a,
) -> Result<(), crate::Error> {
    let original = crate::fs::settings_file::read_bytes(path)?;
    let existing = crate::install::parse_json(path, original.as_deref())?;
    let planned = plan(existing.clone())?;
    if existing.as_ref() != Some(&planned) {
        let target_path = path.to_path_buf();
        let replan = move |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
            let existing = crate::install::parse_json(&target_path, now)?;
            let planned = plan(existing)?;
            crate::install::json_bytes(&planned)
        };
        crate::install::write_planned(path, original.as_deref(), &replan)?;
    }
    Ok(())
}

fn write_vendor_mcp(
    vendor: crate::install::Vendor,
    path: &Path,
    server: &crate::install::user_install::McpServer,
) -> Result<(), crate::Error> {
    use crate::install::{self, Vendor, user_install};
    let original = crate::fs::settings_file::read_bytes(path)?;
    match vendor {
        Vendor::ClaudeCode => {
            let existing = install::parse_json(path, original.as_deref())?.ok_or_else(|| {
                format!(
                    "{} does not exist yet; start Claude Code once, then connect again",
                    path.display()
                )
            })?;
            let planned = user_install::plan_claude(existing.clone(), Some(server))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if existing != planned {
                let target_path = path.to_path_buf();
                let server = server.clone();
                let replan = move |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
                    let existing = install::parse_json(&target_path, now)?.ok_or_else(|| {
                        format!(
                            "{} was removed while writing; nothing was changed",
                            target_path.display()
                        )
                    })?;
                    let planned = user_install::plan_claude(existing, Some(&server))
                        .map_err(|e| format!("{}: {e}", target_path.display()))?;
                    install::json_bytes(&planned)
                };
                install::write_planned(path, original.as_deref(), &replan)?;
            }
        }
        Vendor::Cursor | Vendor::Antigravity => {
            let plan_mcp = move |existing: Option<serde_json::Value>| {
                if vendor == Vendor::Antigravity {
                    user_install::plan_antigravity(existing, Some(server))
                } else {
                    user_install::plan_claude(
                        existing.unwrap_or_else(|| serde_json::json!({})),
                        Some(server),
                    )
                }
            };
            let existing = install::parse_mcp_json(vendor, path, original.as_deref())?;
            let planned =
                plan_mcp(existing.clone()).map_err(|e| format!("{}: {e}", path.display()))?;
            if existing.as_ref() != Some(&planned) {
                let target_path = path.to_path_buf();
                let server = server.clone();
                let replan = move |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
                    let existing = install::parse_mcp_json(vendor, &target_path, now)?;
                    let planned = if vendor == Vendor::Antigravity {
                        user_install::plan_antigravity(existing, Some(&server))
                    } else {
                        user_install::plan_claude(
                            existing.unwrap_or_else(|| serde_json::json!({})),
                            Some(&server),
                        )
                    }
                    .map_err(|e| format!("{}: {e}", target_path.display()))?;
                    install::json_bytes(&planned)
                };
                install::write_planned(path, original.as_deref(), &replan)?;
            }
        }
        Vendor::Codex => {
            let existing = install::parse_text(path, original.as_deref())?;
            let planned = user_install::plan_codex(existing.as_deref(), Some(server))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if existing.as_deref() != Some(planned.as_str()) {
                let target_path = path.to_path_buf();
                let server = server.clone();
                let replan = move |now: Option<&[u8]>| -> Result<Vec<u8>, crate::Error> {
                    let existing = install::parse_text(&target_path, now)?;
                    Ok(user_install::plan_codex(existing.as_deref(), Some(&server))
                        .map_err(|e| format!("{}: {e}", target_path.display()))?
                        .into_bytes())
                };
                install::write_planned(path, original.as_deref(), &replan)?;
            }
        }
        Vendor::Hermes => return Err("the Hermes agent is not supported in TUI setup".into()),
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn connect_tool_for_home(
    tool: usize,
    home: &UserHome,
    state_dir: &Path,
) -> Result<(), crate::Error> {
    let target = SetupTarget::for_home(home, state_dir);
    connect_tool(tool, &target)
}

fn connect_tool(tool: usize, target: &SetupTarget) -> Result<(), crate::Error> {
    let home = target.user_home()?;
    let state_dir = std::path::absolute(&target.state_dir)?;
    let executable = crate::install::installed_executable(&std::env::current_exe()?)?;
    let registration = crate::install::UserRegistration {
        executable: executable.clone(),
        state_dir: state_dir.clone(),
        share_prompt: true,
        presence: crate::install::Presence::default(),
        outline_reads: false,
        usage: false,
    };
    if let Some(vendor) = tool_vendor(tool) {
        let files = home.files(vendor);
        let reg = &registration;
        write_json_hook_file(&files.hooks, move |existing| {
            crate::install::plan_user_for(vendor, existing, Some(reg)).map_err(Into::into)
        })?;
        if vendor == crate::install::Vendor::ClaudeCode
            && let Some(dir) = crate::install::grok::home(&home.home, home.env_path("GROK_HOME"))
        {
            write_json_hook_file(&crate::install::grok::hooks_path(&dir), move |existing| {
                crate::install::grok::plan(existing, Some(reg))
            })?;
        }
        let server = crate::install::user_install::McpServer {
            executable,
            state_dir,
            hooked_host: None,
            accept_push: false,
        };
        write_vendor_mcp(vendor, &files.mcp, &server)?;
        return Ok(());
    }
    if tool == 2 {
        let dir = crate::install::grok::home(&home.home, home.env_path("GROK_HOME")).ok_or(
            "Grok Build configuration directory (~/.grok) is missing; start grok once, then connect again",
        )?;
        let reg = &registration;
        write_json_hook_file(&crate::install::grok::hooks_path(&dir), move |existing| {
            crate::install::grok::plan(existing, Some(reg))
        })?;
        return Ok(());
    }
    Err(format!("unknown tool index {tool}").into())
}

fn evaluate_coordinator_outcome(
    state_dir: &Path,
    outcome: crate::ipc::autostart::Outcome,
) -> Result<(), crate::Error> {
    match outcome {
        crate::ipc::autostart::Outcome::Running
        | crate::ipc::autostart::Outcome::Started { ready: true, .. } => Ok(()),
        crate::ipc::autostart::Outcome::Started { ready: false, .. } => {
            Err("coordinator did not accept connections within 5 seconds".into())
        }
        crate::ipc::autostart::Outcome::Skipped(reason) => {
            let final_probe = Instant::now() + Duration::from_millis(100);
            if crate::ipc::client::accepts(state_dir, final_probe) {
                return Ok(());
            }
            let detail = match reason {
                "disabled" => {
                    "coordinator autostart is disabled (LANGSPAN_AUTOSTART=off); start `langspan daemon` and try again"
                        .to_owned()
                }
                "service_installed" => {
                    "coordinator login service is installed but not accepting connections; start it or run `langspan doctor`"
                        .to_owned()
                }
                "another_caller_starting" => {
                    "another coordinator startup is in progress; coordinator did not accept connections in time"
                        .to_owned()
                }
                "started_recently" => {
                    "coordinator startup was skipped (started_recently) and is not accepting connections"
                        .to_owned()
                }
                "no_time_left" => "coordinator did not accept connections in time".to_owned(),
                other => {
                    format!("coordinator startup skipped ({other}) and is not accepting connections")
                }
            };
            Err(detail.into())
        }
        crate::ipc::autostart::Outcome::Failed(error) => {
            Err(format!("coordinator could not start: {error}").into())
        }
    }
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
            evaluate_coordinator_outcome(&state_dir, outcome)?;
        }
    }
    Ok(())
}

enum SetupUpdate {
    Installed(usize),
    Verified(usize),
    Failed(String),
}

#[derive(Clone)]
struct SetupRunner {
    rx: Arc<Mutex<mpsc::Receiver<SetupUpdate>>>,
    cancel: Arc<AtomicBool>,
}

impl SetupRunner {
    fn spawn(chosen: Vec<usize>, target: SetupTarget) -> Result<Self, crate::Error> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("langspan-tui-setup".into())
            .spawn(move || {
                for tool in chosen {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    if let Err(error) = connect_tool(tool, &target) {
                        let _ = tx.send(SetupUpdate::Failed(format_setup_error(
                            &error.to_string(),
                            &target,
                        )));
                        return;
                    }
                    if tx.send(SetupUpdate::Installed(tool)).is_err() {
                        return;
                    }
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    if let Err(error) = verify_tool(tool, &target) {
                        let _ = tx.send(SetupUpdate::Failed(format_setup_error(
                            &error.to_string(),
                            &target,
                        )));
                        return;
                    }
                    if tx.send(SetupUpdate::Verified(tool)).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self {
            rx: Arc::new(Mutex::new(rx)),
            cancel,
        })
    }

    fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

enum LaunchOutcome {
    Done,
    Failed(String),
}

#[derive(Clone)]
struct LaunchRunner {
    rx: Arc<Mutex<mpsc::Receiver<LaunchOutcome>>>,
}

impl LaunchRunner {
    fn spawn(launch: SwarmLaunch, target: SetupTarget) -> Result<Self, crate::Error> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("langspan-tui-launch".into())
            .spawn(move || {
                let outcome = match run_real_launch(&launch, &target) {
                    Ok(()) => LaunchOutcome::Done,
                    Err(error) => LaunchOutcome::Failed(first_line(&error.to_string())),
                };
                let _ = tx.send(outcome);
            })?;
        Ok(Self {
            rx: Arc::new(Mutex::new(rx)),
        })
    }
}

fn run_real_launch(launch: &SwarmLaunch, target: &SetupTarget) -> Result<(), crate::Error> {
    let config = match &target.launch_cwd {
        Some(cwd) => crate::hook_workspace::resolve_swarm_workspace_at(&target.state_dir, cwd)?,
        None => crate::hook_workspace::resolve_swarm_workspace(&target.state_dir)?,
    };
    if let Some(start) = &target.launch_start {
        return start(
            launch,
            &target.state_dir,
            &config.workspace_id,
            &config.root,
        );
    }
    let exe = std::env::current_exe()?;
    let size = crossterm::terminal::size().unwrap_or((80, 24));
    launch.launch(
        &target.state_dir,
        &config.workspace_id,
        &config.root,
        &exe,
        size,
    )?;
    Ok(())
}

#[derive(Clone, Default)]
pub struct Wiring {
    pub(crate) setup_target: Option<SetupTarget>,
    setup_runner: Option<SetupRunner>,
    launch_runner: Option<LaunchRunner>,
    launcher: Option<SwarmLaunchFn>,
    pub(crate) launch_error: Option<String>,
    pub(crate) last_launch: Option<SwarmLaunch>,
    pub(crate) focus: Option<FocusTarget>,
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
    pub unavailable: bool,
    pub onboarding: Option<onboarding::Onboarding>,
    pub new_swarm: Option<new_swarm::NewSwarm>,
    pub connected: [bool; 5],
    pub setup_error: Option<String>,
    pub wiring: Wiring,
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
            unavailable: false,
            onboarding: None,
            new_swarm: None,
            connected: [true; 5],
            setup_error: None,
            wiring: Wiring::default(),
        }
    }
}

impl App {
    pub fn from_env() -> Self {
        let no_animation = std::env::var("LANGSPAN_NO_ANIMATION").ok();
        let no_color = std::env::var("NO_COLOR").ok();
        Self::from_env_with(
            no_animation.as_deref(),
            no_color.as_deref(),
            UserHome::new(None),
        )
    }

    pub(crate) fn from_env_with(
        no_animation: Option<&str>,
        no_color: Option<&str>,
        home: Result<UserHome, crate::Error>,
    ) -> Self {
        let mut app = Self::with_env(no_animation, no_color);
        match home {
            Ok(home) => {
                let state_dir = home.state_dir(None);
                app.with_home(&home, &state_dir)
            }
            Err(error) => {
                app.connected = [false; 5];
                app.onboarding = Some(onboarding::Onboarding::new([false; 5]));
                app.wiring.setup_target = None;
                app.setup_error = Some(format!(
                    "could not detect installed tools: {}",
                    first_line(&error.to_string())
                ));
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
        let no_animation = std::env::var("LANGSPAN_NO_ANIMATION").ok();
        let no_color = std::env::var("NO_COLOR").ok();
        let mut app = Self::with_env(no_animation.as_deref(), no_color.as_deref());
        app.fixtures = vec![fixtures::fixture("workspace", 0, 0, 0, Vec::new())];
        app.fixture = 0;
        app.set_live(live);
        app
    }

    pub(crate) fn set_live(&mut self, live: Option<(StateSummary, Vec<Worker>)>) {
        let selected_key = self
            .visible()
            .get(self.selection)
            .and_then(|&id| self.data().workers.get(id))
            .and_then(|w| w.live.session_id.clone());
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
                let visible = self.visible();
                self.selection = selected_key
                    .as_deref()
                    .and_then(|key| {
                        visible.iter().position(|&id| {
                            self.data()
                                .workers
                                .get(id)
                                .and_then(|w| w.live.session_id.as_deref())
                                == Some(key)
                        })
                    })
                    .unwrap_or_else(|| self.selection.min(visible.len().saturating_sub(1)));
                if visible.is_empty() {
                    self.expanded = false;
                    self.detail_scroll = 0;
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
                self.selection = 0;
                self.expanded = false;
                self.detail_scroll = 0;
            }
        }
    }

    pub(crate) fn with_hosts(mut self, status: HostStatus) -> Self {
        self.cancel_setup();
        self.connected = status.connected;
        self.onboarding = if status.connected.iter().any(|&ready| ready) {
            None
        } else {
            Some(onboarding::Onboarding::new(status.detected))
        };
        self.setup_error = None;
        self
    }

    pub(crate) fn with_home(mut self, home: &UserHome, state_dir: &Path) -> Self {
        let status = detect_hosts(home, state_dir);
        self.wiring.setup_target = Some(SetupTarget::for_home(home, state_dir));
        self.with_hosts(status)
    }

    #[cfg(test)]
    pub(crate) fn without_coordinator(mut self) -> Self {
        if let Some(target) = self.wiring.setup_target.as_mut() {
            target.start_coordinator = false;
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with_coordinator_probe(mut self, probe: CoordinatorProbe) -> Self {
        if let Some(target) = self.wiring.setup_target.as_mut() {
            target.coordinator_probe = Some(probe);
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with_verify_hook(mut self, hook: VerifyHook) -> Self {
        if let Some(target) = self.wiring.setup_target.as_mut() {
            target.verify_hook = Some(hook);
        }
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
    pub(crate) fn launch_in_flight(&self) -> bool {
        self.wiring.launch_runner.is_some()
    }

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
        ids.sort_by_key(|&i| (workers.get(i).map_or(u8::MAX, |w| w.priority()), i));
        ids
    }

    pub(crate) fn take_focus(&mut self) -> Option<FocusTarget> {
        self.wiring.focus.take()
    }

    fn cancel_setup(&mut self) {
        if let Some(runner) = self.wiring.setup_runner.take() {
            runner.cancel();
        }
    }

    fn start_onboarding_connect(&mut self, chosen: &[usize]) {
        self.cancel_setup();
        self.setup_error = None;
        let Some(target) = self.wiring.setup_target.clone() else {
            self.setup_error = Some("setup target is not configured".into());
            return;
        };
        match SetupRunner::spawn(chosen.to_vec(), target) {
            Ok(runner) => self.wiring.setup_runner = Some(runner),
            Err(error) => self.setup_error = Some(first_line(&error.to_string())),
        }
    }

    fn poll_setup(&mut self) {
        let Some(runner) = self.wiring.setup_runner.clone() else {
            return;
        };
        if self
            .onboarding
            .as_ref()
            .is_none_or(|setup| setup.phase != onboarding::Phase::Connecting)
        {
            self.cancel_setup();
            return;
        }
        let mut disconnected = false;
        let mut updates = Vec::new();
        if let Ok(rx) = runner.rx.lock() {
            loop {
                match rx.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for update in updates {
            match update {
                SetupUpdate::Installed(tool) => {
                    if let Some(setup) = self.onboarding.as_mut() {
                        setup.confirm(tool);
                    }
                }
                SetupUpdate::Verified(tool) => {
                    if let Some(slot) = self.connected.get_mut(tool) {
                        *slot = true;
                    }
                    if let Some(setup) = self.onboarding.as_mut() {
                        setup.confirm(tool);
                    }
                }
                SetupUpdate::Failed(error) => {
                    self.setup_error = Some(error);
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            self.cancel_setup();
        }
    }

    fn poll_launch(&mut self) {
        let Some(runner) = self.wiring.launch_runner.clone() else {
            return;
        };
        let mut done = false;
        if let Ok(rx) = runner.rx.lock() {
            match rx.try_recv() {
                Ok(LaunchOutcome::Done) => done = true,
                Ok(LaunchOutcome::Failed(error)) => {
                    self.wiring.launch_error = Some(error);
                    done = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => done = true,
            }
        }
        if done {
            self.wiring.launch_runner = None;
        }
    }

    fn submit_launch(&mut self, launch: SwarmLaunch) {
        self.wiring.last_launch = Some(launch.clone());
        if let Some(launcher) = self.wiring.launcher.clone() {
            if let Err(error) = launcher(&launch) {
                self.wiring.launch_error = Some(first_line(&error.to_string()));
            }
            return;
        }
        if let Some(target) = self.wiring.setup_target.clone() {
            match LaunchRunner::spawn(launch, target) {
                Ok(runner) => self.wiring.launch_runner = Some(runner),
                Err(error) => self.wiring.launch_error = Some(first_line(&error.to_string())),
            }
        }
    }

    pub fn on_tick(&mut self) {
        self.motion.on_tick();
        if self.motion.animate
            && let Some(setup) = self.onboarding.as_mut()
        {
            setup.on_tick();
        }
        self.poll_setup();
        self.poll_launch();
    }

    fn handle_onboarding_key(&mut self, key: KeyCode) {
        let Some(setup) = self.onboarding.as_mut() else {
            return;
        };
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
                self.cancel_setup();
                self.setup_error = None;
                self.layout = 0;
            }
            onboarding::Outcome::Stay => {
                if start_connecting {
                    self.start_onboarding_connect(&chosen);
                }
            }
        }
    }

    fn handle_new_swarm_key(&mut self, key: KeyCode) {
        let Some(dialog) = self.new_swarm.as_mut() else {
            return;
        };
        match dialog.key(key) {
            new_swarm::Choice::Stay => {
                let empty = self
                    .new_swarm
                    .as_ref()
                    .is_some_and(|dialog| dialog.roster.is_empty());
                if key == KeyCode::Enter && empty {
                    self.wiring.launch_error = Some("Connect an AI tool first.".into());
                } else if !matches!(key, KeyCode::Enter) {
                    self.wiring.launch_error = None;
                }
            }
            new_swarm::Choice::Cancel => {
                self.new_swarm = None;
                self.wiring.launch_error = None;
            }
            new_swarm::Choice::Launch => {
                let roster = dialog.roster.clone();
                if let Err(error) = validate_launch(&roster) {
                    self.wiring.launch_error = Some(first_line(&error.to_string()));
                    return;
                }
                self.wiring.launch_error = None;
                self.new_swarm = None;
                self.submit_launch(SwarmLaunch { roster });
            }
        }
    }

    pub(crate) fn focus_waiting(&self) -> Option<FocusTarget> {
        let workers = &self.data().workers;
        workers
            .iter()
            .filter(|worker| worker.state.bucket() == Bucket::NeedsYou)
            .find_map(Worker::focus_target)
    }

    pub fn handle_key(&mut self, key: KeyCode) -> bool {
        if self.onboarding.is_some() {
            self.handle_onboarding_key(key);
            return false;
        }
        if self.new_swarm.is_some() {
            self.handle_new_swarm_key(key);
            return false;
        }
        if key == KeyCode::Char('?') {
            self.help = !self.help;
            return false;
        }
        if self.help {
            if matches!(key, KeyCode::Esc | KeyCode::Char('?')) {
                self.help = false;
            }
            return key == KeyCode::Char('q');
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
                let launchable = launchable_connected(self.connected);
                let cursor_only = !launchable.iter().any(|&on| on)
                    && self.connected.get(4).copied().unwrap_or(false);
                self.wiring.launch_error = if cursor_only {
                    Some(
                        "Cursor cannot launch in a swarm yet. Connect Claude Code, Codex, Grok Build, or Antigravity."
                            .into(),
                    )
                } else {
                    None
                };
                self.new_swarm = Some(new_swarm::NewSwarm::new(launchable));
                return false;
            }
            KeyCode::Char('w') => {
                if let Some(target) = self.focus_waiting() {
                    self.wiring.focus = Some(target);
                } else if let Some(pos) = self
                    .data()
                    .workers
                    .iter()
                    .position(|worker| worker.state.bucket() == Bucket::NeedsYou)
                {
                    if let Some(index) = old.iter().position(|id| *id == pos) {
                        self.selection = index;
                    }
                    self.expanded = matches!(1, 1);
                }
                return matches!(0, 1);
            }
            KeyCode::Char(digit @ '1'..='2') => {
                self.layout = digit as usize - '1' as usize;
                self.expanded = false;
            }
            KeyCode::Char('s') => self.show_hidden = !self.show_hidden,
            KeyCode::Enter => {
                if let Some(worker) = selected.and_then(|id| self.data().workers.get(id))
                    && let Some(target) = worker.focus_target()
                {
                    self.wiring.focus = Some(target);
                    return matches!(0, 1);
                }
                self.expanded = selected.is_some() && !self.expanded;
            }
            KeyCode::Esc => {
                self.expanded = false;
                self.wiring.launch_error = None;
            }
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
