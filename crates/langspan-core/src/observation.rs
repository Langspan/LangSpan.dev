//! Observation: disk, branch, Git, scans, checkouts and uncoordinated
//! changes. Their record types and rules, and the `decide_checked` and
//! `apply` arms of their commands and events, which call these functions.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TouchedPath {
    pub path: String,
    pub at_ms: u64,
}

impl Observation {
    pub(crate) fn is_unadmitted_edit(&self) -> bool {
        self.tool != SHELL_TOOL
            && self.result == ToolResult::Succeeded
            && !self.paths.is_empty()
            && self.lease_relation == LeaseRelation::NotAdmitted
    }
}

/// One disk fact. `before: None` means no prior baseline, not a created file.
/// Related operation IDs are unverified correlations, never causal attribution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DiskObservation {
    pub observation_id: String,
    pub workspace_id: String,
    pub path: String,
    pub before: Option<FileState>,
    pub after: FileState,
    pub related_operation_ids: Vec<String>,
    pub observed_at_ms: u64,
    pub generation: u64,
}

/// A local ref fact. Both OIDs are absent for an unborn HEAD or missing branch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BranchObservation {
    pub observation_id: String,
    pub workspace_id: String,
    pub branch_ref: String,
    pub head_oid: Option<String>,
    pub tree_oid: Option<String>,
    pub observed_at_ms: u64,
    pub generation: u64,
}

/// A branch's head commit and its tree, which exist together or not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchTip<'a> {
    pub head_oid: &'a str,
    pub tree_oid: &'a str,
}

impl BranchObservation {
    /// The tip the flat `head_oid` and `tree_oid` wire fields describe: `None`
    /// for an absent or unborn reference, an error when only one is present.
    pub fn tip(&self) -> Result<Option<BranchTip<'_>>, CoreError> {
        match (&self.head_oid, &self.tree_oid) {
            (Some(head_oid), Some(tree_oid)) => Ok(Some(BranchTip { head_oid, tree_oid })),
            (None, None) => Ok(None),
            _ => Err(error(
                "invalid_branch_oids",
                "Supply head and tree together; omit both only for an absent or unborn reference",
            )),
        }
    }
}

/// Bounded metadata for the store's most recent completed workspace scan. A
/// missing summary means no baseline, distinct from a scan with zero files.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanSummary {
    pub workspace_id: String,
    pub observed_at_ms: u64,
    pub generation: u64,
    pub file_count: u64,
    pub branch_count: u64,
    pub head_oid: Option<String>,
    pub branch_ref: Option<String>,
    /// What the scan did not version. Absent when it versioned every file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<ScanCoverage>,
}

/// Paths listed in a workspace that its last completed scan did not
/// version, by reason. A scan is partial when `omitted` or `too_large` is
/// above zero: some working files of the checkout itself were not read.
/// Submodules and skip-worktree entries are outside the working tree the
/// scan reads, by design; they are counted, never read.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ScanCoverage {
    /// Not read yet: a scan reads for a bounded time, and the next goes on.
    /// Files Git reports as changed are versioned before any clean file.
    pub omitted: u64,
    /// Over the per-file bound: listed, not versioned.
    pub too_large: u64,
    /// The first `COVERAGE_PATHS` of them, in path order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub too_large_paths: Vec<String>,
    /// Gitlinks: recorded as present, never read into.
    pub submodules: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub submodule_paths: Vec<String>,
    /// Entries outside a sparse checkout: not in the working tree, and not
    /// reported as deleted.
    pub skip_worktree: u64,
    /// Could not be read, or has a hard link or a name that is no file key:
    /// listed, not versioned. A name that is no file key is counted only.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub unreadable: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable_paths: Vec<String>,
}

/// Paths a coverage record names per reason, at most.
pub const COVERAGE_PATHS: usize = 8;

impl ScanCoverage {
    /// True when some working files of the checkout were not versioned.
    pub fn is_partial(&self) -> bool {
        self.omitted > 0 || self.too_large > 0 || self.unreadable > 0
    }
}

/// The repository and branch a physical workspace was last observed on. The
/// repository identity groups linked worktrees; it never merges their
/// admission domains.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceGit {
    pub workspace_id: String,
    pub repository_id: String,
    pub branch_ref: Option<String>,
}

/// The observer could not complete a scan of a workspace. Until one
/// completes, disk facts, check staleness marks and the index are as of the
/// last complete scan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScanFailure {
    pub workspace_id: String,
    pub detail: String,
    pub at_ms: u64,
    pub generation: u64,
}

/// The longest line an adapter renders for an uncoordinated change, before
/// its ellipsis. A briefing that carries one takes this line, plus its
/// ellipsis and newline, out of `MESSAGE_BRIEF_BYTES`: both are delivered
/// once, so every message and withdrawal selected beside it must still be
/// shown.
pub const UNCOORDINATED_LINE_LIMIT: usize = 700;

pub const SPARE_KNOWN: usize = 128;
/// Checkout changes kept per workspace once no briefing can name them.
const SPARE_CHECKOUTS: usize = 4;

/// Host names one host check may report.
pub const MAX_HOSTS: usize = 16;

/// An agent host whose configuration directory exists on this machine but
/// which no LangSpan install covers: no user-level install, and no project
/// install in a registered workspace. Only its name is kept; what the owner
/// can run is derived from it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UninstalledHost {
    pub host: String,
    /// When the daemon first saw it so, by its own clock.
    pub at_ms: u64,
    pub generation: u64,
}

/// The checkout of one physical workspace changed under the sessions in it:
/// its branch changed, its HEAD moved and files changed with it, or several
/// changed files went back to their committed version at once (`git
/// checkout`, `switch`, `reset --hard`, `stash`, `pull`). Built from the
/// scan's branch observation. Who did it is not known, unless a session's
/// shell command explains it (`CheckoutRun`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckoutChange {
    pub change_id: String,
    pub workspace_id: String,
    pub from_branch: Option<String>,
    pub to_branch: Option<String>,
    pub from_head: Option<String>,
    pub to_head: Option<String>,
    /// Files whose content changed in the same scan.
    pub files: u32,
    pub at_ms: u64,
    pub generation: u64,
}

/// Uncoordinated changes kept per workspace once no briefing can name them.
const SPARE_UNCOORDINATED: usize = 4;
/// Changed files one uncoordinated change keeps, at most.
pub const MAX_UNCOORDINATED_FILES: usize = 8;
/// Codex sessions one uncoordinated change names, at most.
pub const MAX_UNCOORDINATED_SESSIONS: usize = 2;
/// The host name that starts a Codex session's ID (`codex.<host session>`).
pub const CODEX_HOST: &str = "codex";
/// The host names that start the other hooked hosts' session IDs.
pub const CLAUDE_CODE_HOST: &str = "claude-code";
pub const ANTIGRAVITY_HOST: &str = "antigravity";
pub(crate) const GROK_HOST: &str = "grok";
/// The tool name of a shell call on every host, as the hooks record it.
pub const SHELL_TOOL: &str = "Bash";

/// Files a scan saw change in one physical workspace that no session of it
/// reported, while Codex sessions are registered there (issue #129). Codex
/// trusts project hooks by the exact path of their file, so a session resumed
/// under another path for the same directory runs none of them. The sessions
/// named are the likely cause, not a proven author: a hand edit looks the same.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UncoordinatedChange {
    pub change_id: String,
    pub workspace_id: String,
    /// The Codex sessions registered here, most recently active first.
    pub sessions: Vec<String>,
    /// The versions the scan saw, sorted by path.
    pub files: Vec<ObservedFile>,
    /// How many more there were.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub more: u64,
    pub at_ms: u64,
    pub generation: u64,
    /// Sessions this change was delivered to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delivered: Vec<String>,
}

/// An uncoordinated change as one session's briefing carries it: the files
/// still at a version no session has reported.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UncoordinatedNotice {
    pub sessions: Vec<String>,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub more: u64,
    pub age_ms: u64,
}

/// A checkout change as one session's briefing carries it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckoutNotice {
    pub from_branch: Option<String>,
    pub to_branch: Option<String>,
    pub from_head: Option<String>,
    pub to_head: Option<String>,
    pub files: u32,
    pub age_ms: u64,
    /// The other session whose shell command explains the change, when one
    /// does (`CheckoutRun`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_session: Option<String>,
    /// That command's line, redacted and capped by its hook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// Shell runs that moved a checkout, kept per workspace.
pub const MAX_CHECKOUT_RUNS: usize = 8;
/// A checkout change first observed up to this long after a run finished,
/// at the state the run left, is the run's: the observer scans every few
/// seconds and may see the change only after the run's hook reported it.
pub const CHECKOUT_RUN_GRACE_MS: u64 = 60_000;
/// The longest a checkout run is taken to have run: a shell call's
/// supported lifetime, two hours.
pub const MAX_CHECKOUT_RUN_MS: u64 = 2 * 60 * 60 * 1000;
/// The command text a checkout run keeps, at most, in bytes.
pub const MAX_CHECKOUT_COMMAND_BYTES: usize = 256;

/// One session's shell command ran a Git operation that changes the
/// checkout (`git merge`, `pull`, `rebase`, `reset`, `checkout`, `switch`,
/// `stash` and the like) and the checkout changed while it ran: reported by
/// that session's post-tool hook. A checkout change it explains is not news
/// to that session, and other sessions are told whose command it was.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckoutRun {
    pub run_id: String,
    pub workspace_id: String,
    pub session_id: String,
    /// The command line, redacted and capped by the hook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The checkout the command left.
    pub to_branch: Option<String>,
    pub to_head: Option<String>,
    /// When the command started and finished on the daemon's clock, placed
    /// back from the report's arrival by the durations its hook measured
    /// (never after the arrival), whenever it is reported.
    pub started_ms: u64,
    pub finished_ms: u64,
    pub generation: u64,
    /// The command changed no file's content: it moved HEAD or the branch
    /// only, as a commit does. Absent from an earlier record.
    #[serde(default, skip_serializing_if = "is_false")]
    pub files_unchanged: bool,
}

impl CheckoutRun {
    /// Whether this run explains `change`: observed while the command ran,
    /// or the first change observed after it finished, within
    /// `CHECKOUT_RUN_GRACE_MS`, at the checkout the command left, unless a
    /// change while it ran already showed that checkout or the command
    /// changed no file and the change left branch and HEAD in place.
    /// `changes` are the workspace's changes, to find the first.
    pub(crate) fn explains(&self, change: &CheckoutChange, changes: &[CheckoutChange]) -> bool {
        if change.workspace_id != self.workspace_id
            || change.generation != self.generation
            || change.at_ms < self.started_ms
        {
            return false;
        }
        if change.at_ms <= self.finished_ms {
            return true;
        }
        let left = |other: &CheckoutChange| {
            other.to_head == self.to_head && other.to_branch == self.to_branch
        };
        let moved = change.from_head != change.to_head || change.from_branch != change.to_branch;
        change.at_ms <= self.finished_ms.saturating_add(CHECKOUT_RUN_GRACE_MS)
            && left(change)
            && (moved || !self.files_unchanged)
            && !changes.iter().any(|other| {
                other.change_id != change.change_id
                    && other.workspace_id == self.workspace_id
                    && other.generation == self.generation
                    && other.at_ms < change.at_ms
                    && (other.at_ms > self.finished_ms
                        || (other.at_ms >= self.started_ms && left(other)))
            })
    }
}

fn leased<'a>(state: &'a State, workspace: &str, now_ms: u64) -> BTreeSet<&'a str> {
    let held = state
        .leases
        .values()
        .filter(|lease| lease.workspace_id == workspace && live_lease(state, lease, now_ms));
    held.flat_map(|lease| lease.paths.iter().map(String::as_str))
        .collect()
}

fn known_versions<'a>(
    state: &'a State,
    workspace: &'a str,
) -> impl Iterator<Item = &'a KnownVersion> {
    state
        .sessions
        .values()
        .filter(move |session| session.workspace_id == workspace)
        .filter_map(|session| state.activity.get(&session.session_id))
        .flat_map(|activity| &activity.known)
}

/// Whether a session of this workspace reported reading or writing the file
/// at this version.
fn explained(state: &State, workspace: &str, file: &ObservedFile) -> bool {
    known_versions(state, workspace).any(|k| k.path == file.path && k.state == file.state)
}

/// The Codex sessions registered in this workspace in this generation, most
/// recently active first. An ended or exited one is kept: Codex reports no
/// session end, and a resumed session is a new process.
fn codex_sessions(state: &State, workspace: &str) -> Vec<String> {
    let mut sessions: Vec<(u64, &str)> = state
        .sessions
        .values()
        .filter(|s| {
            s.workspace_id == workspace
                && s.generation == state.generation
                && s.session_id
                    .split_once('.')
                    .is_some_and(|(host, _)| host == CODEX_HOST)
        })
        .map(|s| {
            let last = state
                .activity
                .get(&s.session_id)
                .filter(|a| a.generation == state.generation)
                .map_or(0, |a| a.last_ms);
            (last, s.session_id.as_str())
        })
        .collect();
    sessions.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    sessions.into_iter().map(|(_, id)| id.to_owned()).collect()
}

/// The files of an uncoordinated change that are still at a version no
/// session of its workspace reported: a report arriving after the scan
/// explains the rest.
fn still_unexplained(state: &State, change: &UncoordinatedChange) -> Vec<String> {
    change
        .files
        .iter()
        .filter(|file| !explained(state, &change.workspace_id, file))
        .map(|file| file.path.clone())
        .collect()
}

/// This workspace's uncoordinated changes of this generation, within the
/// briefing horizon, with a file still unexplained. Newest first.
fn held_uncoordinated<'a>(
    state: &'a State,
    workspace: &str,
    now_ms: u64,
) -> impl Iterator<Item = &'a UncoordinatedChange> {
    state
        .uncoordinated
        .get(workspace)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(move |change| {
            change.generation == state.generation
                && now_ms.saturating_sub(change.at_ms) <= BRIEF_HORIZON_MS
                && !still_unexplained(state, change).is_empty()
        })
}

/// The uncoordinated change owed to this session's next briefing, the
/// newest, with the notice it carries: one always fits the rendered text, and
/// each is delivered once, so the rest follow at the next briefings.
pub(crate) fn uncoordinated_owed<'a>(
    state: &'a State,
    session_id: &'a str,
    now_ms: u64,
) -> impl Iterator<Item = (&'a UncoordinatedChange, UncoordinatedNotice)> {
    let workspace = state
        .sessions
        .get(session_id)
        .map_or("", |session| session.workspace_id.as_str());
    held_uncoordinated(state, workspace, now_ms)
        .filter(move |change| !change.delivered.iter().any(|held| held == session_id))
        .take(1)
        .map(move |change| {
            (
                change,
                UncoordinatedNotice {
                    sessions: change.sessions.clone(),
                    paths: still_unexplained(state, change),
                    more: change.more,
                    age_ms: now_ms.saturating_sub(change.at_ms),
                },
            )
        })
}

fn validate_uncoordinated(state: &State, change: &UncoordinatedChange) -> Result<(), CoreError> {
    validate_fact_header(
        state,
        &change.change_id,
        &change.workspace_id,
        change.generation,
    )?;
    ensure(
        !change.files.is_empty()
            && change.files.len() <= MAX_UNCOORDINATED_FILES
            && normalized_files(&change.files)? == change.files
            && !change.sessions.is_empty()
            && change.sessions.len() <= MAX_UNCOORDINATED_SESSIONS
            && change.sessions.iter().all(|session| {
                state
                    .sessions
                    .get(session)
                    .is_some_and(|known| known.workspace_id == change.workspace_id)
            }),
        "invalid_event",
        &format!(
            "An uncoordinated change names 1 to {MAX_UNCOORDINATED_FILES} sorted, unique files and 1 to {MAX_UNCOORDINATED_SESSIONS} sessions of its workspace"
        ),
    )
}

pub(crate) fn ensure(ok: bool, code: &str, message: &str) -> Result<(), CoreError> {
    ok.then_some(()).ok_or_else(|| error(code, message))
}

/// Whether `reference` is a valid `refs/heads/` branch name within size and
/// character bounds.
pub(crate) fn is_branch_ref(reference: &str) -> bool {
    reference.len() <= 512
        && !reference.chars().any(char::is_control)
        && reference
            .strip_prefix("refs/heads/")
            .is_some_and(|name| !name.is_empty())
}

fn validate_workspace_git(state: &State, git: &WorkspaceGit) -> Result<(), CoreError> {
    validate_id(&git.workspace_id, "workspace ID")?;
    validate_id(&git.repository_id, "repository ID")?;
    ensure(
        state.workspaces.contains_key(&git.workspace_id),
        "workspace_not_found",
        "Register the workspace before recording its repository",
    )?;
    ensure(
        git.branch_ref.as_deref().is_none_or(is_branch_ref),
        "invalid_branch_ref",
        "A workspace branch is a nonempty refs/heads/ name, at most 512 bytes without control characters",
    )
}

#[allow(clippy::too_many_arguments, clippy::ptr_arg)]
pub(crate) fn decide_observe_disk(
    state: &State,
    workspace_id: &String,
    path: &String,
    before: &Option<FileState>,
    after: &FileState,
    related_operation_ids: &Vec<String>,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let observation = DiskObservation {
        observation_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        path: path.clone(),
        before: before.clone(),
        after: after.clone(),
        related_operation_ids: normalized_related_ids(related_operation_ids)?,
        observed_at_ms: now_ms,
        generation: state.generation,
    };
    validate_disk_observation(state, &observation)?;
    Ok(Decision {
        events: vec![Event::DiskObserved {
            observation: observation.clone(),
        }],
        outcome: Outcome::DiskObserved { observation },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_observe_branch(
    state: &State,
    workspace_id: &String,
    branch_ref: &String,
    head_oid: &Option<String>,
    tree_oid: &Option<String>,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let observation = BranchObservation {
        observation_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        branch_ref: branch_ref.clone(),
        head_oid: head_oid.clone(),
        tree_oid: tree_oid.clone(),
        observed_at_ms: now_ms,
        generation: state.generation,
    };
    validate_branch_observation(state, &observation)?;
    Ok(Decision {
        events: vec![Event::BranchObserved {
            observation: observation.clone(),
        }],
        outcome: Outcome::BranchObserved { observation },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_observe_workspace_git(
    state: &State,
    workspace_id: &String,
    repository_id: &String,
    branch_ref: &Option<String>,
) -> Result<Decision, CoreError> {
    let git = WorkspaceGit {
        workspace_id: workspace_id.clone(),
        repository_id: repository_id.clone(),
        branch_ref: branch_ref.clone(),
    };
    validate_workspace_git(state, &git)?;
    let events = (state.workspace_git.get(workspace_id) != Some(&git))
        .then(|| Event::WorkspaceGitObserved { git: git.clone() })
        .into_iter()
        .collect();
    Ok(Decision {
        events,
        outcome: Outcome::WorkspaceGit { git },
    })
}

pub(crate) fn decide_observe_scan(
    state: &State,
    workspace_id: &String,
    failure: &Option<String>,
    coverage: &Option<ScanCoverage>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    let held = state.scan_failures.get(workspace_id);
    let mut events = Vec::new();
    if let Some(detail) = failure {
        let detail: String = detail
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(200)
            .collect();
        if !held.is_some_and(|h| h.detail == detail && h.generation == state.generation) {
            events.push(Event::ScanFailed {
                failure: ScanFailure {
                    workspace_id: workspace_id.clone(),
                    detail,
                    at_ms: now_ms,
                    generation: state.generation,
                },
            });
        }
    } else {
        if held.is_some() {
            events.push(Event::ScanRecovered {
                workspace_id: workspace_id.clone(),
            });
        }
        let coverage = coverage.clone().filter(|c| c != &ScanCoverage::default());
        if let Some(c) = &coverage {
            validate_coverage(c)?;
        }
        if state.scan_coverage.get(workspace_id) != coverage.as_ref() {
            events.push(Event::ScanCoverageObserved {
                workspace_id: workspace_id.clone(),
                coverage,
            });
        }
    }
    Ok(Decision {
        events,
        outcome: Outcome::ScanObserved {
            workspace_id: workspace_id.clone(),
            failed: failure.is_some(),
        },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_observe_hosts(
    state: &State,
    not_installed: &Vec<String>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    if not_installed.len() > MAX_HOSTS {
        return Err(error(
            "invalid_hosts",
            &format!("a host check names at most {MAX_HOSTS} hosts"),
        ));
    }
    let now_missing: BTreeSet<&str> = not_installed.iter().map(String::as_str).collect();
    if now_missing.len() != not_installed.len() {
        return Err(error("invalid_hosts", "a host is named more than once"));
    }
    for host in &now_missing {
        validate_host_name(host)?;
    }
    let mut events: Vec<Event> = state
        .uninstalled_hosts
        .keys()
        .filter(|host| !now_missing.contains(host.as_str()))
        .map(|host| Event::HostCleared { host: host.clone() })
        .collect();
    events.extend(
        now_missing
            .iter()
            .filter(|host| !state.uninstalled_hosts.contains_key(**host))
            .map(|host| Event::HostNotInstalled {
                host: UninstalledHost {
                    host: (*host).into(),
                    at_ms: now_ms,
                    generation: state.generation,
                },
            }),
    );
    Ok(Decision {
        events,
        outcome: Outcome::HostsObserved {
            not_installed: now_missing.iter().map(|host| (*host).into()).collect(),
        },
    })
}

#[allow(clippy::too_many_arguments, clippy::ptr_arg)]
pub(crate) fn decide_observe_checkout(
    state: &State,
    workspace_id: &String,
    from_branch: &Option<String>,
    to_branch: &Option<String>,
    from_head: &Option<String>,
    to_head: &Option<String>,
    files: &u32,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let change = CheckoutChange {
        change_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        from_branch: from_branch.clone(),
        to_branch: to_branch.clone(),
        from_head: from_head.clone(),
        to_head: to_head.clone(),
        files: *files,
        at_ms: now_ms,
        generation: state.generation,
    };
    validate_checkout(state, &change)?;
    Ok(Decision {
        events: vec![Event::CheckoutChanged {
            change: change.clone(),
        }],
        outcome: Outcome::CheckoutObserved { change },
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_observe_checkout_run(
    state: &State,
    session_id: &String,
    command: &Option<String>,
    to_branch: &Option<String>,
    to_head: &Option<String>,
    ran_ms: &u64,
    finished_ago_ms: &u64,
    finished_clock_ms: &Option<u64>,
    files_unchanged: &bool,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let Some(session) = state.sessions.get(session_id) else {
        return Err(error(
            "unknown_session",
            "A checkout run names a registered session; register it first",
        ));
    };
    // The sender and local coordinator read the same monotonic clock. The
    // age at send still works with an older hook or daemon.
    let finished_ms = match *finished_clock_ms {
        Some(finish) => {
            if finish
                .checked_add(*finished_ago_ms)
                .is_none_or(|sent| sent > now_ms)
                || finish < (*ran_ms).min(MAX_CHECKOUT_RUN_MS)
            {
                return Err(error(
                    "invalid_checkout_window",
                    "A checkout run must start after boot and finish before its report is sent; check the local clock readings",
                ));
            }
            finish
        }
        None => now_ms.saturating_sub(*finished_ago_ms),
    };
    let run = CheckoutRun {
        run_id: request_id.into(),
        workspace_id: session.workspace_id.clone(),
        session_id: session_id.clone(),
        command: command.clone(),
        to_branch: to_branch.clone(),
        to_head: to_head.clone(),
        started_ms: finished_ms.saturating_sub((*ran_ms).min(MAX_CHECKOUT_RUN_MS)),
        finished_ms,
        generation: state.generation,
        files_unchanged: *files_unchanged,
    };
    validate_checkout_run(state, &run)?;
    Ok(Decision {
        events: vec![Event::CheckoutRunObserved { run: run.clone() }],
        outcome: Outcome::CheckoutRunObserved { run },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_observe_uncoordinated(
    state: &State,
    workspace_id: &String,
    files: &Vec<ObservedFile>,
    scanned_from_ms: &Option<u64>,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    ensure(
        !files.is_empty(),
        "invalid_path",
        "An uncoordinated change names at least one changed file",
    )?;
    let files = normalized_within(files, usize::MAX)?;
    let mut known: BTreeMap<&str, Vec<&KnownVersion>> = BTreeMap::new();
    for version in known_versions(state, workspace_id) {
        known.entry(&version.path).or_default().push(version);
    }
    let reported = |file: &ObservedFile| {
        known.get(file.path.as_str()).is_some_and(|versions| {
            versions.iter().any(|version| {
                version.state == file.state
                    || scanned_from_ms.is_some_and(|from| version.at_ms >= from)
            })
        })
    };
    let held = leased(state, workspace_id, now_ms);
    let mut unexplained: Vec<ObservedFile> = files
        .into_iter()
        .filter(|file| !held.contains(file.path.as_str()) && !reported(file))
        .collect();
    let more = unexplained.len().saturating_sub(MAX_UNCOORDINATED_FILES);
    unexplained.truncate(MAX_UNCOORDINATED_FILES);
    let sessions: Vec<String> = if unexplained.is_empty() {
        Vec::new()
    } else {
        let named: BTreeSet<&str> = held_uncoordinated(state, workspace_id, now_ms)
            .flat_map(|change| change.sessions.iter().map(String::as_str))
            .collect();
        codex_sessions(state, workspace_id)
            .into_iter()
            .filter(|session| !named.contains(session.as_str()))
            .take(MAX_UNCOORDINATED_SESSIONS)
            .collect()
    };
    if sessions.is_empty() {
        return Ok(Decision {
            events: Vec::new(),
            outcome: Outcome::UncoordinatedObserved {
                sessions: Vec::new(),
                paths: Vec::new(),
            },
        });
    }
    let change = UncoordinatedChange {
        change_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        sessions: sessions.clone(),
        files: unexplained,
        more: more as u64,
        at_ms: now_ms,
        generation: state.generation,
        delivered: Vec::new(),
    };
    validate_uncoordinated(state, &change)?;
    Ok(Decision {
        outcome: Outcome::UncoordinatedObserved {
            sessions,
            paths: change.files.iter().map(|file| file.path.clone()).collect(),
        },
        events: vec![Event::UncoordinatedChanged { change }],
    })
}

pub(crate) fn apply_operation_observed(
    state: &mut State,
    observation: &Observation,
) -> Result<(), CoreError> {
    validate_request_id(&observation.observation_id)?;
    let session = known_session(state, &observation.session_id)?;
    for (id, label) in [
        (&observation.operation_id, "operation ID"),
        (&observation.source, "observation source"),
        (&observation.tool, "tool name"),
    ] {
        validate_id(id, label)?;
    }
    validate_canonical_paths(&observation.paths)?;
    ensure(
        observation.workspace_id == session.workspace_id
            && observation.generation == state.generation,
        "invalid_event",
        "Observation must match its session's workspace and the current generation",
    )?;
    let lease = observation
        .lease_id
        .as_ref()
        .and_then(|id| state.leases.get(id));
    ensure(
        lease.is_none_or(|l| l.session_id == observation.session_id),
        "invalid_event",
        "Observation names another session's admission",
    )?;
    // Observations grant nothing. Older versions classified scope and
    // same-session holders differently; preserve those historical
    // decisions rather than rejecting an existing event log.
    if observation.result == ToolResult::Succeeded {
        let located: Vec<_> = observation
            .paths
            .iter()
            .map(|path| located_symbols(lease, path))
            .collect();
        if !observation.paths.is_empty() {
            classes::wrote(
                state,
                &observation.workspace_id,
                Some(&observation.session_id),
            );
        }
        let activity = activity_mut(state, &observation.session_id);
        if observation.is_unadmitted_edit()
            && let Some(count) = &mut activity.edits_observed_unadmitted
        {
            *count = count.saturating_add(1);
        }
        activity.wrote_since_boundary |= !observation.paths.is_empty();
        activity
            .known
            .retain(|version| !observation.paths.contains(&version.path));
        activity.last_ms = activity.last_ms.max(observation.observed_at_ms);
        for (path, located) in observation.paths.iter().zip(located) {
            record_written_symbols(activity, path, located);
            activity.touched.retain(|touch| &touch.path != path);
            activity.touched.insert(
                0,
                TouchedPath {
                    path: path.clone(),
                    at_ms: observation.observed_at_ms,
                },
            );
        }
    }
    Ok(())
}

/// The names of the definitions `lease` located its edit of `path` in, or
/// `None` when any part of it was not placed in one.
fn located_symbols(lease: Option<&Lease>, path: &str) -> Option<BTreeSet<String>> {
    lease?
        .regions
        .iter()
        .find(|held| held.path == path)?
        .regions
        .iter()
        .map(|region| match region {
            Region::Symbol { key, .. } => key.last().cloned(),
            Region::Lines { .. } => None,
        })
        .collect()
}

/// Keep what the session's edits of `path` are known to have changed: the
/// union of located edits, dropped for good once one could not be placed.
fn record_written_symbols(
    activity: &mut SessionActivity,
    path: &str,
    located: Option<BTreeSet<String>>,
) {
    let seen = activity.touched.iter().any(|touch| touch.path == path);
    match (located, activity.wrote_symbols.get_mut(path)) {
        (Some(names), Some(known)) => known.extend(names),
        (Some(names), None) if !seen => {
            activity.wrote_symbols.insert(path.to_owned(), names);
        }
        _ => {
            activity.wrote_symbols.remove(path);
        }
    }
}

/// Shorten `list`, newest first, to what a session can still be owed: every
/// record a briefing may name (this generation, within the horizon), and the
/// newest `spare`. `of` gives a record's generation and time.
pub(crate) fn drop_unowed<T>(list: &mut Vec<T>, spare: usize, of: impl Fn(&T) -> (u64, u64)) {
    let Some((generation, now_ms)) = list.first().map(&of) else {
        return;
    };
    let mut index = 0;
    list.retain(|record| {
        let (at_generation, at_ms) = of(record);
        index += 1;
        index <= spare
            || at_generation == generation && now_ms.saturating_sub(at_ms) <= BRIEF_HORIZON_MS
    });
}

pub(crate) fn apply_workspace_git_observed(
    state: &mut State,
    git: &WorkspaceGit,
) -> Result<(), CoreError> {
    validate_workspace_git(state, git)?;
    state
        .workspace_git
        .insert(git.workspace_id.clone(), git.clone());
    Ok(())
}

pub(crate) fn apply_scan_failed(state: &mut State, failure: &ScanFailure) -> Result<(), CoreError> {
    validate_known_workspace(state, &failure.workspace_id)?;
    state
        .scan_failures
        .insert(failure.workspace_id.clone(), failure.clone());
    Ok(())
}

pub(crate) fn apply_scan_recovered(
    state: &mut State,
    workspace_id: &String,
) -> Result<(), CoreError> {
    state.scan_failures.remove(workspace_id);
    Ok(())
}

pub(crate) fn apply_scan_coverage_observed(
    state: &mut State,
    workspace_id: &String,
    coverage: &Option<ScanCoverage>,
) -> Result<(), CoreError> {
    validate_known_workspace(state, workspace_id)?;
    match coverage {
        Some(coverage) => {
            validate_coverage(coverage)?;
            state
                .scan_coverage
                .insert(workspace_id.clone(), coverage.clone());
        }
        None => {
            state.scan_coverage.remove(workspace_id);
        }
    }
    Ok(())
}

pub(crate) fn apply_host_not_installed(
    state: &mut State,
    host: &UninstalledHost,
) -> Result<(), CoreError> {
    validate_host_name(&host.host)?;
    if !state.uninstalled_hosts.contains_key(&host.host)
        && state.uninstalled_hosts.len() >= MAX_HOSTS
    {
        return Err(error(
            "invalid_hosts",
            &format!("at most {MAX_HOSTS} hosts are held as not installed"),
        ));
    }
    state
        .uninstalled_hosts
        .insert(host.host.clone(), host.clone());
    Ok(())
}

pub(crate) fn apply_host_cleared(state: &mut State, host: &String) -> Result<(), CoreError> {
    state.uninstalled_hosts.remove(host);
    Ok(())
}

pub(crate) fn apply_checkout_changed(
    state: &mut State,
    change: &CheckoutChange,
) -> Result<(), CoreError> {
    validate_checkout(state, change)?;
    let held = (state.checkouts)
        .entry(change.workspace_id.clone())
        .or_default();
    held.insert(0, change.clone());
    drop_unowed(held, SPARE_CHECKOUTS, |change| {
        (change.generation, change.at_ms)
    });
    Ok(())
}

pub(crate) fn apply_checkout_run_observed(
    state: &mut State,
    run: &CheckoutRun,
) -> Result<(), CoreError> {
    validate_checkout_run(state, run)?;
    let runs = state
        .checkout_runs
        .entry(run.workspace_id.clone())
        .or_default();
    runs.insert(0, run.clone());
    let changes = state
        .checkouts
        .get(&run.workspace_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let explaining: BTreeSet<usize> = changes
        .iter()
        .filter_map(|change| runs.iter().position(|run| run.explains(change, changes)))
        .collect();
    let mut index = 0;
    runs.retain(|_| {
        let keep = index < MAX_CHECKOUT_RUNS || explaining.contains(&index);
        index += 1;
        keep
    });
    Ok(())
}

pub(crate) fn apply_uncoordinated_changed(
    state: &mut State,
    change: &UncoordinatedChange,
) -> Result<(), CoreError> {
    validate_uncoordinated(state, change)?;
    ensure(
        change.delivered.is_empty(),
        "invalid_event",
        "A new uncoordinated change has not been delivered to any session",
    )?;
    let held = (state.uncoordinated)
        .entry(change.workspace_id.clone())
        .or_default();
    held.insert(0, change.clone());
    drop_unowed(held, SPARE_UNCOORDINATED, |change| {
        (change.generation, change.at_ms)
    });
    Ok(())
}

pub(crate) fn apply_uncoordinated_delivered(
    state: &mut State,
    workspace_id: &String,
    change_id: &String,
    session_id: &String,
) -> Result<(), CoreError> {
    ensure(
        known_session(state, session_id)?.workspace_id == *workspace_id,
        "invalid_event",
        "An uncoordinated change is delivered to a session of its workspace",
    )?;
    if let Some(change) = state
        .uncoordinated
        .get_mut(workspace_id)
        .and_then(|changes| changes.iter_mut().find(|c| c.change_id == *change_id))
        && !change.delivered.contains(session_id)
    {
        change.delivered.push(session_id.clone());
    }
    Ok(())
}

pub(crate) fn apply_disk_observed(
    state: &mut State,
    observation: &DiskObservation,
) -> Result<(), CoreError> {
    validate_disk_observation(state, observation)?;
    if observation
        .before
        .as_ref()
        .is_some_and(|before| before != &observation.after)
    {
        classes::wrote(state, &observation.workspace_id, None);
        if let Some(records) = state.checks.get_mut(&observation.workspace_id) {
            for record in records.iter_mut().filter(|r| r.inputs.is_empty()) {
                record.changed_since = true;
            }
        }
    }
    Ok(())
}

pub(crate) fn apply_branch_observed(
    state: &mut State,
    observation: &BranchObservation,
) -> Result<(), CoreError> {
    validate_branch_observation(state, observation)?;
    Ok(())
}
