//! The coordination state `apply` folds the event log into, and its stored
//! form. Code outside the core reads it; only `apply` and the constructors
//! here change it.

use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::holds::Holds;
use crate::messages::mail::Mail;
use crate::{
    Adoption, CheckoutChange, CheckoutRun, ClockAnchor, FileState, Intent, InterfaceNotice,
    KnownVersion, Message, Note, RecentRefusal, ScanCoverage, ScanFailure, Session,
    SessionActivity, SessionId, SessionLiveness, UncoordinatedChange, UninstalledHost,
    UnsettledRefusal, Workspace, WorkspaceGit, WorkspaceId,
};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shared<T>(Arc<T>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> From<T> for Shared<T> {
    fn from(part: T) -> Self {
        Self(Arc::new(part))
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

#[cfg(test)]
pub(crate) mod passed {
    use crate::Lease;
    use crate::holds::Holds;
    use crate::state::Shared;
    use std::cell::Cell;
    use std::collections::BTreeMap;

    thread_local!(static PASSED: Cell<usize> = const { Cell::new(0) });

    pub(crate) fn one() {
        PASSED.set(PASSED.get() + 1);
    }

    pub(crate) fn take() -> usize {
        PASSED.take()
    }

    impl<K, V> Shared<BTreeMap<K, V>> {
        pub(crate) fn values(&self) -> impl Iterator<Item = &V> {
            self.0.values().inspect(|_| one())
        }

        pub(crate) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
            self.0.iter().inspect(|_| one())
        }
    }

    impl Holds {
        pub(crate) fn values(&self) -> impl Iterator<Item = &Lease> {
            self.iter().map(|(_, lease)| lease)
        }

        pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &Lease)> {
            let all: &BTreeMap<_, _> = self;
            all.iter().inspect(|_| one())
        }
    }
}

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: serde::Serializer>(&self, writer: S) -> Result<S::Ok, S::Error> {
        T::serialize(self, writer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shared<T> {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        T::deserialize(reader).map(Self::from)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub(crate) generation: u64,
    pub(crate) workspaces: Shared<BTreeMap<WorkspaceId, Workspace>>,
    pub(crate) sessions: Shared<BTreeMap<SessionId, Session>>,
    pub(crate) intents: Shared<BTreeMap<String, Intent>>,
    pub(crate) leases: Shared<Holds>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) session_liveness: Shared<BTreeMap<String, SessionLiveness>>,
    #[serde(skip)]
    pub(crate) witnessed_hosts: Shared<BTreeMap<String, crate::ProcessIdentity>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) workspace_git: Shared<BTreeMap<String, WorkspaceGit>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) activity: Shared<BTreeMap<String, Shared<SessionActivity>>>,
    /// Sessions in a reply, with when its prompt was recorded (issue #714).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) replying: Shared<BTreeMap<String, u64>>,
    /// Interface changes per workspace, newest first, all a briefing may name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) interface_notices: Shared<BTreeMap<String, Vec<InterfaceNotice>>>,
    /// Remembered notes per workspace, newest first, at most `MAX_NOTES`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) notes: Shared<BTreeMap<String, Vec<Note>>>,
    /// Standing decisions per workspace, newest first (roadmap B11).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) decisions: Shared<BTreeMap<String, Vec<crate::RecordedDecision>>>,
    #[serde(default, skip_serializing_if = "Mail::is_empty")]
    pub(crate) messages: Shared<Mail>,
    /// Workspaces whose last scan attempt failed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) scan_failures: Shared<BTreeMap<String, ScanFailure>>,
    /// Workspaces whose last completed scan left something unversioned.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) scan_coverage: Shared<BTreeMap<String, ScanCoverage>>,
    /// Checkout changes per workspace, newest first, all a briefing may name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) checkouts: Shared<BTreeMap<String, Vec<CheckoutChange>>>,
    /// Sessions' shell runs that moved the checkout, per workspace, newest
    /// first: those that explain a held change or may still explain one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) checkout_runs: Shared<BTreeMap<String, Vec<CheckoutRun>>>,
    /// Uncoordinated changes per workspace, newest first, at most
    /// `MAX_UNCOORDINATED`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) uncoordinated: Shared<BTreeMap<String, Vec<UncoordinatedChange>>>,
    /// Agent hosts present on this machine with no LangSpan install that
    /// covers them, by host name (roadmap A7). For the owner; agents are
    /// not told.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) uninstalled_hosts: Shared<BTreeMap<String, UninstalledHost>>,
    /// Ended sessions whose uncommitted work another session took over, by
    /// the ended session's ID (issue #161). One adoption per ended session.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) adoptions: Shared<BTreeMap<String, Adoption>>,
    /// The current generation's clock anchor, once recorded. Derived from
    /// the events on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) clock_anchor: Option<ClockAnchor>,
    /// Recent refusals placed in wall time, newest first, for the status
    /// line (roadmap H2). Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) refusals: Shared<Vec<RecentRefusal>>,
    /// How many times each workspace ID has been moved or removed: its
    /// registration revision. With the root it names one registration, so
    /// what was derived outside the log during an earlier one (the source
    /// index, a worker's report) is started again or refused, even after a
    /// switch back to an earlier root. Derived on replay; not part of the
    /// status reply.
    #[serde(skip)]
    pub(crate) workspace_revisions: Shared<BTreeMap<String, u32>>,
    /// The wait for a current holder per workspace, for the workspaces
    /// whose conflict policy is `wait` (roadmap B28). Derived on replay;
    /// not part of the status reply.
    #[serde(skip)]
    pub(crate) conflict_waits: Shared<BTreeMap<String, u32>>,
    /// Each session's write refusals not yet settled by an admitted write or
    /// a stop, oldest first, at most `MAX_UNSETTLED`, of the current
    /// generation only. Derived on replay; not part of the status reply.
    #[serde(skip)]
    pub(crate) unsettled: Shared<BTreeMap<String, Vec<UnsettledRefusal>>>,
}

/// What code outside the core may read of the derived fields, and the two
/// changes it makes to a state it holds.
impl State {
    /// Set the generation a reply was answered in, on a state a client put
    /// together from that reply's pages.
    pub fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    /// The `changed` files no session knows in the state named, if one is, nor since `from_ms`.
    pub fn unknown_in<'a>(
        &self,
        workspace_id: &str,
        changed: impl IntoIterator<Item = (&'a str, Option<&'a FileState>)>,
        from_ms: Option<u64>,
    ) -> BTreeMap<&'a str, Option<&'a FileState>> {
        let mut changed: BTreeMap<_, _> = changed.into_iter().collect();
        let knows = |version: &KnownVersion, state: Option<&FileState>| {
            state.is_none_or(|state| version.state == *state)
                || from_ms.is_some_and(|from| version.at_ms >= from)
        };
        let sessions = (self.sessions.values()).filter(|s| s.workspace_id == workspace_id);
        for known in sessions.filter_map(|s| Some(&self.activity.get(&s.session_id)?.known)) {
            if known.len() > changed.len() {
                changed.retain(|path, state| !known.get(path).is_some_and(|v| knows(v, *state)));
                continue;
            }
            for version in known.iter() {
                let path = version.path.as_str();
                if (changed.get(path)).is_some_and(|state| knows(version, *state)) {
                    changed.remove(path);
                }
            }
        }
        changed
    }

    pub fn folders(&self, session: Option<&str>) -> Self {
        let session = session.and_then(|id| self.sessions.get_key_value(id));
        let sessions: BTreeMap<_, _> = session
            .map(|(id, held)| (id.clone(), held.clone()))
            .into_iter()
            .collect();
        Self {
            generation: self.generation,
            workspaces: self.workspaces.clone(),
            workspace_git: self.workspace_git.clone(),
            workspace_revisions: self.workspace_revisions.clone(),
            sessions: sessions.into(),
            ..Self::default()
        }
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

    pub fn leases(&self) -> &Holds {
        &self.leases
    }

    pub fn session_liveness(&self) -> &BTreeMap<String, SessionLiveness> {
        &self.session_liveness
    }

    pub fn workspace_git(&self) -> &BTreeMap<String, WorkspaceGit> {
        &self.workspace_git
    }

    pub(crate) fn activity_of(&self, session_id: &str) -> Option<&SessionActivity> {
        self.activity.get(session_id).map(|activity| &**activity)
    }

    pub fn activity(&self) -> &BTreeMap<String, Shared<SessionActivity>> {
        &self.activity
    }

    /// The messages someone is still owed, per workspace, newest first.
    pub fn messages(&self) -> BTreeMap<String, Vec<Message>> {
        self.messages.listed()
    }

    pub fn has_messages(&self) -> bool {
        !self.messages.is_empty()
    }

    pub fn scan_coverage(&self) -> &BTreeMap<String, ScanCoverage> {
        &self.scan_coverage
    }

    pub fn clock_anchor(&self) -> Option<ClockAnchor> {
        self.clock_anchor
    }

    pub fn refusals(&self) -> &[RecentRefusal] {
        &self.refusals
    }

    pub fn workspace_revisions(&self) -> &BTreeMap<String, u32> {
        &self.workspace_revisions
    }

    pub fn unsettled(&self) -> &BTreeMap<String, Vec<UnsettledRefusal>> {
        &self.unsettled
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

    pub fn notes(&self) -> &BTreeMap<String, Vec<Note>> {
        &self.notes
    }

    pub fn uncoordinated(&self) -> &BTreeMap<String, Vec<UncoordinatedChange>> {
        &self.uncoordinated
    }

    pub fn adoptions(&self) -> &BTreeMap<String, Adoption> {
        &self.adoptions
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
    witnessed_hosts: Shared<BTreeMap<String, crate::ProcessIdentity>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clock_anchor: Option<ClockAnchor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refusals: Shared<Vec<RecentRefusal>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    workspace_revisions: Shared<BTreeMap<String, u32>>,
    /// Each workspace's wait for a current holder (ADR 0036).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    conflict_waits: Shared<BTreeMap<String, u32>>,
    /// Each session's refusals not yet settled (ADR 0036).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    unsettled: Shared<BTreeMap<String, Vec<UnsettledRefusal>>>,
}

impl SnapshotRecord {
    pub fn of(state: &State) -> Self {
        Self {
            state: state.clone(),
            witnessed_hosts: state.witnessed_hosts.clone(),
            clock_anchor: state.clock_anchor,
            refusals: state.refusals.clone(),
            workspace_revisions: state.workspace_revisions.clone(),
            conflict_waits: state.conflict_waits.clone(),
            unsettled: state.unsettled.clone(),
        }
    }
    pub fn into_state(self) -> State {
        let mut state = self.state;
        state.witnessed_hosts = self.witnessed_hosts;
        state.clock_anchor = self.clock_anchor;
        state.refusals = self.refusals;
        state.workspace_revisions = self.workspace_revisions;
        state.conflict_waits = self.conflict_waits;
        state.unsettled = self.unsettled;
        crate::messages::mail::settle(&mut state);
        state
    }
}
