use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::HeldRename;

use crate::{
    Adoption, AnchorState, BranchObservation, CheckoutChange, CheckoutRun, ClockAnchor, Delivery,
    DiskObservation, Intent, InterfaceNotice, Lease, Message, Note, NoteAnchor, NoticeVia,
    Observation, ObservedFile, Policy, PolicyCase, RefusalKind, ScanCoverage, ScanFailure, Session,
    SessionLiveness, SettledOutcome, SourceOrigin, Stamp, UncoordinatedChange, UninstalledHost,
    WaitResult, Workspace, WorkspaceGit,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    Booted {
        generation: u64,
    },
    ClockAnchored {
        anchor: ClockAnchor,
    },
    LeaseKept {
        lease_id: String,
    },
    WriteRefused {
        session_id: String,
        workspace_id: String,
        kind: RefusalKind,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer_session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        renamed: Vec<HeldRename>,
        at_ms: u64,
        generation: u64,
    },
    WriteWaited {
        session_id: String,
        workspace_id: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder_session_id: Option<String>,
        waited_ms: u64,
        result: WaitResult,
        at_ms: u64,
        generation: u64,
    },
    RefusalSettled {
        session_id: String,
        workspace_id: String,
        kind: RefusalKind,
        paths: Vec<String>,
        refused_at_ms: u64,
        outcome: SettledOutcome,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ms_to_next_admitted: Option<u64>,
        at_ms: u64,
        generation: u64,
    },
    PolicySet {
        workspace_id: String,
        case: PolicyCase,
        policy: Policy,
        wait_ms: u32,
    },
    WorkspaceRegistered {
        workspace: Workspace,
    },
    WorkspaceMoved {
        workspace: Workspace,
        from_root: String,
    },
    WorkspaceRemoved {
        workspace_id: String,
    },
    SessionRegistered {
        session: Session,
    },
    SessionLivenessObserved {
        liveness: SessionLiveness,
    },
    SessionResumed {
        exited: crate::ProcessIdentity,
        liveness: SessionLiveness,
    },
    SessionSeen {
        session_id: String,
        at_ms: u64,
        generation: u64,
    },
    IntentSet {
        intent: Intent,
    },
    IntentEnded {
        session_id: String,
    },
    LeaseGranted {
        lease: Lease,
    },
    LeaseCompleted {
        lease_id: String,
    },
    LeaseExpired {
        lease_id: String,
    },
    OperationObserved {
        observation: Observation,
    },
    DiskObserved {
        observation: DiskObservation,
    },
    BranchObserved {
        observation: BranchObservation,
    },
    WorkspaceGitObserved {
        git: WorkspaceGit,
    },
    SessionPrompted {
        session_id: String,
        summary: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        line_digests: Vec<String>,
        at_ms: u64,
        generation: u64,
    },
    PromptTargetsSet {
        session_id: String,
        paths: Vec<String>,
        at_ms: u64,
        generation: u64,
    },
    SessionEnded {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ended_by: Option<String>,
    },
    SessionAdopted {
        adoption: Adoption,
    },
    SessionStopped {
        session_id: String,
        released: Vec<String>,
        failure: Option<String>,
        at_ms: u64,
        generation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt_id: Option<String>,
    },
    ToolBatchObserved {
        session_id: String,
        operation_ids: Vec<String>,
        calls: u32,
        at_ms: u64,
        generation: u64,
    },
    BriefingDelivered {
        session_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        told: Vec<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        told_at_ms: Option<u64>,
    },
    ContextAdded {
        session_id: String,
        bytes: u64,
        turn: bool,
        generation: u64,
    },
    ToldForgotten {
        session_id: String,
        keys: Vec<u64>,
    },
    InflightDelivered {
        session_id: String,
        keys: Vec<String>,
    },
    InterfaceAlerted {
        session_id: String,
        notice_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        names: BTreeSet<String>,
    },
    InterfaceNoticesTold {
        session_id: String,
        notice_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        names: BTreeSet<String>,
        via: NoticeVia,
    },
    SourceObserved {
        session_id: String,
        files: Vec<ObservedFile>,
        origin: SourceOrigin,
        at_ms: u64,
        generation: u64,
    },
    InterfaceChanged {
        notice: InterfaceNotice,
    },
    Remembered {
        note: Note,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Stamp>,
    },
    Forgotten {
        workspace_id: String,
        note_id: String,
    },
    Decided {
        decision: crate::StandingDecision,
        at: Stamp,
    },
    DecisionForgotten {
        workspace_id: String,
        decision_id: String,
    },
    NoteAnchorChanged {
        workspace_id: String,
        note_id: String,
        anchor: NoteAnchor,
        state: AnchorState,
    },
    MessageSent {
        message: Message,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generation: Option<u64>,
    },
    HandoffOffered {
        workspace_id: String,
        message_id: String,
        session_id: String,
    },
    MessagesRead {
        session_id: String,
        messages: Vec<String>,
        via: Delivery,
        at_ms: u64,
        generation: u64,
    },
    ScanFailed {
        failure: ScanFailure,
    },
    ScanRecovered {
        workspace_id: String,
    },
    ScanCoverageObserved {
        workspace_id: String,
        coverage: Option<ScanCoverage>,
    },
    CheckoutChanged {
        change: CheckoutChange,
    },
    CheckoutRunObserved {
        run: CheckoutRun,
    },
    UncoordinatedChanged {
        change: UncoordinatedChange,
    },
    UncoordinatedDelivered {
        workspace_id: String,
        change_id: String,
        session_id: String,
    },
    HostNotInstalled {
        host: UninstalledHost,
    },
    HostCleared {
        host: String,
    },
}
