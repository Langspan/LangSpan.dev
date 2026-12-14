use std::sync::LazyLock;

use crossterm::event::KeyCode;
use langspan_core::StateSummary;
use ratatui::style::Color;

use super::{
    fixtures,
    motion::{Motion, Palette},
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
        }
    }
}

impl App {
    pub fn from_env() -> Self {
        let no_animation = std::env::var("LANGSPAN_NO_ANIMATION").ok();
        let no_color = std::env::var("NO_COLOR").ok();
        Self::with_env(no_animation.as_deref(), no_color.as_deref())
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
        let mut app = Self::from_env();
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
                let updated = fixtures::fixture_with_summary("workspace", summary, workers);
                if let Some(slot) = self.fixtures.first_mut() {
                    *slot = updated;
                } else {
                    self.fixtures.push(updated);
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
    }

    pub fn handle_key(&mut self, key: KeyCode) -> bool {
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
            if self.fixtures.len() > 1 {
                self.summary = None;
                self.unavailable = false;
            }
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
