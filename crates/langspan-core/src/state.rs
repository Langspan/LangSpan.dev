//! The coordination state `apply` folds the event log into, and its stored
//! form. Code outside the core reads it; only `apply` and the constructors
//! here change it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Example;
use crate::remote::{RemoteDelivered, RemoteSent};
use crate::{
    Adoption, AutoCheck, CheckNotice, CheckRecord, CheckoutChange, CheckoutRun, ClockAnchor,
    Counter, Intent, InterfaceNotice, KeptTests, Landing, Lease, Message, Note, PathRefusal,
    PresenceSetting, RecentRefusal, RemoteLink, RemotePeer, Rename, RetractedMessage, ScanCoverage,
    ScanFailure, Session, SessionActivity, SessionId, SessionLiveness, TestLearning, Trail, Turn,
    TurnWaiter, UncoordinatedChange, UninstalledHost, Units, UnsettledRefusal, Workspace,
    WorkspaceGit, WorkspaceId, WriteRun,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Removed;

impl<'de> Deserialize<'de> for Removed {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(reader).map(|_| Self)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub(crate) generation: u64,
    pub(crate) workspaces: BTreeMap<WorkspaceId, Workspace>,
    pub(crate) sessions: BTreeMap<SessionId, Session>,
    pub(crate) intents: BTreeMap<String, Intent>,
    pub(crate) leases: BTreeMap<String, Lease>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) permission_holds: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) session_liveness: BTreeMap<String, SessionLiveness>,
    #[serde(skip)]
    pub(crate) witnessed_hosts: BTreeMap<String, crate::ProcessIdentity>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) workspace_git: BTreeMap<String, WorkspaceGit>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) activity: BTreeMap<String, SessionActivity>,
    /// Sessions in a reply, with when its prompt was recorded (issue #714).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) replying: BTreeMap<String, u64>,
    /// Workspaces the owner chose to publish, by workspace ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) remote_links: BTreeMap<String, RemoteLink>,
    #[serde(skip)]
    pub(crate) reported_writes: BTreeMap<String, Vec<crate::TouchedPath>>,
    /// Latest publication per teammate, keyed `workspace:participant`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) remote_peers: BTreeMap<String, RemotePeer>,
    /// Messages each workspace sent with `--remote`, newest first, while
    /// they may still be published or counted against the send quota.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) remote_sent: BTreeMap<String, Vec<RemoteSent>>,
    /// Per teammate, keyed `workspace:participant`, the sessions given each
    /// of its messages, oldest first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) remote_delivered: BTreeMap<String, Vec<RemoteDelivered>>,
    /// Check records per workspace, newest first, at most `MAX_CHECKS`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) checks: BTreeMap<String, Vec<CheckRecord>>,
    /// Landings per workspace, newest first, at most `MAX_LANDINGS`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) landings: BTreeMap<String, Vec<Landing>>,
    /// Push turns held now, keyed `workspace:onto`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) turns: BTreeMap<String, Turn>,
    /// Landings waiting for each push turn, keyed `workspace:onto`, first in
    /// line first, at most `MAX_TURN_QUEUE` each.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) turn_queues: BTreeMap<String, Vec<TurnWaiter>>,
    /// Interface changes per workspace, newest first, at most `MAX_NOTICES`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) interface_notices: BTreeMap<String, Vec<InterfaceNotice>>,
    /// Remembered notes per workspace, newest first, at most `MAX_NOTES`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) notes: BTreeMap<String, Vec<Note>>,
    /// Standing decisions per workspace, newest first, at most
    /// `MAX_DECISIONS` (roadmap B11).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) decisions: BTreeMap<String, Vec<crate::RecordedDecision>>,
    /// Unacknowledged messages per workspace, newest first, at most
    /// `MAX_MESSAGES`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) messages: BTreeMap<String, Vec<Message>>,
    /// The latest messages sent per workspace, newest first, at most
    /// `MAX_MESSAGES`, with every session that received each one and
    /// whether it was withdrawn: what a withdrawal and the recap read.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) message_history: BTreeMap<String, Vec<Message>>,
    /// IDs of the messages per workspace that newer ones pushed out of
    /// `messages` unread, newest first, at most `MAX_MESSAGES`: what a
    /// status query reads to tell a drop from a completion.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) dropped_messages: BTreeMap<String, Vec<String>>,
    /// Withdrawn messages each session received and has not yet been told
    /// to disregard, per session, newest first, at most `MAX_MESSAGES`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) retracted_notices: BTreeMap<String, Vec<RetractedMessage>>,
    /// Workspaces whose last scan attempt failed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) scan_failures: BTreeMap<String, ScanFailure>,
    /// Workspaces whose last completed scan left something unversioned.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) scan_coverage: BTreeMap<String, ScanCoverage>,
    /// Checkout changes per workspace, newest first, at most `MAX_CHECKOUTS`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) checkouts: BTreeMap<String, Vec<CheckoutChange>>,
    /// Sessions' shell runs that moved the checkout, per workspace, newest
    /// first: the newest `MAX_CHECKOUT_RUNS`, and any older run that
    /// explains a held checkout change (at most `MAX_CHECKOUTS` more).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) checkout_runs: BTreeMap<String, Vec<CheckoutRun>>,
    /// Uncoordinated changes per workspace, newest first, at most
    /// `MAX_UNCOORDINATED`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) uncoordinated: BTreeMap<String, Vec<UncoordinatedChange>>,
    /// The automatic check per workspace, for the workspaces where the owner
    /// turned one on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) auto_checks: BTreeMap<String, AutoCheck>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) swarms: BTreeMap<String, crate::Swarm>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) replaced_sessions: BTreeMap<SessionId, WorkspaceId>,
    /// Wake settings, of a feature that was removed: read past, not kept.
    #[serde(default, skip_serializing)]
    pub(crate) wakes: Removed,
    /// Automatic check results not yet delivered, per session, newest first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) check_notices: BTreeMap<String, Vec<CheckNotice>>,
    /// Tests that flip on unchanged code, learned per workspace.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) test_learning: BTreeMap<String, TestLearning>,
    /// Agent hosts present on this machine with no LangSpan install that
    /// covers them, by host name (roadmap A7). For the owner; agents are
    /// not told.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) uninstalled_hosts: BTreeMap<String, UninstalledHost>,
    /// Sessions whose presence setting is not the default, by session ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) presence: BTreeMap<String, PresenceSetting>,
    /// Ended sessions whose uncommitted work another session took over, by
    /// the ended session's ID (issue #161). One adoption per ended session.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) adoptions: BTreeMap<String, Adoption>,
    /// Reserved numbers per repository, then key (ADR 0044); not in `status`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) reservations: BTreeMap<String, BTreeMap<String, Counter>>,
    /// Recorded renames per workspace, newest first, at most `MAX_RENAMES`
    /// (roadmap D7): what `graph symbol --renamed` follows. A name defined
    /// again is dropped. Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) renames: BTreeMap<String, Vec<Rename>>,
    /// Trails of ended sessions per workspace, newest first, at most
    /// `MAX_TRAILS` (roadmap C9). Derived on replay; not part of the status
    /// reply.
    #[serde(skip)]
    pub(crate) trails: BTreeMap<String, Vec<Trail>>,
    /// The current generation's clock anchor, once recorded. Derived from
    /// the events on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) clock_anchor: Option<ClockAnchor>,
    /// Recent refusals placed in wall time, newest first, for the status
    /// line (roadmap H2). Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) refusals: Vec<RecentRefusal>,
    /// Refusals of the current run with their paths, newest first, at most
    /// `MAX_PATH_REFUSALS`, for a starting session's recent section
    /// (roadmap C3). Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) path_refusals: Vec<PathRefusal>,
    /// How many times each workspace ID has been moved or removed: its
    /// registration revision. With the root it names one registration, so
    /// what was derived outside the log during an earlier one (the source
    /// index, a worker's report) is started again or refused, even after a
    /// switch back to an earlier root. Derived on replay; not part of the
    /// status reply.
    #[serde(skip)]
    pub(crate) workspace_revisions: BTreeMap<String, u32>,
    /// Writes recorded per workspace since the event log was replayed: the
    /// write generation a check run takes before its tree and carries with
    /// its test results (`record_check.writes_before`). Derived on replay;
    /// in the status reply, one count per workspace, so that `check run`
    /// can read it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) writes: BTreeMap<String, u64>,
    /// Per workspace, then check ID: the per-test results of the records it
    /// holds, for comparing a later run with them (issue #69). Derived on
    /// replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) kept_tests: BTreeMap<String, BTreeMap<String, KeptTests>>,
    /// Per session, the workspace's write count just before the session's
    /// first write since it registered. Derived on replay; not part of the
    /// status reply.
    #[serde(skip)]
    pub(crate) first_writes: BTreeMap<String, u64>,
    /// Per workspace, its sessions' runs of consecutive writes, oldest
    /// first, at most `MAX_WRITE_RUNS`. Derived on replay; not part of the
    /// status reply.
    #[serde(skip)]
    pub(crate) write_runs: BTreeMap<String, Vec<WriteRun>>,
    /// The wait for a current holder per workspace, for the workspaces
    /// whose conflict policy is `wait` (roadmap B28). Derived on replay;
    /// not part of the status reply.
    #[serde(skip)]
    pub(crate) conflict_waits: BTreeMap<String, u32>,
    /// Each session's write refusals not yet settled by an admitted write or
    /// a stop, oldest first, at most `MAX_UNSETTLED`, of the current
    /// generation only. Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) unsettled: BTreeMap<String, Vec<UnsettledRefusal>>,
    /// Versioned keys and the bases refusals recorded (ADR 0043, "The
    /// unit"). Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) units: Units,
    /// Worked examples per workspace, at most `MAX_EXAMPLES` (roadmap C11).
    /// Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) examples: BTreeMap<String, Vec<Example>>,
    /// Per workspace, then example ID: the sessions it was offered to,
    /// oldest first, at most `OFFERED_SESSIONS`. Derived on replay; not part
    /// of the status reply.
    #[serde(skip)]
    pub(crate) example_offers: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

/// What code outside the core may read of the derived fields, and the two
/// changes it makes to a state it holds.
impl State {
    /// Set the generation a reply was answered in, on a state a client put
    /// together from that reply's pages.
    pub fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    /// Each session's activity, to reshape for an older client.
    pub fn activities_mut(&mut self) -> impl Iterator<Item = &mut SessionActivity> {
        self.activity.values_mut()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn workspaces(&self) -> &BTreeMap<WorkspaceId, Workspace> {
        &self.workspaces
    }

    pub fn sessions(&self) -> &BTreeMap<SessionId, Session> {
        &self.sessions
    }

    pub fn intents(&self) -> &BTreeMap<String, Intent> {
        &self.intents
    }

    pub fn leases(&self) -> &BTreeMap<String, Lease> {
        &self.leases
    }

    pub fn session_liveness(&self) -> &BTreeMap<String, SessionLiveness> {
        &self.session_liveness
    }

    pub fn workspace_git(&self) -> &BTreeMap<String, WorkspaceGit> {
        &self.workspace_git
    }

    pub fn activity(&self) -> &BTreeMap<String, SessionActivity> {
        &self.activity
    }

    pub fn checks(&self) -> &BTreeMap<String, Vec<CheckRecord>> {
        &self.checks
    }

    pub fn messages(&self) -> &BTreeMap<String, Vec<Message>> {
        &self.messages
    }

    pub fn scan_coverage(&self) -> &BTreeMap<String, ScanCoverage> {
        &self.scan_coverage
    }

    pub fn test_learning(&self) -> &BTreeMap<String, TestLearning> {
        &self.test_learning
    }

    pub fn remote_peers(&self) -> &BTreeMap<String, RemotePeer> {
        &self.remote_peers
    }

    /// Holds a teammate's publication under `workspace:participant`, for a
    /// test that builds a state without replaying the events behind it.
    pub fn insert_remote_peer(&mut self, key: String, peer: RemotePeer) {
        self.remote_peers.insert(key, peer);
    }

    pub fn renames(&self) -> &BTreeMap<String, Vec<Rename>> {
        &self.renames
    }

    pub fn trails(&self) -> &BTreeMap<String, Vec<Trail>> {
        &self.trails
    }

    pub fn clock_anchor(&self) -> Option<ClockAnchor> {
        self.clock_anchor
    }

    pub fn refusals(&self) -> &[RecentRefusal] {
        &self.refusals
    }

    pub fn path_refusals(&self) -> &[PathRefusal] {
        &self.path_refusals
    }

    pub fn workspace_revisions(&self) -> &BTreeMap<String, u32> {
        &self.workspace_revisions
    }

    pub fn kept_tests(&self) -> &BTreeMap<String, BTreeMap<String, KeptTests>> {
        &self.kept_tests
    }

    pub fn first_writes(&self) -> &BTreeMap<String, u64> {
        &self.first_writes
    }

    pub fn write_runs(&self) -> &BTreeMap<String, Vec<WriteRun>> {
        &self.write_runs
    }

    pub fn unsettled(&self) -> &BTreeMap<String, Vec<UnsettledRefusal>> {
        &self.unsettled
    }
    pub fn turn_queues(&self) -> &BTreeMap<String, Vec<TurnWaiter>> {
        &self.turn_queues
    }

    pub fn interface_notices(&self) -> &BTreeMap<String, Vec<InterfaceNotice>> {
        &self.interface_notices
    }

    pub fn checkouts(&self) -> &BTreeMap<String, Vec<CheckoutChange>> {
        &self.checkouts
    }

    pub fn scan_failures(&self) -> &BTreeMap<String, ScanFailure> {
        &self.scan_failures
    }

    pub fn uninstalled_hosts(&self) -> &BTreeMap<String, UninstalledHost> {
        &self.uninstalled_hosts
    }

    pub fn checkout_runs(&self) -> &BTreeMap<String, Vec<CheckoutRun>> {
        &self.checkout_runs
    }

    pub fn message_history(&self) -> &BTreeMap<String, Vec<Message>> {
        &self.message_history
    }

    pub fn dropped_messages(&self) -> &BTreeMap<String, Vec<String>> {
        &self.dropped_messages
    }

    pub fn retracted_notices(&self) -> &BTreeMap<String, Vec<RetractedMessage>> {
        &self.retracted_notices
    }

    pub fn remote_links(&self) -> &BTreeMap<String, RemoteLink> {
        &self.remote_links
    }

    pub fn landings(&self) -> &BTreeMap<String, Vec<Landing>> {
        &self.landings
    }

    pub fn turns(&self) -> &BTreeMap<String, Turn> {
        &self.turns
    }

    pub fn notes(&self) -> &BTreeMap<String, Vec<Note>> {
        &self.notes
    }

    pub fn uncoordinated(&self) -> &BTreeMap<String, Vec<UncoordinatedChange>> {
        &self.uncoordinated
    }

    pub fn auto_checks(&self) -> &BTreeMap<String, AutoCheck> {
        &self.auto_checks
    }

    pub fn check_notices(&self) -> &BTreeMap<String, Vec<CheckNotice>> {
        &self.check_notices
    }

    pub fn presence(&self) -> &BTreeMap<String, PresenceSetting> {
        &self.presence
    }

    pub fn adoptions(&self) -> &BTreeMap<String, Adoption> {
        &self.adoptions
    }

    pub fn writes(&self) -> &BTreeMap<String, u64> {
        &self.writes
    }
}

/// A snapshot as stored: the state, and the derived fields the state leaves
/// out of every reply (`#[serde(skip)]`), which a start from the snapshot
/// must still have. A field skipped in the state and missing here makes the
/// snapshot check refuse the compaction.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotRecord {
    state: State,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    witnessed_hosts: BTreeMap<String, crate::ProcessIdentity>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    reported_writes: BTreeMap<String, Vec<crate::TouchedPath>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clock_anchor: Option<ClockAnchor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refusals: Vec<RecentRefusal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    path_refusals: Vec<PathRefusal>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    workspace_revisions: BTreeMap<String, u32>,
    /// The test results kept per workspace and check, for classifying a
    /// later run's failures (ADR 0030).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    kept_tests: BTreeMap<String, BTreeMap<String, KeptTests>>,
    /// Each session's write count before its first write (ADR 0030).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    first_writes: BTreeMap<String, u64>,
    /// Each workspace's runs of consecutive writes (ADR 0030).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    write_runs: BTreeMap<String, Vec<WriteRun>>,
    /// Each workspace's wait for a current holder (ADR 0036).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    conflict_waits: BTreeMap<String, u32>,
    /// Each session's refusals not yet settled (ADR 0036).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    unsettled: BTreeMap<String, Vec<UnsettledRefusal>>,
    /// Each workspace's remembered renames (roadmap D7).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    renames: BTreeMap<String, Vec<Rename>>,
    /// Each workspace's trails of ended sessions (roadmap C9).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    trails: BTreeMap<String, Vec<Trail>>,
    /// Versioned keys (ADR 0043).
    #[serde(default, skip_serializing_if = "Units::is_empty")]
    units: Units,
    /// Each workspace's worked examples (roadmap C11).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    examples: BTreeMap<String, Vec<Example>>,
    /// The sessions each worked example was offered to (roadmap C11).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    example_offers: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

impl SnapshotRecord {
    pub fn of(state: &State) -> Self {
        Self {
            state: state.clone(),
            witnessed_hosts: state.witnessed_hosts.clone(),
            reported_writes: state.reported_writes.clone(),
            clock_anchor: state.clock_anchor,
            refusals: state.refusals.clone(),
            path_refusals: state.path_refusals.clone(),
            workspace_revisions: state.workspace_revisions.clone(),
            kept_tests: state.kept_tests.clone(),
            first_writes: state.first_writes.clone(),
            write_runs: state.write_runs.clone(),
            conflict_waits: state.conflict_waits.clone(),
            unsettled: state.unsettled.clone(),
            renames: state.renames.clone(),
            trails: state.trails.clone(),
            units: state.units.clone(),
            examples: state.examples.clone(),
            example_offers: state.example_offers.clone(),
        }
    }
    pub fn into_state(self) -> State {
        let mut state = self.state;
        state.witnessed_hosts = self.witnessed_hosts;
        state.reported_writes = self.reported_writes;
        state.clock_anchor = self.clock_anchor;
        state.refusals = self.refusals;
        state.path_refusals = self.path_refusals;
        state.workspace_revisions = self.workspace_revisions;
        state.kept_tests = self.kept_tests;
        state.first_writes = self.first_writes;
        state.write_runs = self.write_runs;
        state.conflict_waits = self.conflict_waits;
        state.unsettled = self.unsettled;
        state.renames = self.renames;
        state.trails = self.trails;
        state.units = self.units;
        state.examples = self.examples;
        state.example_offers = self.example_offers;
        state
    }
}
