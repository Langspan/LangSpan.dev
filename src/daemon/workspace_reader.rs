use super::{index_queries, prepare, repository, unix};
use crate::{
    graph::Index,
    protocol::{PROTOCOL_VERSION, Response},
    store::Store,
};
use langspan_core::{Command, ErrorCode, Standings, State};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

pub(super) enum Inputs {
    None,
    Prepared(Box<Command>),
    Workspace(Box<WorkspaceRead>),
    CallCheck(Standings, Option<index_queries::RenameCallers>),
    Answer(Box<Response>),
}

pub(super) struct WorkspaceRead {
    pub(super) prepared: Result<Command, (ErrorCode, String)>,
    pub(super) repository: Option<Command>,
}

impl Inputs {
    pub(super) fn into_call_check(self) -> (Standings, Option<index_queries::RenameCallers>) {
        match self {
            Self::CallCheck(standings, callers) => (standings, callers),
            _ => Default::default(),
        }
    }

    pub(super) fn standings(&self) -> &Standings {
        static EMPTY: Standings = Standings::new();
        match self {
            Self::CallCheck(standings, _) => standings,
            _ => &EMPTY,
        }
    }
}

enum Read {
    Workspace,
    WriteCheck,
    Symbol,
    Renames,
    Standings(String, Vec<langspan_core::StandingQuestion>),
}

impl Read {
    fn for_command(state: &State, command: &Command) -> Option<Self> {
        let (session_id, questions) = match command {
            Command::WorkspaceRegister { .. } | Command::WorkspaceMove { .. } => {
                return Some(Self::Workspace);
            }
            Command::CheckWrite { .. } => return Some(Self::WriteCheck),
            Command::CheckCalls { renamed, .. } if !renamed.is_empty() => {
                return Some(Self::Renames);
            }
            Command::GraphSymbol { detail: true, .. } => return Some(Self::Symbol),
            Command::CheckCalls {
                session_id, calls, ..
            } if !calls.is_empty() => (
                session_id,
                langspan_core::standing_questions(state, session_id, calls, unix::now_ms()),
            ),
            Command::AdmitTool {
                session_id, called, ..
            } if !called.is_empty() => (
                session_id,
                langspan_core::standing_questions(
                    state,
                    session_id,
                    &prepare::called_sites(called),
                    unix::now_ms(),
                ),
            ),
            _ => return None,
        };
        questions
            .ok()
            .filter(|questions| !questions.is_empty())
            .map(|questions| Self::Standings(session_id.clone(), questions))
    }

    fn perform(
        self,
        state: &State,
        directory: &Path,
        graph: Option<&Index>,
        request: &crate::protocol::Request,
    ) -> Inputs {
        let id = &request.request_id;
        let command = &request.command;
        match (self, command) {
            (Self::Workspace, _) => {
                if let Command::WorkspaceRegister { workspace_id, root } = command
                    && workspace_id.starts_with("lsh1-root-")
                    && let Ok(canonical) = std::fs::canonicalize(root)
                    && let Some(existing) = state.workspaces().values().find(|existing| {
                        existing.workspace_id != *workspace_id
                            && (Path::new(&existing.root) == canonical
                                || crate::git::observer::same_root(
                                    Path::new(&existing.root),
                                    &canonical,
                                ))
                    })
                {
                    return Inputs::Answer(Box::new(Response {
                        version: PROTOCOL_VERSION,
                        request_id: id.clone(),
                        replayed: false,
                        generation: state.generation(),
                        lease_valid: None,
                        outcome: langspan_core::Outcome::Workspace {
                            workspace: existing.clone(),
                        },
                    }));
                }
                let prepared = match command {
                    Command::WorkspaceMove {
                        workspace_id,
                        root,
                        switch,
                    } => prepare::prepare_move(state, workspace_id, root, *switch),
                    Command::WorkspaceRegister { workspace_id, root } => {
                        prepare::prepare_register(state, workspace_id, root)
                            .map_err(|e| (ErrorCode::InvalidPath, e.to_string()))
                    }
                    _ => Err((ErrorCode::Internal, "invalid workspace read".into())),
                };
                let repository = match &prepared {
                    Ok(Command::WorkspaceRegisterVerified {
                        workspace_id, root, ..
                    }) if !state.workspaces().contains_key(workspace_id) => {
                        repository::read(workspace_id, root)
                    }
                    _ => None,
                };
                Inputs::Workspace(Box::new(WorkspaceRead {
                    prepared,
                    repository,
                }))
            }
            (
                Self::WriteCheck,
                Command::CheckWrite {
                    session_id,
                    paths,
                    symbols,
                },
            ) => Inputs::Answer(Box::new(index_queries::check_write(
                state,
                graph,
                directory,
                id.clone(),
                (session_id, paths, symbols),
            ))),
            (Self::Symbol, _) => Inputs::Answer(Box::new(
                match index_queries::graph_query(graph, state, command) {
                    Ok(outcome) => Response {
                        version: PROTOCOL_VERSION,
                        request_id: id.clone(),
                        replayed: false,
                        generation: state.generation(),
                        lease_valid: None,
                        outcome,
                    },
                    Err(why) => unix::error(
                        id.clone(),
                        state.generation(),
                        ErrorCode::IndexUnavailable,
                        why,
                    ),
                },
            )),
            (
                Self::Renames,
                Command::CheckCalls {
                    session_id,
                    calls,
                    renamed,
                },
            ) => {
                let Ok(asking) = langspan_core::validate_renamed(state, session_id, renamed) else {
                    return Inputs::None;
                };
                let callers = match graph
                    .map(|graph| {
                        let until = std::time::Instant::now() + index_queries::standing_budget();
                        index_queries::peer_callers(
                            state,
                            graph,
                            &asking.workspace_id,
                            renamed,
                            until,
                        )
                    })
                    .transpose()
                {
                    Ok(callers) => callers,
                    Err(e) => {
                        return Inputs::Answer(Box::new(unix::error(
                            id.clone(),
                            state.generation(),
                            ErrorCode::IndexUnavailable,
                            e.to_string(),
                        )));
                    }
                };
                let questions =
                    langspan_core::standing_questions(state, session_id, calls, unix::now_ms())
                        .unwrap_or_default();
                Inputs::CallCheck(
                    index_queries::standings(state, session_id, questions),
                    callers,
                )
            }
            (Self::Standings(session, questions), _) => {
                Inputs::CallCheck(index_queries::standings(state, &session, questions), None)
            }
            _ => Inputs::Answer(Box::new(unix::error(
                id.clone(),
                state.generation(),
                ErrorCode::Internal,
                "invalid workspace read",
            ))),
        }
    }
}

pub(super) struct Completed {
    state: Arc<State>,
    inputs: Inputs,
}

pub(super) struct Reader(mpsc::SyncSender<(unix::Job, Arc<State>, Read)>);

impl Reader {
    pub(super) fn start(
        directory: PathBuf,
        owner: mpsc::SyncSender<unix::Job>,
    ) -> std::io::Result<Self> {
        let (sender, jobs) = mpsc::sync_channel::<(unix::Job, Arc<State>, Read)>(4);
        std::thread::Builder::new()
            .name("langspan-workspace-reader".into())
            .spawn(move || {
                let mut graph = None;
                #[cfg(unix)]
                let mut gate = crate::store::fixture_gate::configured(
                    &directory.join("graph.sqlite3"),
                    "LANGSPAN_TEST_WORKSPACE_READER_GATE",
                    "workspace-reading",
                );
                while let Ok((mut job, state, read)) = jobs.recv() {
                    #[cfg(unix)]
                    if matches!(read, Read::WriteCheck)
                        && let Some(gate) = gate.take()
                        && let Err(error) = crate::store::fixture_gate::wait(
                            &gate,
                            std::time::Duration::from_secs(5),
                        )
                    {
                        refuse(job, &error.to_string());
                        continue;
                    }
                    if graph.is_none()
                        && matches!(read, Read::WriteCheck | Read::Symbol | Read::Renames)
                    {
                        graph = Index::open_reader(&directory.join("graph.sqlite3")).ok();
                    }
                    let inputs = read.perform(&state, &directory, graph.as_ref(), &job.request);
                    job.completed = Some(Completed { state, inputs });
                    if let Err(
                        mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job),
                    ) = owner.try_send(job)
                    {
                        refuse(job, "state owner request queue unavailable");
                    }
                }
            })?;
        Ok(Self(sender))
    }

    pub(super) fn dispatch(
        &self,
        store: &Store,
        mut job: unix::Job,
    ) -> Option<(unix::Job, Inputs)> {
        let state = store.state();
        if let Some(done) = job.completed.take() {
            if done.state.workspaces() == state.workspaces()
                && done.state.workspace_revisions() == state.workspace_revisions()
                && done.state.workspace_git() == state.workspace_git()
            {
                return Some((job, done.inputs));
            }
            if job.reply.is_closed() {
                return None;
            }
        }
        let read = (job.request.version == PROTOCOL_VERSION)
            .then(|| langspan_core::validate_request_id(&job.request.request_id).ok())
            .flatten()
            .and_then(|()| Read::for_command(state, &job.request.command));
        let Some(read) = read else {
            return Some((job, Inputs::None));
        };
        match self.0.try_send((job, store.state_snapshot(), read)) {
            Err(mpsc::TrySendError::Full((job, ..))) => refuse(job, "workspace reader busy"),
            Err(mpsc::TrySendError::Disconnected((job, ..))) => {
                refuse(job, "workspace reader unavailable")
            }
            Ok(()) => (),
        }
        None
    }
}

fn refuse(job: unix::Job, message: &str) {
    let _ = job.reply.send(unix::error(
        job.request.request_id,
        0,
        ErrorCode::CoordinationUnavailable,
        format!("{message}; retry the identical request ID"),
    ));
}

#[cfg(test)]
pub(super) fn read_for_test(
    state: &State,
    directory: &Path,
    request: &crate::protocol::Request,
) -> Inputs {
    Read::for_command(state, &request.command).map_or(Inputs::None, |read| {
        let graph = Index::open_reader(&directory.join("graph.sqlite3")).ok();
        read.perform(state, directory, graph.as_ref(), request)
    })
}

#[test]
fn workspace_read_rejects_an_unexpected_command() {
    let request = crate::protocol::Request::new("mismatch", Command::Status);
    let inputs = Read::Workspace.perform(&State::default(), Path::new("."), None, &request);
    assert!(matches!(
        inputs,
        Inputs::Workspace(read) if matches!(read.prepared, Err((ErrorCode::Internal, _)))
    ));
}
