//! The status reply. By default it is a bounded view of what matters now:
//! workspaces, live or recent sessions and the admissions still open, with
//! closed admissions only counted. The whole state, history included, is read
//! as a sequence of records in pages, each resumed after an opaque cursor.

use crate::{
    Adoption, AutoCheck, CheckNotice, CheckRecord, CheckoutChange, CheckoutRun, CoreError, Intent,
    InterfaceNotice, Landing, Lease, LeaseStatus, LivenessStatus, Message, Note, PresenceSetting,
    RemoteLink, RemotePeer, RetractedMessage, ScanCoverage, ScanFailure, Session, SessionActivity,
    SessionId, SessionLiveness, State, TestLearning, Turn, TurnWaiter, UninstalledHost, Workspace,
    WorkspaceGit, error, is_zero_u64,
};
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::{iter, mem};

/// A session with nothing open is shown while its last activity is at most
/// this old.
pub const STATUS_RECENT_MS: u64 = 60 * 60 * 1000;

/// What the bounded status view left out, so that a reader can tell a quiet
/// coordinator from a trimmed answer.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StatusSummary {
    /// Admissions no longer open (completed, expired or invalidated), per
    /// session. They are not listed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub closed_admissions: BTreeMap<String, u64>,
    /// Closed admissions of sessions left out of `closed_admissions` to keep
    /// the answer within one frame.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub other_closed: u64,
    /// Sessions not shown: nothing open and no activity in the last
    /// `STATUS_RECENT_MS`, or left out to keep the answer within one frame.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub omitted_sessions: u64,
    /// Open admissions left out because they alone exceed one frame.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub omitted_open: u64,
    /// Parts of the state left out to keep the answer within one frame, by
    /// field name. Every record is still readable with `status --all`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted: Vec<String>,
    /// How long ago each shown session's last recorded hook run reached the
    /// daemon, in this generation (roadmap J12). Absent for a session with
    /// none; its process probe is in the view's `session_liveness`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub last_hook_age_ms: BTreeMap<String, u64>,
}

/// The bounded view: every open admission, the sessions that hold one, were
/// active within `STATUS_RECENT_MS`, are seen alive, or registered in this
/// generation and have done nothing yet, and the rest of the current state.
/// Closed admissions are counted per session in the summary.
pub fn status_view(state: &State, now_ms: u64) -> (State, StatusSummary) {
    // Exhaustive, so that a new field must be placed in the view or out of it.
    // Excluded fields are either `status --all` history (message_history,
    // retracted_notices), per-request bookkeeping (replying, dropped_messages,
    // remote_sent, remote_delivered), or derived caches read via their own
    // commands (reservations, clock_anchor, refusals, path_refusals,
    // workspace_revisions, renames, trails, kept_tests, first_writes,
    // write_runs, conflict_waits, unsettled, units, examples, example_offers).
    let State {
        generation,
        workspaces,
        sessions,
        intents,
        leases,
        session_liveness,
        workspace_git,
        activity,
        remote_links,
        remote_peers,
        checks,
        landings,
        turns,
        turn_queues,
        interface_notices,
        notes,
        decisions,
        messages,
        scan_failures,
        scan_coverage,
        checkouts,
        checkout_runs,
        uncoordinated,
        auto_checks,
        replaced_sessions: _,
        swarms: _, // Live swarms are shown in the dashboard.
        wakes,
        check_notices,
        test_learning,
        uninstalled_hosts,
        presence,
        adoptions,
        writes,
        replying: _,
        message_history: _,
        retracted_notices: _,
        dropped_messages: _,
        remote_sent: _,
        reported_writes: _,
        remote_delivered: _,
        reservations: _,
        clock_anchor: _,
        refusals: _,
        path_refusals: _,
        workspace_revisions: _,
        renames: _,
        trails: _,
        kept_tests: _,
        first_writes: _,
        write_runs: _,
        conflict_waits: _,
        unsettled: _,
        units: _,
        examples: _,
        example_offers: _,
    } = state;
    let mut summary = StatusSummary::default();
    let mut open = BTreeMap::new();
    let mut holding = BTreeSet::new();
    for (id, lease) in leases {
        if lease.status == LeaseStatus::Active {
            holding.insert(lease.session_id.as_str());
            open.insert(id.clone(), lease.clone());
        } else {
            *summary
                .closed_admissions
                .entry(lease.session_id.clone())
                .or_default() += 1;
        }
    }
    let shown_sessions = keep(sessions, |id, session| {
        let id = id.as_str();
        holding.contains(id)
            || session_liveness
                .get(id)
                .is_some_and(|l| l.status == LivenessStatus::Alive && l.generation == *generation)
            || match activity.get(id) {
                Some(a) => a.last_seen_ms().saturating_add(STATUS_RECENT_MS) >= now_ms,
                None => session.generation == *generation,
            }
    });
    summary.omitted_sessions = (sessions.len() - shown_sessions.len()) as u64;
    summary.last_hook_age_ms = activity
        .iter()
        .filter(|(id, a)| {
            shown_sessions.contains_key(*id) && a.generation == *generation && a.last_hook_ms > 0
        })
        .map(|(id, a)| (id.clone(), now_ms.saturating_sub(a.last_hook_ms)))
        .collect();
    // Drop `told` (briefing bookkeeping, issue #222); `status --all` has it.
    let mut view_activity = keep_keys(activity, &shown_sessions);
    for row in view_activity.values_mut() {
        row.told = Vec::new();
    }
    let view = State {
        generation: *generation,
        workspaces: workspaces.clone(),
        intents: keep_keys(intents, &shown_sessions),
        leases: open,
        session_liveness: keep_keys(session_liveness, &shown_sessions),
        workspace_git: workspace_git.clone(),
        activity: view_activity,
        remote_links: remote_links.clone(),
        remote_peers: remote_peers.clone(),
        checks: checks.clone(),
        landings: landings.clone(),
        turns: turns.clone(),
        turn_queues: turn_queues.clone(),
        interface_notices: interface_notices.clone(),
        notes: notes.clone(),
        decisions: decisions.clone(),
        messages: messages.clone(),
        scan_failures: scan_failures.clone(),
        scan_coverage: scan_coverage.clone(),
        checkouts: checkouts.clone(),
        checkout_runs: checkout_runs.clone(),
        uncoordinated: uncoordinated.clone(),
        auto_checks: auto_checks.clone(),
        wakes: wakes.clone(),
        check_notices: keep_keys(check_notices, &shown_sessions),
        test_learning: test_learning.clone(),
        uninstalled_hosts: uninstalled_hosts.clone(),
        presence: keep_keys(presence, &shown_sessions),
        adoptions: keep_adoptions(adoptions, &shown_sessions),
        sessions: shown_sessions,
        writes: writes.clone(),
        ..State::default()
    };
    (view, summary)
}

fn keep<K: Ord + Clone, V: Clone>(
    map: &BTreeMap<K, V>,
    wanted: impl Fn(&K, &V) -> bool,
) -> BTreeMap<K, V> {
    map.iter()
        .filter(|(key, value)| wanted(key, value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn keep_keys<V: Clone>(
    map: &BTreeMap<String, V>,
    sessions: &BTreeMap<SessionId, Session>,
) -> BTreeMap<String, V> {
    keep(map, |id, _| sessions.contains_key(id))
}

/// An adoption is shown with either of its sessions.
fn keep_adoptions(
    adoptions: &BTreeMap<String, Adoption>,
    sessions: &BTreeMap<SessionId, Session>,
) -> BTreeMap<String, Adoption> {
    keep(adoptions, |from, adoption| {
        sessions.contains_key(from) || sessions.contains_key(&adoption.session_id)
    })
}

/// One part of the view that may be left out: `trim` empties it in a view
/// and says whether anything was there; `restore` puts it back into a view
/// from the complete state.
struct Trim {
    name: &'static str,
    trim: fn(&mut State) -> bool,
    restore: fn(&mut State, &State),
}

/// A whole field of the state.
macro_rules! field {
    ($name:literal, $field:ident) => {
        Trim {
            name: $name,
            trim: |state| take(&mut state.$field),
            restore: |view, full| view.$field = full.$field.clone(),
        }
    };
}

/// One list of every session's activity: only the sessions in the view are
/// given theirs back.
macro_rules! activity {
    ($name:literal, $field:ident) => {
        Trim {
            name: $name,
            trim: |state| {
                state
                    .activity
                    .values_mut()
                    .fold(false, |any, activity| any | take(&mut activity.$field))
            },
            restore: |view, full| {
                for (id, activity) in &mut view.activity {
                    if let Some(complete) = full.activity.get(id) {
                        activity.$field = complete.$field.clone();
                    }
                }
            },
        }
    };
}

/// Parts of the view left out, in this order, while it does not fit: each
/// session's briefing bookkeeping and the bulkiest histories first, current
/// coordination last. Each name is the one `StatusSummary::omitted` gives.
const TRIMS: [Trim; 27] = [
    // What each session was told or given, kept for its next briefing; at
    // most a thousand in-flight signatures per session (issue #687).
    activity!("activity.inflight_told", inflight_told),
    activity!("activity.notices_told", notices_told),
    activity!("activity.outlined", outlined),
    activity!("activity.stopped_prompts", stopped_prompts),
    activity!("activity.line_digests", line_digests),
    activity!("activity.known", known),
    // `check flaky` reads it through its own command.
    field!("test_learning", test_learning),
    field!("checks", checks),
    field!("landings", landings),
    field!("interface_notices", interface_notices),
    field!("checkouts", checkouts),
    field!("checkout_runs", checkout_runs),
    field!("uncoordinated", uncoordinated),
    field!("notes", notes),
    field!("remote_peers", remote_peers),
    activity!("activity.touched", touched),
    activity!("activity.alerted", alerted),
    activity!("activity.prompt_targets", prompt_targets),
    activity!("activity.looking", looking),
    // Only the shown sessions' notices and adoptions are in the view.
    Trim {
        name: "check_notices",
        trim: |state| take(&mut state.check_notices),
        restore: |view, full| view.check_notices = keep_keys(&full.check_notices, &view.sessions),
    },
    Trim {
        name: "adoptions",
        trim: |state| take(&mut state.adoptions),
        restore: |view, full| view.adoptions = keep_adoptions(&full.adoptions, &view.sessions),
    },
    field!("messages", messages),
    field!("workspace_git", workspace_git),
    // Only one at the limits of its command is larger than a frame.
    field!("auto_checks", auto_checks),
    field!("wakes", wakes),
    // One per workspace whose last scan failed, so as many as old worktrees:
    // `doctor` reads them back, and the dashboard has its own query.
    field!("scan_failures", scan_failures),
    // Every worktree registered once stays registered (issue #687). A
    // workspace nothing in the view refers to goes, with its write count
    // and scan coverage; `workspace list` pages every one.
    Trim {
        name: "workspaces",
        trim: trim_unused_workspaces,
        restore: |view, full| {
            view.workspaces = full.workspaces.clone();
            view.writes = full.writes.clone();
            view.scan_coverage = full.scan_coverage.clone();
        },
    },
];

/// Drop workspaces nothing in `view` refers to, along with their write counts
/// and scan coverage; returns whether anything was dropped.
fn trim_unused_workspaces(state: &mut State) -> bool {
    let used: BTreeSet<String> = state
        .sessions
        .values()
        .map(|s| &s.workspace_id)
        .chain(state.leases.values().map(|l| &l.workspace_id))
        .chain(state.remote_links.keys())
        .chain(state.turns.keys())
        .chain(state.turn_queues.keys())
        .cloned()
        .collect();
    let count = |s: &State| s.workspaces.len() + s.writes.len() + s.scan_coverage.len();
    let before = count(state);
    state.workspaces.retain(|id, _| used.contains(id.as_str()));
    state.writes.retain(|id, _| used.contains(id.as_str()));
    state
        .scan_coverage
        .retain(|id, _| used.contains(id.as_str()));
    count(state) < before
}

fn take<T: Default + PartialEq>(value: &mut T) -> bool {
    mem::take(value) != T::default()
}

/// Put back into `view` each part named in `needed` that the bounded view
/// left out, from `full`, the complete state read with `status --all`, and
/// take its name off `summary.omitted`. A caller that decides from one of
/// these parts reads it complete this way, and only when it was left out.
pub fn restore_status(
    view: &mut State,
    summary: &mut StatusSummary,
    full: &State,
    needed: &[&str],
) {
    for part in &TRIMS {
        if needed.contains(&part.name) && summary.omitted.iter().any(|name| name == part.name) {
            (part.restore)(view, full);
            summary.omitted.retain(|name| name != part.name);
        }
    }
}

/// Leave parts of the view out until `fits` accepts it, each counted or named
/// in the summary: the histories in `TRIMS`, then sessions with nothing open,
/// least recently active first, then per-session counts, and open admissions
/// only if they alone are larger than a frame, then the sessions that held
/// them. Links and turns, and the workspaces they are in, are never left out.
pub fn shrink_status(
    view: &mut State,
    summary: &mut StatusSummary,
    mut fits: impl FnMut(&State, &StatusSummary) -> bool,
) {
    if fits(view, summary) {
        return;
    }
    for part in &TRIMS {
        if (part.trim)(view) {
            summary.omitted.push(part.name.into());
            if fits(view, summary) {
                return;
            }
        }
    }
    shed_idle_sessions(view, summary, &mut fits);
    while !fits(view, summary) && !summary.closed_admissions.is_empty() {
        for _ in 0..summary.closed_admissions.len().div_ceil(8) {
            let Some((_, count)) = summary.closed_admissions.pop_last() else {
                break;
            };
            summary.other_closed += count;
        }
    }
    while !fits(view, summary) && !view.leases.is_empty() {
        for _ in 0..view.leases.len().div_ceil(8) {
            if view.leases.pop_last().is_some() {
                summary.omitted_open += 1;
            }
        }
    }
    // Sessions whose admissions were left out hold nothing in the view now,
    // and their workspaces may no longer be referred to.
    shed_idle_sessions(view, summary, &mut fits);
    if !fits(view, summary)
        && trim_unused_workspaces(view)
        && !summary.omitted.iter().any(|name| name == "workspaces")
    {
        summary.omitted.push("workspaces".into());
    }
}

/// Leave out sessions holding no open admission in `view`, least recently
/// active first, until `fits` accepts it.
fn shed_idle_sessions(
    view: &mut State,
    summary: &mut StatusSummary,
    fits: &mut impl FnMut(&State, &StatusSummary) -> bool,
) {
    let holding: BTreeSet<&str> = view
        .leases
        .values()
        .map(|lease| lease.session_id.as_str())
        .collect();
    let mut idle: Vec<(u64, String)> = view
        .sessions
        .keys()
        .filter(|id| !holding.contains(id.as_str()))
        .map(|id| {
            let last = view
                .activity
                .get(id.as_str())
                .map_or(0, SessionActivity::last_seen_ms);
            (last, id.to_string())
        })
        .collect();
    // Newest first, so the oldest pop from the back in chunks.
    idle.sort_by(|a, b| b.cmp(a));
    // A chunk is an eighth of what is left, so that a large view needs few
    // measurements and a small one loses no more than it must.
    while !fits(view, summary) && !idle.is_empty() {
        for _ in 0..idle.len().div_ceil(8) {
            let Some((_, id)) = idle.pop() else { break };
            view.sessions.remove(&id);
            view.intents.remove(&id);
            view.session_liveness.remove(&id);
            view.activity.remove(&id);
            view.check_notices.remove(&id);
            view.presence.remove(&id);
            summary.last_hook_age_ms.remove(&id);
            summary.omitted_sessions += 1;
        }
    }
}

/// Single table of record kinds in page order: defines `StatusRecord`,
/// `KINDS`, `StatusRecord::apply`, and `status_records` so their variants,
/// wire names, indices, and state fields cannot drift apart.
macro_rules! status_table {
    ($( $(#[$meta:meta])* $kind:literal => $variant:ident { $vfield:ident : $vty:ty } : $mode:ident ( $sfield:ident $(, $conv:ident)? ) ),+ $(,)?) => {
        /// One entry of the state, as `status --all` pages it. `key` is the entry's
        /// key in its state map; list entries are given in their order.
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        pub enum StatusRecord {
            $(
                $(#[$meta])*
                $variant {
                    key: String,
                    $vfield: $vty,
                },
            )+
            /// Part of one record too large for a page: `text` is its JSON from
            /// byte `offset`. The parts of a record come in order, the last with
            /// `last`, and joined they are that record's JSON. A part at offset 0
            /// starts the record again: it changed while it was being read.
            Part {
                text: String,
                offset: u64,
                last: bool,
            },
        }

        const KINDS: &[&str] = &[$($kind),+];

        impl StatusRecord {
            /// Place this record in `state`, as it was in the state it was read from.
            /// Applying every page in order rebuilds the state's maps and lists. A
            /// part is refused: its record is applied once its parts are joined.
            pub fn apply(self, state: &mut State) -> Result<(), CoreError> {
                match self {
                    Self::Part { .. } => {
                        return Err(error(
                            "status_part",
                            "a record part is applied only as the whole record its parts make",
                        ));
                    }
                    $(
                        Self::$variant { key, $vfield } => {
                            status_table!(@apply $mode, state.$sfield, key, $vfield $(, $conv)?);
                        }
                    )+
                }
                Ok(())
            }
        }

        fn all_pages<'a>(state: &'a State, after: Option<&Cursor>) -> Vec<Page<'a>> {
            let mut kind = 0usize;
            let mut pages = Vec::with_capacity(KINDS.len());
            $(
                pages.push(status_table!(@page $mode, kind, &state.$sfield, after, |key, $vfield| {
                    StatusRecord::$variant { key, $vfield }
                }));
                kind += 1;
            )+
            let _ = kind;
            pages
        }
    };
    (@apply map, $field:expr, $key:expr, $val:expr) => { let _ = $field.insert($key, $val); };
    (@apply map, $field:expr, $key:expr, $val:expr, into) => { let _ = $field.insert($key.into(), $val); };
    (@apply list, $field:expr, $key:expr, $val:expr) => { $field.entry($key).or_default().push($val); };
    (@page map, $kind:expr, $field:expr, $after:expr, $make:expr) => { entries($kind, $field, $after, $make) };
    (@page list, $kind:expr, $field:expr, $after:expr, $make:expr) => { lists($kind, $field, $after, $make) };
}

status_table! {
    "workspace"        => Workspace { workspace: Workspace }:          map(workspaces, into),
    "session"          => Session { session: Session }:                map(sessions, into),
    "intent"           => Intent { intent: Intent }:                   map(intents),
    "lease"            => Lease { lease: Lease }:                      map(leases),
    "session_liveness" => SessionLiveness { liveness: SessionLiveness }: map(session_liveness),
    "workspace_git"    => WorkspaceGit { git: WorkspaceGit }:          map(workspace_git),
    "activity"         => Activity { activity: SessionActivity }:      map(activity),
    "remote_link"      => RemoteLink { link: RemoteLink }:             map(remote_links),
    "remote_peer"      => RemotePeer { peer: RemotePeer }:             map(remote_peers),
    "check"            => Check { check: CheckRecord }:                list(checks),
    "landing"          => Landing { landing: Landing }:                list(landings),
    "turn"             => Turn { turn: Turn }:                         map(turns),
    "turn_waiter"      => TurnWaiter { waiter: TurnWaiter }:           list(turn_queues),
    "interface_notice" => InterfaceNotice { notice: InterfaceNotice }: list(interface_notices),
    "note"             => Note { note: Note }:                         list(notes),
    "message"          => Message { message: Message }:                list(messages),
    "scan_failure"     => ScanFailure { failure: ScanFailure }:        map(scan_failures),
    "scan_coverage"    => ScanCoverage { coverage: ScanCoverage }:     map(scan_coverage),
    "checkout"         => Checkout { change: CheckoutChange }:         list(checkouts),
    "auto_check"       => AutoCheck { check: AutoCheck }:              map(auto_checks),
    "check_notice"     => CheckNotice { notice: CheckNotice }:         list(check_notices),
    "test_learning"    => TestLearning { learning: TestLearning }:     map(test_learning),
    "uninstalled_host" => UninstalledHost { host: UninstalledHost }:   map(uninstalled_hosts),
    /// One of the latest messages sent in workspace `key`, with its readers.
    "sent_message"     => SentMessage { message: Message }:            list(message_history),
    /// A withdrawal session `key` has not yet been told about.
    "retracted_notice" => RetractedNotice { notice: RetractedMessage }: list(retracted_notices),
    "presence"         => Presence { setting: PresenceSetting }:       map(presence),
    /// Another session took over ended session `key`'s uncommitted lines.
    "adoption"         => Adoption { adoption: Adoption }:             map(adoptions),
    /// A command run in workspace `key` that may explain a checkout change.
    "checkout_run"     => CheckoutRun { run: CheckoutRun }:            list(checkout_runs),
}

/// Where one record is in the page order: its kind, its key and, for a
/// list, its position in that key's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusPosition {
    kind: usize,
    index: usize,
    key: String,
}

impl StatusPosition {
    fn kind_name(&self) -> &'static str {
        KINDS.get(self.kind).copied().unwrap_or("")
    }

    /// The cursor that resumes after this record: `KIND:INDEX:KEY`. Cursors
    /// are opaque to readers, and only meaningful to the coordinator that
    /// gave them.
    pub fn after(&self) -> String {
        format!("{}:{}:{}", self.kind_name(), self.index, self.key)
    }

    /// The cursor that resumes inside this record, at byte `offset` of its
    /// JSON, if the record's JSON still has the `digest` it had:
    /// `KIND:INDEX+OFFSET+DIGEST:KEY`.
    pub fn within(&self, offset: usize, digest: u64) -> String {
        format!(
            "{}:{}+{offset}+{digest}:{}",
            self.kind_name(),
            self.index,
            self.key
        )
    }
}

/// Where a page that ended inside a record resumes: at `offset` bytes into
/// its JSON, if that JSON still has `digest`; otherwise at its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusResume {
    pub offset: usize,
    pub digest: u64,
}

/// A parsed cursor: the position it names, and whether the page resumes
/// inside that record rather than after it.
struct Cursor {
    position: StatusPosition,
    within: Option<StatusResume>,
    /// The first list position to give for the cursor's key.
    first: usize,
}

fn parse_cursor(text: &str) -> Result<Cursor, CoreError> {
    let invalid = || {
        error(
            "invalid_cursor",
            "the status cursor is not one this coordinator gave; pass --after only the `next` value of the previous page, or leave it out to start again",
        )
    };
    let mut parts = text.splitn(3, ':');
    let (Some(kind), Some(index), Some(key)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(invalid());
    };
    let number = |text: &str| text.parse::<usize>().map_err(|_| invalid());
    let mut sub = index.split('+');
    let (index, within) = match (sub.next(), sub.next(), sub.next(), sub.next()) {
        (Some(index), None, None, None) => (number(index)?, None),
        (Some(index), Some(offset), Some(digest), None) => (
            number(index)?,
            Some(StatusResume {
                offset: number(offset)?,
                digest: digest.parse().map_err(|_| invalid())?,
            }),
        ),
        _ => return Err(invalid()),
    };
    let first = match within {
        Some(_) => index,
        // A position after the last one there can be is not one we gave.
        None => index.checked_add(1).ok_or_else(invalid)?,
    };
    Ok(Cursor {
        position: StatusPosition {
            kind: KINDS
                .iter()
                .position(|name| *name == kind)
                .ok_or_else(invalid)?,
            index,
            key: key.into(),
        },
        within,
        first,
    })
}

type Page<'a> = Box<dyn Iterator<Item = (StatusPosition, StatusRecord)> + 'a>;

fn entries<'a, K: Ord + Borrow<str> + Clone + Into<String> + 'a, V: Clone + 'a>(
    kind: usize,
    map: &'a BTreeMap<K, V>,
    after: Option<&Cursor>,
    record: fn(String, V) -> StatusRecord,
) -> Page<'a> {
    let range = match after {
        Some(after) if after.position.kind > kind => return Box::new(iter::empty()),
        Some(after) if after.position.kind == kind => {
            let key = after.position.key.as_str();
            // Resuming inside a record gives that record again.
            let from = if after.within.is_some() {
                Bound::Included(key)
            } else {
                Bound::Excluded(key)
            };
            map.range::<str, _>((from, Bound::Unbounded))
        }
        _ => map.range::<str, _>(..),
    };
    Box::new(range.map(move |(key, value)| {
        let key: String = key.clone().into();
        (
            StatusPosition {
                kind,
                index: 0,
                key: key.clone(),
            },
            record(key, value.clone()),
        )
    }))
}

fn lists<'a, V: Clone + 'a>(
    kind: usize,
    map: &'a BTreeMap<String, Vec<V>>,
    after: Option<&Cursor>,
    record: fn(String, V) -> StatusRecord,
) -> Page<'a> {
    let (range, skip) = match after {
        Some(after) if after.position.kind > kind => return Box::new(iter::empty()),
        Some(after) if after.position.kind == kind => (
            map.range::<str, _>((
                Bound::Included(after.position.key.as_str()),
                Bound::Unbounded,
            )),
            Some((after.position.key.clone(), after.first)),
        ),
        _ => (map.range::<str, _>(..), None),
    };
    Box::new(range.flat_map(move |(key, values)| {
        let first = match &skip {
            Some((after, first)) if after == key => *first,
            _ => 0,
        };
        values
            .iter()
            .enumerate()
            .skip(first)
            .map(move |(index, value)| {
                (
                    StatusPosition {
                        kind,
                        index,
                        key: key.clone(),
                    },
                    record(key.clone(), value.clone()),
                )
            })
    }))
}

/// Records of `state` from the cursor `after` (from the start when `None`),
/// each with its position. The order is fixed by kind and key, so a page
/// resumes where the last one ended even when the state changed in between;
/// a record changed meanwhile is read as it is now. When the cursor resumes
/// inside a record, that record's position and the resume point are
/// returned, and the first record given is that one if it is still there.
#[allow(clippy::type_complexity)]
pub fn status_records<'a>(
    state: &'a State,
    after: Option<&str>,
) -> Result<
    (
        Option<(StatusPosition, StatusResume)>,
        impl Iterator<Item = (StatusPosition, StatusRecord)> + 'a,
    ),
    CoreError,
> {
    let after = after.map(parse_cursor).transpose()?;
    let resume = after
        .as_ref()
        .and_then(|after| Some((after.position.clone(), after.within?)));
    let pages = all_pages(state, after.as_ref());
    Ok((resume, pages.into_iter().flatten()))
}
