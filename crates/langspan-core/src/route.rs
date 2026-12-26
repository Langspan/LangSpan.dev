use crate::{Command, CoreError, error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Decide,
    Read,
    Store,
    Index,
    Internal,
}

pub(crate) fn answered_elsewhere() -> CoreError {
    error(
        "storage_operation",
        "Event history, status pages, change projections, sent messages and index queries are answered by the daemon's stores",
    )
}

impl Command {
    pub(crate) fn require_core_route(&self) -> Result<(), CoreError> {
        match self.route() {
            Route::Read | Route::Decide => Ok(()),
            _ => Err(answered_elsewhere()),
        }
    }

    pub fn route(&self) -> Route {
        match self {
            Command::Version => Route::Internal,
            Command::GraphReferences { .. }
            | Command::GraphContext { .. }
            | Command::CheckCalls { .. } => Route::Index,
            Command::Events { .. }
            | Command::StatusRecords { .. }
            | Command::ConfirmMessageOutput { .. }
            | Command::ShowMessage { .. } => Route::Store,
            Command::WorkspaceRemove { apply: false, .. } => Route::Read,
            Command::WorkspaceRemove { apply: true, .. } => Route::Decide,
            Command::Status
            | Command::StateSummary { .. }
            | Command::WorkspaceAt { .. }
            | Command::WorkspaceList { .. }
            | Command::Policy { .. }
            | Command::Holders { .. }
            | Command::Decisions { .. }
            | Command::Recall { .. } => Route::Read,
            Command::WorkspaceRegister { .. }
            | Command::WorkspaceRegisterVerified { .. }
            | Command::WorkspaceMove { .. }
            | Command::WorkspaceMoveVerified { .. }
            | Command::SessionRegister { .. }
            | Command::ObserveSessionLiveness { .. }
            | Command::SessionResume { .. }
            | Command::SessionSeen { .. }
            | Command::RecordContext { .. }
            | Command::ConfirmTold { .. }
            | Command::IntentSet { .. }
            | Command::IntentEnd { .. }
            | Command::Admit { .. }
            | Command::AdmitExpected { .. }
            | Command::AdmitTool { .. }
            | Command::ObserveSource { .. }
            | Command::ObserveInterface { .. }
            | Command::Remember { .. }
            | Command::ObserveNoteAnchors { .. }
            | Command::Forget { .. }
            | Command::Decide { .. }
            | Command::SendMessage { .. }
            | Command::Handoff { .. }
            | Command::ObserveScan { .. }
            | Command::ObserveCheckout { .. }
            | Command::ObserveCheckoutRun { .. }
            | Command::ObserveUncoordinated { .. }
            | Command::ObserveHosts { .. }
            | Command::RecordRefusal { .. }
            | Command::SetPolicy { .. }
            | Command::RecordWait { .. }
            | Command::AcknowledgeInterface { .. }
            | Command::Complete { .. }
            | Command::Observe { .. }
            | Command::ObserveTool { .. }
            | Command::ObserveDisk { .. }
            | Command::ObserveBranch { .. }
            | Command::ObserveWorkspaceGit { .. }
            | Command::SessionPrompt { .. }
            | Command::SetPromptTargets { .. }
            | Command::SessionEnd { .. }
            | Command::EndDeadSession { .. }
            | Command::SessionStop { .. }
            | Command::ObserveToolBatch { .. }
            | Command::Brief { .. }
            | Command::Adopt { .. }
            | Command::BriefPrepared { .. }
            | Command::RememberPrepared { .. }
            | Command::NoteAnchorsPrepared { .. } => Route::Decide,
        }
    }
}
