//! Builders for the core records and commands that tests construct most, plus
//! shared pure-core state runners, so a new optional field on a record is added
//! here and not in every test that never sets it (issue #375). Include with
//! `#[path = "support/records.rs"] mod records;`.

use std::collections::BTreeSet;

use langspan_core::{
    AnchorState, Arity, CheckReport, CheckResult, Command, Event, FileKind, FileState,
    InflightSymbol, IntentPart, KeyedWrite, LeaseStatus, NoteAnchor, ObservedFile, Outcome,
    PathRegions, Rebased, RemoteWork, SinceFrom, State, SymbolFindings, TestResults, ToSymbol,
    ToolIdentity, TrailFacts, TurnQueueing, TypedMentions, UnitKey, WrittenLines, apply, decide,
};

// ---------------------------------------------------------------------------
// Pure-core state runners
// ---------------------------------------------------------------------------

/// Decides `command`, asserts `decide` left `state` unchanged, applies its
/// events, and returns the outcome and emitted events.
#[allow(dead_code)]
#[track_caller]
pub fn run_events(
    state: &mut State,
    id: &str,
    command: Command,
    now: u64,
) -> (Outcome, Vec<Event>) {
    let before = state.clone();
    let decision = decide(state, &command, id, now);
    assert_eq!(*state, before, "decisions stay pure");
    for event in &decision.events {
        apply(state, event).unwrap();
    }
    (decision.outcome, decision.events)
}

/// Decides `command`, asserts `decide` left `state` unchanged, applies its
/// events, and returns the outcome.
#[allow(dead_code)]
#[track_caller]
pub fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    run_events(state, id, command, now).0
}

/// Asserts `outcome` is not `Outcome::Error` and returns it.
#[allow(dead_code)]
#[track_caller]
pub fn ok(outcome: Outcome) -> Outcome {
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    outcome
}

/// Runs `command` against `state`, asserts it does not return `Outcome::Error`,
/// and returns the outcome.
#[allow(dead_code)]
#[track_caller]
pub fn run_ok(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    ok(run(state, id, command, now))
}

/// Returns a `State` booted at generation 1.
#[allow(dead_code)]
pub fn booted() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    state
}

/// Returns a `State` booted at generation 1 with `workspace` at `root` and
/// each named session registered in it.
#[allow(dead_code)]
pub fn ready_with(workspace_id: &str, root: &str, sessions: &[&str]) -> State {
    let mut state = booted();
    run_ok(&mut state, "w", workspace(workspace_id, root), 0);
    for id in sessions {
        run_ok(
            &mut state,
            &format!("s-{id}"),
            session(*id, workspace_id),
            0,
        );
    }
    state
}

/// Returns a `Command::WorkspaceRegister` for `workspace_id` at `root`.
#[allow(dead_code)]
pub fn workspace(workspace_id: impl Into<String>, root: impl Into<String>) -> Command {
    Command::WorkspaceRegister {
        workspace_id: workspace_id.into(),
        root: root.into(),
    }
}

/// Returns a default `Command::SessionRegister` for `session_id` in `workspace_id`.
#[allow(dead_code)]
pub fn session(session_id: impl Into<String>, workspace_id: impl Into<String>) -> Command {
    SessionRegister::default().of(session_id, workspace_id)
}

/// Returns an `ObservedFile` present on disk with `digest` as a regular file.
#[allow(dead_code)]
pub fn present(path: impl Into<String>, digest: impl Into<String>) -> ObservedFile {
    ObservedFile {
        path: path.into(),
        state: FileState::Present {
            digest: digest.into(),
            kind: FileKind::Regular,
        },
    }
}

/// Returns an `ObservedFile` missing from disk.
#[allow(dead_code)]
pub fn missing(path: impl Into<String>) -> ObservedFile {
    ObservedFile {
        path: path.into(),
        state: FileState::Missing,
    }
}

/// Returns a `ToolIdentity` from its four fields.
#[allow(dead_code)]
pub fn tool(
    operation_id: impl Into<String>,
    source: impl Into<String>,
    tool: impl Into<String>,
    input_digest: impl Into<String>,
) -> ToolIdentity {
    ToolIdentity {
        operation_id: operation_id.into(),
        source: source.into(),
        tool: tool.into(),
        input_digest: input_digest.into(),
    }
}

// ---------------------------------------------------------------------------
// Core record builders
// ---------------------------------------------------------------------------

/// Optional fields of `langspan_core::Workspace`.
#[derive(Default)]
#[allow(dead_code)]
pub struct Workspace {
    pub verified_overlaps: Vec<String>,
}

#[allow(dead_code)]
impl Workspace {
    /// Builds a `langspan_core::Workspace`.
    pub fn of(
        self,
        workspace_id: impl Into<String>,
        root: impl Into<String>,
    ) -> langspan_core::Workspace {
        let Workspace { verified_overlaps } = self;
        langspan_core::Workspace {
            workspace_id: workspace_id.into(),
            root: root.into(),
            verified_overlaps,
        }
    }
}

/// Optional fields of `langspan_core::Session`. Defaults to generation 1.
#[allow(dead_code)]
pub struct Session {
    pub generation: u64,
    pub parent: Option<String>,
    pub headless: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            generation: 1,
            parent: None,
            headless: false,
        }
    }
}

#[allow(dead_code)]
impl Session {
    /// Builds a `langspan_core::Session`.
    pub fn of(
        self,
        session_id: impl Into<String>,
        workspace_id: impl Into<String>,
    ) -> langspan_core::Session {
        let Session {
            generation,
            parent,
            headless,
        } = self;
        langspan_core::Session {
            session_id: session_id.into(),
            workspace_id: workspace_id.into(),
            generation,
            parent,
            headless,
        }
    }
}

/// Optional fields of `langspan_core::Lease`. Defaults to generation 1,
/// `expires_at_ms: 1000`, and `LeaseStatus::Active`.
#[allow(dead_code)]
pub struct Lease {
    pub paths: Vec<String>,
    pub generation: u64,
    pub expires_at_ms: u64,
    pub status: LeaseStatus,
    pub operation: Option<ToolIdentity>,
    pub base_unknown: Vec<String>,
    pub regions: Vec<PathRegions>,
    pub renamed_to: Vec<UnitKey>,
    pub rebased: Vec<Rebased>,
}

impl Default for Lease {
    fn default() -> Self {
        Self {
            paths: Vec::new(),
            generation: 1,
            expires_at_ms: 1000,
            status: LeaseStatus::Active,
            operation: None,
            base_unknown: Vec::new(),
            regions: Vec::new(),
            renamed_to: Vec::new(),
            rebased: Vec::new(),
        }
    }
}

#[allow(dead_code)]
impl Lease {
    /// Builds a `langspan_core::Lease`.
    pub fn of(
        self,
        lease_id: impl Into<String>,
        session_id: impl Into<String>,
        workspace_id: impl Into<String>,
    ) -> langspan_core::Lease {
        let Lease {
            paths,
            generation,
            expires_at_ms,
            status,
            operation,
            base_unknown,
            regions,
            renamed_to,
            rebased,
        } = self;
        langspan_core::Lease {
            lease_id: lease_id.into(),
            session_id: session_id.into(),
            workspace_id: workspace_id.into(),
            paths,
            generation,
            expires_at_ms,
            status,
            operation,
            base_unknown,
            regions,
            renamed_to,
            rebased,
        }
    }
}

/// Optional fields of `langspan_core::Intent`. Defaults to generation 1.
#[allow(dead_code)]
pub struct Intent {
    pub paths: Vec<String>,
    pub summary: String,
    pub generation: u64,
    pub changes: Vec<String>,
    pub reads: Vec<String>,
    pub parts: Vec<IntentPart>,
}

impl Default for Intent {
    fn default() -> Self {
        Self {
            paths: Vec::new(),
            summary: String::new(),
            generation: 1,
            changes: Vec::new(),
            reads: Vec::new(),
            parts: Vec::new(),
        }
    }
}

#[allow(dead_code)]
impl Intent {
    /// Builds a `langspan_core::Intent`.
    pub fn of(
        self,
        session_id: impl Into<String>,
        workspace_id: impl Into<String>,
    ) -> langspan_core::Intent {
        let Intent {
            paths,
            summary,
            generation,
            changes,
            reads,
            parts,
        } = self;
        langspan_core::Intent {
            session_id: session_id.into(),
            workspace_id: workspace_id.into(),
            paths,
            summary,
            generation,
            changes,
            reads,
            parts,
        }
    }
}

/// Optional fields of `langspan_core::Note`.
#[derive(Default)]
#[allow(dead_code)]
pub struct Note {
    pub author: Option<String>,
    pub paths: Vec<String>,
    pub anchor: Option<NoteAnchor>,
    pub anchor_state: Option<AnchorState>,
    pub tags: Vec<String>,
}

#[allow(dead_code)]
impl Note {
    /// Builds a `langspan_core::Note`.
    pub fn of(
        self,
        note_id: impl Into<String>,
        workspace_id: impl Into<String>,
        text: impl Into<String>,
    ) -> langspan_core::Note {
        let Note {
            author,
            paths,
            anchor,
            anchor_state,
            tags,
        } = self;
        langspan_core::Note {
            note_id: note_id.into(),
            workspace_id: workspace_id.into(),
            author,
            text: text.into(),
            paths,
            anchor,
            anchor_state,
            tags,
        }
    }
}

/// Optional fields of `langspan_core::InterfaceChange`.
#[derive(Default)]
#[allow(dead_code)]
pub struct Change {
    pub before: Option<String>,
    pub after: Option<String>,
    pub after_name: Option<String>,
    pub before_name: Option<String>,
    pub evidence: Option<String>,
    pub before_path: Option<String>,
    pub private: bool,
    pub before_arity: Option<Arity>,
    pub after_arity: Option<Arity>,
    pub before_count: Option<u32>,
    pub after_count: Option<u32>,
}

#[allow(dead_code)]
impl Change {
    /// Builds a `langspan_core::InterfaceChange`.
    pub fn of(
        self,
        name: impl Into<String>,
        kind: impl Into<String>,
        change: impl Into<String>,
    ) -> langspan_core::InterfaceChange {
        let Change {
            before,
            after,
            after_name,
            before_name,
            evidence,
            before_path,
            private,
            before_arity,
            after_arity,
            before_count,
            after_count,
        } = self;
        langspan_core::InterfaceChange {
            name: name.into(),
            kind: kind.into(),
            change: change.into(),
            before,
            after,
            after_name,
            before_name,
            evidence,
            before_path,
            private,
            before_arity,
            after_arity,
            before_count,
            after_count,
        }
    }
}

/// Optional fields of `langspan_core::CheckRecord`. Defaults to generation 1.
#[allow(dead_code)]
pub struct Check {
    pub head_oid: Option<String>,
    pub inputs: Vec<String>,
    pub duration_ms: u64,
    pub recorded_ms: u64,
    pub generation: u64,
    pub changed_since: bool,
    pub symbol_findings: Option<Box<SymbolFindings>>,
}

impl Default for Check {
    fn default() -> Self {
        Self {
            head_oid: None,
            inputs: Vec::new(),
            duration_ms: 0,
            recorded_ms: 0,
            generation: 1,
            changed_since: false,
            symbol_findings: None,
        }
    }
}

#[allow(dead_code)]
impl Check {
    /// Builds a `langspan_core::CheckRecord`.
    pub fn of(
        self,
        check_id: impl Into<String>,
        workspace_id: impl Into<String>,
        name: impl Into<String>,
        command: impl Into<String>,
        tree_oid: impl Into<String>,
        result: CheckResult,
    ) -> langspan_core::CheckRecord {
        let Check {
            head_oid,
            inputs,
            duration_ms,
            recorded_ms,
            generation,
            changed_since,
            symbol_findings,
        } = self;
        langspan_core::CheckRecord {
            check_id: check_id.into(),
            workspace_id: workspace_id.into(),
            name: name.into(),
            command: command.into(),
            tree_oid: tree_oid.into(),
            head_oid,
            inputs,
            result,
            duration_ms,
            recorded_ms,
            generation,
            changed_since,
            symbol_findings,
        }
    }
}

/// Optional fields of `langspan_core::Publication`.
#[derive(Default)]
#[allow(dead_code)]
pub struct Publication {
    pub work: Vec<RemoteWork>,
    pub withdrawn: bool,
    pub messages: Vec<langspan_core::RemoteMessage>,
}

#[allow(dead_code)]
impl Publication {
    /// Builds a `langspan_core::Publication`.
    pub fn of(
        self,
        participant: impl Into<String>,
        name: impl Into<String>,
        sequence: u64,
    ) -> langspan_core::Publication {
        let Publication {
            work,
            withdrawn,
            messages,
        } = self;
        langspan_core::Publication {
            participant: participant.into(),
            name: name.into(),
            sequence,
            work,
            withdrawn,
            messages,
        }
    }
}

/// Optional fields of `langspan_core::RemoteMessage`.
#[derive(Default)]
#[allow(dead_code)]
pub struct RemoteMessage {
    pub from: Option<String>,
    pub to: Option<String>,
    pub paths: Vec<String>,
}

#[allow(dead_code)]
impl RemoteMessage {
    /// Builds a `langspan_core::RemoteMessage`.
    pub fn of(
        self,
        message_id: impl Into<String>,
        text: impl Into<String>,
    ) -> langspan_core::RemoteMessage {
        let RemoteMessage { from, to, paths } = self;
        langspan_core::RemoteMessage {
            message_id: message_id.into(),
            from,
            to,
            text: text.into(),
            paths,
        }
    }
}

// ---------------------------------------------------------------------------
// Command builders
// ---------------------------------------------------------------------------

/// The settings of a `Command::Brief` other than the session. The default is
/// the quiet, undelivered look: no peers, nothing remembered as told.
#[derive(Default)]
#[allow(dead_code)] // Each test file sets only some fields and uses one builder method.
pub struct Brief {
    pub max_peers: u32,
    pub deliver: bool,
    pub mid_turn: bool,
    pub recent: bool,
    pub recent_window_ms: Option<u64>,
    pub mcp: bool,
    pub left: Vec<String>,
    pub changes_only: bool,
    pub confirm: bool,
    pub confirm_messages: bool,
    pub confirm_inflight: bool,
    pub remote_messages: bool,
}

#[allow(dead_code)]
impl Brief {
    /// The command for `session`. It lists every field, so a new field on
    /// `Command::Brief` is a compile error here and nowhere else.
    pub fn of(self, session: impl Into<String>) -> Command {
        let Brief {
            max_peers,
            deliver,
            mid_turn,
            recent,
            recent_window_ms,
            mcp,
            left,
            changes_only,
            confirm,
            confirm_messages,
            confirm_inflight,
            remote_messages,
        } = self;
        Command::Brief {
            session_id: session.into(),
            max_peers,
            deliver,
            mid_turn,
            recent,
            recent_window_ms,
            mcp,
            left,
            changes_only,
            confirm,
            confirm_messages,
            confirm_inflight,
            remote_messages,
        }
    }
}

/// The settings of a `Command::BriefPrepared` other than the session.
#[derive(Default)]
#[allow(dead_code)]
pub struct BriefPrepared {
    pub max_peers: u32,
    pub deliver: bool,
    pub mid_turn: bool,
    pub recent: bool,
    pub recent_window_ms: Option<u64>,
    pub mcp: bool,
    pub left: Vec<String>,
    pub changes_only: bool,
    pub confirm: bool,
    pub remote_messages: bool,
    pub inflight: Vec<InflightSymbol>,
    pub inflight_partial: bool,
    pub mentioned: BTreeSet<String>,
    pub typed: TypedMentions,
}

#[allow(dead_code)]
impl BriefPrepared {
    /// Builds `Command::BriefPrepared` for `session`.
    pub fn of(self, session: impl Into<String>) -> Command {
        let BriefPrepared {
            max_peers,
            deliver,
            mid_turn,
            recent,
            recent_window_ms,
            mcp,
            left,
            changes_only,
            confirm,
            remote_messages,
            inflight,
            inflight_partial,
            mentioned,
            typed,
        } = self;
        Command::BriefPrepared {
            session_id: session.into(),
            max_peers,
            deliver,
            mid_turn,
            recent,
            recent_window_ms,
            mcp,
            left,
            changes_only,
            confirm,
            confirm_messages: false,
            confirm_inflight: false,
            defer_messages: false,
            remote_messages,
            inflight,
            inflight_partial,
            mentioned,
            typed,
        }
    }
}

/// Optional fields of `Command::SessionRegister`.
#[derive(Default)]
#[allow(dead_code)]
pub struct SessionRegister {
    pub parent: Option<String>,
    pub headless: bool,
}

#[allow(dead_code)]
impl SessionRegister {
    /// Builds `Command::SessionRegister` for `session` in `workspace`.
    pub fn of(self, session: impl Into<String>, workspace: impl Into<String>) -> Command {
        let SessionRegister { parent, headless } = self;
        Command::SessionRegister {
            session_id: session.into(),
            workspace_id: workspace.into(),
            parent,
            headless,
        }
    }
}

/// Optional fields of `Command::AdmitTool`.
#[derive(Default)]
#[allow(dead_code)]
pub struct AdmitTool {
    pub base: Vec<ObservedFile>,
    pub regions: Vec<PathRegions>,
    pub overwrites: Vec<WrittenLines>,
    pub whole_file: Vec<String>,
    pub keys: Vec<KeyedWrite>,
    pub called: Vec<String>,
}

#[allow(dead_code)]
impl AdmitTool {
    /// Builds `Command::AdmitTool`.
    pub fn of(
        self,
        session: impl Into<String>,
        paths: Vec<String>,
        ttl_ms: u64,
        operation: ToolIdentity,
    ) -> Command {
        let AdmitTool {
            base,
            regions,
            overwrites,
            whole_file,
            keys,
            called,
        } = self;
        Command::AdmitTool {
            session_id: session.into(),
            paths,
            ttl_ms,
            operation,
            base,
            regions,
            overwrites,
            whole_file,
            keys,
            called,
        }
    }
}

/// Optional fields of `Command::RecordCheck`.
#[derive(Default)]
#[allow(dead_code)]
pub struct RecordCheck {
    pub head_oid: Option<String>,
    pub inputs: Vec<String>,
    pub duration_ms: u64,
    pub report: Option<Box<CheckReport>>,
    pub tests: Option<TestResults>,
    pub rerun: Option<TestResults>,
    pub writes_before: Option<u64>,
    pub command_id: Option<String>,
    pub symbol_findings: Option<Box<SymbolFindings>>,
}

#[allow(dead_code)]
impl RecordCheck {
    /// Builds `Command::RecordCheck`.
    pub fn of(
        self,
        workspace: impl Into<String>,
        name: impl Into<String>,
        command: impl Into<String>,
        tree_oid: impl Into<String>,
        result: CheckResult,
    ) -> Command {
        let RecordCheck {
            head_oid,
            inputs,
            duration_ms,
            report,
            tests,
            rerun,
            writes_before,
            command_id,
            symbol_findings,
        } = self;
        Command::RecordCheck {
            workspace_id: workspace.into(),
            name: name.into(),
            command: command.into(),
            tree_oid: tree_oid.into(),
            head_oid,
            inputs,
            result,
            duration_ms,
            report,
            tests,
            rerun,
            writes_before,
            command_id,
            symbol_findings,
        }
    }
}

/// Optional fields of `Command::SendMessage`.
#[derive(Default)]
#[allow(dead_code)]
pub struct SendMessage {
    pub from: Option<String>,
    pub to: Option<String>,
    pub paths: Vec<String>,
    pub to_paths: Vec<String>,
    pub to_symbol: Option<ToSymbol>,
    pub remote: bool,
    pub sender_source: Option<String>,
    pub now: bool,
}

#[allow(dead_code)]
impl SendMessage {
    /// Builds `Command::SendMessage` in `workspace` with `text`.
    pub fn of(self, workspace: impl Into<String>, text: impl Into<String>) -> Command {
        let SendMessage {
            from,
            to,
            paths,
            to_paths,
            to_symbol,
            remote,
            sender_source,
            now,
        } = self;
        Command::SendMessage {
            workspace_id: workspace.into(),
            from,
            to,
            text: text.into(),
            paths,
            to_paths,
            to_symbol,
            remote,
            sender_source,
            now,
        }
    }
}

/// Optional fields of `Command::Remember`.
#[derive(Default)]
#[allow(dead_code)]
pub struct Remember {
    pub author: Option<String>,
    pub paths: Vec<String>,
    pub symbol: Option<String>,
    pub tags: Vec<String>,
}

#[allow(dead_code)]
impl Remember {
    /// Builds `Command::Remember` in `workspace` with `text`.
    pub fn of(self, workspace: impl Into<String>, text: impl Into<String>) -> Command {
        let Remember {
            author,
            paths,
            symbol,
            tags,
        } = self;
        Command::Remember {
            workspace_id: workspace.into(),
            author,
            text: text.into(),
            paths,
            symbol,
            tags,
        }
    }
}

/// Optional fields of `Command::SessionEnd`.
#[derive(Default)]
#[allow(dead_code)]
pub struct SessionEnd {
    pub trail: Option<TrailFacts>,
}

#[allow(dead_code)]
impl SessionEnd {
    /// Builds `Command::SessionEnd` for `session`.
    pub fn of(self, session: impl Into<String>) -> Command {
        let SessionEnd { trail } = self;
        Command::SessionEnd {
            session_id: session.into(),
            trail,
        }
    }
}

/// Optional fields of `Command::SessionPrompt`.
#[derive(Default)]
#[allow(dead_code)]
pub struct SessionPrompt {
    pub line_digests: Vec<String>,
}

#[allow(dead_code)]
impl SessionPrompt {
    /// Builds `Command::SessionPrompt` for `session` with `summary`.
    pub fn of(self, session: impl Into<String>, summary: impl Into<String>) -> Command {
        let SessionPrompt { line_digests } = self;
        Command::SessionPrompt {
            session_id: session.into(),
            summary: summary.into(),
            line_digests,
        }
    }
}

/// Optional fields of `Command::SessionStop`.
#[derive(Default)]
#[allow(dead_code)]
pub struct SessionStop {
    pub failure: Option<String>,
    pub prompt_id: Option<String>,
}

#[allow(dead_code)]
impl SessionStop {
    /// Builds `Command::SessionStop` for `session`.
    pub fn of(self, session: impl Into<String>) -> Command {
        let SessionStop { failure, prompt_id } = self;
        Command::SessionStop {
            session_id: session.into(),
            failure,
            prompt_id,
        }
    }
}

/// Optional fields of `Command::Recap`.
#[derive(Default)]
#[allow(dead_code)]
pub struct Recap {
    pub tag: Option<String>,
    pub since: Option<SinceFrom>,
}

#[allow(dead_code)]
impl Recap {
    /// Builds `Command::Recap` for `workspace`.
    pub fn of(self, workspace: impl Into<String>) -> Command {
        let Recap { tag, since } = self;
        Command::Recap {
            workspace_id: workspace.into(),
            tag,
            since,
        }
    }
}

/// Optional fields of `Command::TakeTurn`.
#[derive(Default)]
#[allow(dead_code)]
pub struct TakeTurn {
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub queue: Option<TurnQueueing>,
}

#[allow(dead_code)]
impl TakeTurn {
    /// Builds `Command::TakeTurn` for `workspace`, `onto`, and `ttl_ms`.
    pub fn of(self, workspace: impl Into<String>, onto: impl Into<String>, ttl_ms: u64) -> Command {
        let TakeTurn {
            session_id,
            turn_id,
            queue,
        } = self;
        Command::TakeTurn {
            workspace_id: workspace.into(),
            onto: onto.into(),
            session_id,
            ttl_ms,
            turn_id,
            queue,
        }
    }
}

/// Optional fields of `Command::RemoteEnable`.
#[derive(Default)]
#[allow(dead_code)]
pub struct RemoteEnable {
    pub share_task: bool,
    pub publish_as_branch: bool,
    pub share_messages: bool,
}

#[allow(dead_code)]
impl RemoteEnable {
    /// Builds `Command::RemoteEnable`.
    pub fn of(
        self,
        workspace: impl Into<String>,
        remote: impl Into<String>,
        participant: impl Into<String>,
        name: impl Into<String>,
    ) -> Command {
        let RemoteEnable {
            share_task,
            publish_as_branch,
            share_messages,
        } = self;
        Command::RemoteEnable {
            workspace_id: workspace.into(),
            remote: remote.into(),
            participant: participant.into(),
            name: name.into(),
            share_task,
            publish_as_branch,
            share_messages,
        }
    }
}
