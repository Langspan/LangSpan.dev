use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::HeldRename;
use crate::{
    AnchorIndex, CallSite, FileState, InflightSymbol, InterfaceChange, LivenessStatus,
    ObservedFile, PathRegions, Policy, PolicyCase, ProcessIdentity, RefusalKind, ScanCoverage,
    SourceOrigin, ToolIdentity, ToolResult, WaitResult, WrittenLines, is_false, is_zero_u64,
};

#[cfg(doc)]
use crate::State;

impl Command {
    pub fn same_request(&self, other: &Command) -> bool {
        fn ageless(command: &Command, other: &Command) -> Option<Command> {
            let mut command = command.clone();
            match &mut command {
                Command::AdmitTool { overwrites, .. } => {
                    for entry in overwrites.iter_mut() {
                        entry.age_ms = 0;
                    }
                }
                Command::ObserveCheckoutRun {
                    finished_ago_ms,
                    finished_clock_ms,
                    ..
                } => {
                    *finished_ago_ms = 0;
                    if matches!(
                        other,
                        Command::ObserveCheckoutRun {
                            finished_clock_ms: None,
                            ..
                        }
                    ) {
                        *finished_clock_ms = None;
                    }
                }
                _ => return None,
            }
            Some(command)
        }
        match (ageless(self, other), ageless(other, self)) {
            (Some(ours), Some(theirs)) => ours == theirs,
            _ => self == other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    WorkspaceRegister {
        workspace_id: String,
        root: String,
    },
    #[serde(skip)]
    WorkspaceRegisterVerified {
        workspace_id: String,
        root: String,
        verified_overlaps: Vec<String>,
    },
    WorkspaceList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    WorkspaceMove {
        workspace_id: String,
        root: String,
        #[serde(default, skip_serializing_if = "is_false")]
        switch: bool,
    },
    #[serde(skip)]
    WorkspaceMoveVerified {
        workspace_id: String,
        root: String,
        verified_overlaps: Vec<String>,
    },
    WorkspaceRemove {
        workspace_id: String,
        #[serde(default, skip_serializing_if = "is_false")]
        apply: bool,
    },
    SessionRegister {
        session_id: String,
        workspace_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        headless: bool,
    },
    ObserveSessionLiveness {
        session_id: String,
        process: ProcessIdentity,
        status: LivenessStatus,
    },
    SessionResume {
        session_id: String,
        process: ProcessIdentity,
        #[serde(skip)]
        exited: Option<ProcessIdentity>,
    },
    SessionSeen {
        session_id: String,
    },
    RecordContext {
        session_id: String,
        bytes: u64,
        #[serde(default, skip_serializing_if = "is_false")]
        turn: bool,
    },
    ConfirmTold {
        session_id: String,
        keys: Vec<u64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notice_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        names: BTreeSet<String>,
    },
    IntentSet {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl_ms: Option<u64>,
        paths: Vec<String>,
        summary: String,
    },
    IntentEnd {
        session_id: String,
    },
    Admit {
        session_id: String,
        paths: Vec<String>,
        ttl_ms: u64,
    },
    AdmitExpected {
        session_id: String,
        paths: Vec<String>,
        ttl_ms: u64,
        expected: Vec<ObservedFile>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        base: Vec<ObservedFile>,
    },
    AdmitTool {
        session_id: String,
        paths: Vec<String>,
        ttl_ms: u64,
        operation: ToolIdentity,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        base: Vec<ObservedFile>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        regions: Vec<PathRegions>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        overwrites: Vec<WrittenLines>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        whole_file: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        called: Vec<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        exclusive_files: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        revalidated_from: Vec<ObservedFile>,
    },
    ObserveSource {
        session_id: String,
        files: Vec<ObservedFile>,
        origin: SourceOrigin,
    },
    ObserveInterface {
        workspace_id: String,
        path: String,
        changes: Vec<InterfaceChange>,
        #[serde(default, skip_serializing_if = "crate::shared::is_false")]
        unwatched: bool,
    },
    Remember {
        workspace_id: String,
        author: Option<String>,
        text: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symbol: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<String>,
    },
    ObserveNoteAnchors {
        workspace_id: String,
    },
    Forget {
        workspace_id: String,
        note_id: String,
    },
    Decide {
        workspace_id: String,
        author: Option<String>,
        text: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        avoid: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sender_source: Option<String>,
    },
    Decisions {
        workspace_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    SendMessage {
        workspace_id: String,
        from: Option<String>,
        to: Option<String>,
        text: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        to_paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sender_source: Option<String>,
    },
    ConfirmMessageOutput {
        session_id: String,
        brief_id: String,
        message_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inflight_keys: Vec<String>,
    },
    ShowMessage {
        workspace_id: String,
        message_id: String,
    },
    Handoff {
        session_id: String,
        text: String,
        paths: Vec<String>,
    },
    ObserveScan {
        workspace_id: String,
        failure: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coverage: Option<ScanCoverage>,
    },
    ObserveCheckout {
        workspace_id: String,
        from_branch: Option<String>,
        to_branch: Option<String>,
        from_head: Option<String>,
        to_head: Option<String>,
        files: u32,
    },
    ObserveCheckoutRun {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
        to_branch: Option<String>,
        to_head: Option<String>,
        ran_ms: u64,
        #[serde(default, skip_serializing_if = "is_zero_u64")]
        finished_ago_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        finished_clock_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "is_false")]
        files_unchanged: bool,
    },
    ObserveUncoordinated {
        workspace_id: String,
        files: Vec<ObservedFile>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scanned_from_ms: Option<u64>,
    },
    ObserveHosts {
        not_installed: Vec<String>,
    },
    Recall {
        workspace_id: String,
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        limit: u32,
    },
    StateSummary {
        #[serde(default)]
        root: Option<String>,
        from_ms: u64,
    },
    WorkspaceAt {
        root: String,
    },
    RecordRefusal {
        session_id: String,
        kind: RefusalKind,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer_session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        renamed: Vec<HeldRename>,
    },
    Policy {
        workspace_id: String,
    },
    SetPolicy {
        workspace_id: String,
        case: PolicyCase,
        policy: Policy,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_ms: Option<u32>,
    },
    Holders {
        session_id: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        base: Vec<ObservedFile>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        regions: Vec<PathRegions>,
    },
    RecordWait {
        session_id: String,
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder_session_id: Option<String>,
        waited_ms: u64,
        result: WaitResult,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed: Vec<ObservedFile>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_digest: Option<String>,
    },
    GraphReferences {
        workspace_id: String,
        name: String,
        limit: u32,
    },
    GraphContext {
        workspace_id: String,
        names: Vec<String>,
        limit: u32,
        session_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        qualifiers: Vec<String>,
    },
    CheckCalls {
        session_id: String,
        calls: Vec<CallSite>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        renamed: Vec<String>,
    },
    AcknowledgeInterface {
        session_id: String,
        notice_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        names: BTreeSet<String>,
    },
    Complete {
        session_id: String,
        lease_id: String,
    },
    Observe {
        session_id: String,
        operation_id: String,
        source: String,
        tool: String,
        paths: Vec<String>,
        result: ToolResult,
        lease_id: Option<String>,
    },
    ObserveTool {
        session_id: String,
        operation: ToolIdentity,
        paths: Vec<String>,
        result: ToolResult,
        lease_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        written: Option<Vec<ObservedFile>>,
    },
    ObserveDisk {
        workspace_id: String,
        path: String,
        before: Option<FileState>,
        after: FileState,
        related_operation_ids: Vec<String>,
    },
    ObserveBranch {
        workspace_id: String,
        branch_ref: String,
        head_oid: Option<String>,
        tree_oid: Option<String>,
    },
    ObserveWorkspaceGit {
        workspace_id: String,
        repository_id: String,
        branch_ref: Option<String>,
    },
    SessionPrompt {
        session_id: String,
        summary: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        line_digests: Vec<String>,
    },
    SetPromptTargets {
        session_id: String,
        paths: Vec<String>,
    },
    EndDeadSession {
        session_id: String,
        ended_by: String,
    },
    SessionEnd {
        session_id: String,
    },
    SessionStop {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failure: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt_id: Option<String>,
    },
    ObserveToolBatch {
        session_id: String,
        operation_ids: Vec<String>,
        calls: u32,
    },
    Brief {
        session_id: String,
        max_peers: u32,
        deliver: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mid_turn: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        recent: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mcp: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        left: Vec<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        changes_only: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        confirm: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        after_shell: bool,
    },
    Adopt {
        session_id: String,
        from: String,
        #[serde(default, skip_serializing_if = "is_false")]
        same_task: bool,
    },
    #[serde(skip)]
    BriefPrepared {
        session_id: String,
        max_peers: u32,
        deliver: bool,
        mid_turn: bool,
        recent: bool,
        mcp: bool,
        left: Vec<String>,
        changes_only: bool,
        #[serde(default)]
        confirm: bool,
        #[serde(default)]
        defer_messages: bool,
        inflight: Vec<InflightSymbol>,
        mentioned: crate::Mentioned,
    },
    #[serde(skip)]
    RememberPrepared {
        workspace_id: String,
        author: Option<String>,
        text: String,
        paths: Vec<String>,
        symbol: Option<String>,
        tags: Vec<String>,
        index: Option<AnchorIndex>,
    },
    #[serde(skip)]
    NoteAnchorsPrepared {
        workspace_id: String,
        index: AnchorIndex,
    },
    #[serde(deserialize_with = "no_fields")]
    Status,
    StatusRecords {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page_bytes: Option<u32>,
    },
    #[serde(deserialize_with = "no_fields")]
    Version,
    Events {
        after: u64,
        limit: u32,
    },
}

fn no_fields<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct NoFields {}
    NoFields::deserialize(deserializer).map(|NoFields {}| ())
}
