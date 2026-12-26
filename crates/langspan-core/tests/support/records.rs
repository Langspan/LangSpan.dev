use langspan_core::{
    AnchorState, Arity, Command, Event, FileKind, FileState, InflightSymbol, LeaseStatus,
    NoteAnchor, ObservedFile, Outcome, PathRegions, State, ToolIdentity, WrittenLines, apply,
    decide,
};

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

#[allow(dead_code)]
#[track_caller]
pub fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    run_events(state, id, command, now).0
}

#[allow(dead_code)]
#[track_caller]
pub fn ok(outcome: Outcome) -> Outcome {
    assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    outcome
}

#[allow(dead_code)]
#[track_caller]
pub fn run_ok(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    ok(run(state, id, command, now))
}

#[allow(dead_code)]
pub fn booted() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    state
}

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

#[allow(dead_code)]
pub fn workspace(workspace_id: impl Into<String>, root: impl Into<String>) -> Command {
    Command::WorkspaceRegister {
        workspace_id: workspace_id.into(),
        root: root.into(),
    }
}

#[allow(dead_code)]
pub fn session(session_id: impl Into<String>, workspace_id: impl Into<String>) -> Command {
    SessionRegister::default().of(session_id, workspace_id)
}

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

#[allow(dead_code)]
pub fn missing(path: impl Into<String>) -> ObservedFile {
    ObservedFile {
        path: path.into(),
        state: FileState::Missing,
    }
}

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

#[derive(Default)]
#[allow(dead_code)]
pub struct Workspace {
    pub verified_overlaps: Vec<String>,
}

#[allow(dead_code)]
impl Workspace {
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
            last_contact_wall_ms: 0,
            contact_origin_ms: None,
            workspace_id: workspace_id.into(),
            generation,
            parent,
            headless,
        }
    }
}

#[allow(dead_code)]
pub struct Lease {
    pub paths: Vec<String>,
    pub generation: u64,
    pub expires_at_ms: u64,
    pub status: LeaseStatus,
    pub operation: Option<ToolIdentity>,
    pub base_unknown: Vec<String>,
    pub regions: Vec<PathRegions>,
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
        }
    }
}

#[allow(dead_code)]
impl Lease {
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
        } = self;
        langspan_core::Lease {
            lease_id: lease_id.into(),
            exclusive_files: false,
            session_id: session_id.into(),
            workspace_id: workspace_id.into(),
            paths,
            generation,
            expires_at_ms,
            status,
            operation,
            base_unknown,
            regions,
        }
    }
}

#[allow(dead_code)]
pub struct Intent {
    pub paths: Vec<String>,
    pub summary: String,
    pub generation: u64,
}

impl Default for Intent {
    fn default() -> Self {
        Self {
            paths: Vec::new(),
            summary: String::new(),
            generation: 1,
        }
    }
}

#[allow(dead_code)]
impl Intent {
    pub fn of(
        self,
        session_id: impl Into<String>,
        workspace_id: impl Into<String>,
    ) -> langspan_core::Intent {
        let Intent {
            paths,
            summary,
            generation,
        } = self;
        langspan_core::Intent {
            expires_at_ms: None,
            session_id: session_id.into(),
            workspace_id: workspace_id.into(),
            paths,
            summary,
            generation,
        }
    }
}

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

#[derive(Default)]
#[allow(dead_code)]
pub struct Brief {
    pub max_peers: u32,
    pub deliver: bool,
    pub mid_turn: bool,
    pub recent: bool,
    pub mcp: bool,
    pub left: Vec<String>,
    pub changes_only: bool,
    pub confirm: bool,
    pub after_shell: bool,
}

#[allow(dead_code)]
impl Brief {
    pub fn of(self, session: impl Into<String>) -> Command {
        let Brief {
            max_peers,
            deliver,
            mid_turn,
            recent,
            mcp,
            left,
            changes_only,
            confirm,
            after_shell,
        } = self;
        Command::Brief {
            session_id: session.into(),
            max_peers,
            deliver,
            mid_turn,
            recent,
            mcp,
            left,
            changes_only,
            confirm,
            after_shell,
        }
    }
}

#[derive(Default)]
#[allow(dead_code)]
pub struct BriefPrepared {
    pub max_peers: u32,
    pub deliver: bool,
    pub mid_turn: bool,
    pub recent: bool,
    pub mcp: bool,
    pub left: Vec<String>,
    pub changes_only: bool,
    pub confirm: bool,
    pub inflight: Vec<InflightSymbol>,
    pub mentioned: langspan_core::Mentioned,
}

#[allow(dead_code)]
impl BriefPrepared {
    pub fn mentioned(uses: &[(&str, &[&str])]) -> langspan_core::Mentioned {
        let owned = |files: &[&str]| files.iter().map(|file| (*file).into()).collect();
        uses.iter()
            .map(|(name, files)| ((*name).to_owned(), owned(files)))
            .collect()
    }

    pub fn of(self, session: impl Into<String>) -> Command {
        let BriefPrepared {
            max_peers,
            deliver,
            mid_turn,
            recent,
            mcp,
            left,
            changes_only,
            confirm,
            inflight,
            mentioned,
        } = self;
        Command::BriefPrepared {
            session_id: session.into(),
            max_peers,
            deliver,
            mid_turn,
            recent,
            mcp,
            left,
            changes_only,
            confirm,
            defer_messages: false,
            inflight,
            mentioned,
        }
    }
}

#[derive(Default)]
#[allow(dead_code)]
pub struct SessionRegister {
    pub parent: Option<String>,
    pub headless: bool,
}

#[allow(dead_code)]
impl SessionRegister {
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

#[derive(Default)]
#[allow(dead_code)]
pub struct AdmitTool {
    pub base: Vec<ObservedFile>,
    pub regions: Vec<PathRegions>,
    pub overwrites: Vec<WrittenLines>,
    pub whole_file: Vec<String>,
    pub called: Vec<String>,
}

#[allow(dead_code)]
impl AdmitTool {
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
            called,
            exclusive_files: false,
            revalidated_from: Vec::new(),
        }
    }
}

#[derive(Default)]
#[allow(dead_code)]
pub struct SendMessage {
    pub from: Option<String>,
    pub to: Option<String>,
    pub paths: Vec<String>,
    pub to_paths: Vec<String>,
    pub sender_source: Option<String>,
}

#[allow(dead_code)]
impl SendMessage {
    pub fn of(self, workspace: impl Into<String>, text: impl Into<String>) -> Command {
        let SendMessage {
            from,
            to,
            paths,
            to_paths,
            sender_source,
        } = self;
        Command::SendMessage {
            workspace_id: workspace.into(),
            from,
            to,
            text: text.into(),
            paths,
            to_paths,
            sender_source,
        }
    }
}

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

#[derive(Default)]
#[allow(dead_code)]
pub struct SessionPrompt {
    pub line_digests: Vec<String>,
}

#[allow(dead_code)]
impl SessionPrompt {
    pub fn of(self, session: impl Into<String>, summary: impl Into<String>) -> Command {
        let SessionPrompt { line_digests } = self;
        Command::SessionPrompt {
            session_id: session.into(),
            summary: summary.into(),
            line_digests,
        }
    }
}

#[derive(Default)]
#[allow(dead_code)]
pub struct SessionStop {
    pub failure: Option<String>,
    pub prompt_id: Option<String>,
}

#[allow(dead_code)]
impl SessionStop {
    pub fn of(self, session: impl Into<String>) -> Command {
        let SessionStop { failure, prompt_id } = self;
        Command::SessionStop {
            session_id: session.into(),
            failure,
            prompt_id,
        }
    }
}
