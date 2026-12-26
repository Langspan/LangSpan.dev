use serde::{Deserialize, Serialize};

use crate::{
    Adoption, BranchObservation, Briefing, CallBreak, CheckoutChange, CheckoutRun, Conflict,
    ContextUse, DiskObservation, GraphCoverage, Intent, IntentOverlaps, InterfaceImpact,
    InterfaceNotice, Lease, Message, NameContext, NameRef, Note, Observation, PeerCallers,
    PolicyRow, Recall, RecordedEvent, Session, SessionLiveness, ShownMessage, StaleFile, State,
    StatusRecord, StatusSummary, SymbolRef, Workspace, WorkspaceEnding, WorkspaceGit,
    WorkspaceKept, WorkspaceSummary, WrittenLines, is_zero,
};

use crate::RecordedDecision;

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outcome {
    Workspace {
        workspace: Workspace,
    },
    Workspaces {
        workspaces: Vec<WorkspaceSummary>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    WorkspaceMoved {
        workspace: Workspace,
        from_root: String,
        kept: WorkspaceKept,
    },
    WorkspaceRemoval {
        workspace_id: String,
        applied: bool,
        ending: WorkspaceEnding,
    },
    Session {
        session: Session,
    },
    SessionLiveness {
        liveness: SessionLiveness,
    },
    SessionSeen {
        session_id: String,
        last_hook_ms: u64,
    },
    ContextRecorded {
        session_id: String,
        context: ContextUse,
    },
    ToldConfirmed {
        session_id: String,
        confirmed: u32,
    },
    MessageOutputConfirmed {
        session_id: String,
        confirmed: u32,
    },
    Intent {
        intent: Intent,
        #[serde(default, skip_serializing_if = "IntentOverlaps::is_empty")]
        overlaps: IntentOverlaps,
    },
    IntentEnded {
        session_id: String,
    },
    Admitted {
        lease: Lease,
    },
    Conflict {
        holders: Vec<Conflict>,
    },
    Completed {
        lease_id: String,
    },
    Observed {
        observation: Observation,
    },
    DiskObserved {
        observation: DiskObservation,
    },
    BranchObserved {
        observation: BranchObservation,
    },
    Status {
        state: State,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<StatusSummary>,
    },
    StatusRecords {
        records: Vec<StatusRecord>,
        next: Option<String>,
    },
    Events {
        events: Vec<RecordedEvent>,
    },
    WorkspaceGit {
        git: WorkspaceGit,
    },
    SessionPrompted {
        session_id: String,
        #[serde(default, skip_serializing_if = "is_zero")]
        shared_lines: u32,
    },
    PromptTargets {
        session_id: String,
        paths: Vec<String>,
    },
    SessionEnded {
        session_id: String,
    },
    Adopted {
        adoption: Adoption,
        root: String,
        recorded: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        live: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        earlier: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        kept: Vec<String>,
    },
    SessionStopped {
        session_id: String,
        released: Vec<String>,
    },
    ToolBatchObserved {
        session_id: String,
        calls: u32,
    },
    Briefing {
        briefing: Briefing,
    },
    StaleBase {
        stale: Vec<StaleFile>,
    },
    UnreadLines {
        lines: Vec<WrittenLines>,
    },
    InterfaceHeld {
        changes: Vec<InterfaceImpact>,
    },
    SourceObserved {
        session_id: String,
        files: u32,
    },
    InterfaceObserved {
        notice: InterfaceNotice,
    },
    Remembered {
        note: Note,
    },
    NoteAnchorsObserved {
        changed: u32,
    },
    Decided {
        decision: RecordedDecision,
    },
    Decisions {
        decisions: Vec<RecordedDecision>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    Forgotten {
        note_id: String,
        removed: bool,
    },
    MessageSent {
        message: Message,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        now_concerned: Option<Vec<String>>,
    },
    MessageShown {
        message: ShownMessage,
    },
    ScanObserved {
        workspace_id: String,
        failed: bool,
    },
    HostsObserved {
        not_installed: Vec<String>,
    },
    CheckoutObserved {
        change: CheckoutChange,
    },
    CheckoutRunObserved {
        run: CheckoutRun,
    },
    UncoordinatedObserved {
        sessions: Vec<String>,
        paths: Vec<String>,
    },
    Recall {
        recall: Recall,
    },
    StateSummary {
        summary: crate::StateSummary,
    },
    WorkspaceAt {
        workspace: Option<Workspace>,
    },
    RefusalRecorded {
        session_id: String,
    },
    Policy {
        workspace_id: String,
        rows: Vec<PolicyRow>,
    },
    Holders {
        holders: Vec<Conflict>,
    },
    WaitRecorded {
        session_id: String,
    },
    Version {
        version: String,
        pid: u32,
    },
    Graph {
        symbols: Vec<SymbolRef>,
        references: Vec<NameRef>,
        coverage: GraphCoverage,
        truncated: bool,
    },
    GraphContext {
        matches: Vec<NameContext>,
        coverage: GraphCoverage,
    },
    CallBreaks {
        breaks: Vec<CallBreak>,
        coverage: GraphCoverage,
        ready: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        callers: Vec<PeerCallers>,
        #[serde(default, skip_serializing_if = "is_zero")]
        unchecked: u32,
    },
    InterfaceAcknowledged {
        session_id: String,
        notice_ids: Vec<String>,
    },
    Error {
        code: String,
        message: String,
    },
}
