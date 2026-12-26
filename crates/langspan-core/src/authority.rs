use crate::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authority {
    Coordination,
    OwnerGrant,
}

pub fn authority(command: &Command) -> Authority {
    match command {
        Command::SetPolicy { .. } => Authority::OwnerGrant,
        Command::WorkspaceRemove { .. } => Authority::OwnerGrant,
        Command::WorkspaceRegister { .. }
        | Command::WorkspaceRegisterVerified { .. }
        | Command::WorkspaceList { .. }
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
        | Command::Decisions { .. }
        | Command::SendMessage { .. }
        | Command::ConfirmMessageOutput { .. }
        | Command::ShowMessage { .. }
        | Command::Handoff { .. }
        | Command::ObserveScan { .. }
        | Command::ObserveCheckout { .. }
        | Command::ObserveCheckoutRun { .. }
        | Command::ObserveUncoordinated { .. }
        | Command::ObserveHosts { .. }
        | Command::Recall { .. }
        | Command::StateSummary { .. }
        | Command::WorkspaceAt { .. }
        | Command::RecordRefusal { .. }
        | Command::Policy { .. }
        | Command::Holders { .. }
        | Command::RecordWait { .. }
        | Command::GraphReferences { .. }
        | Command::GraphContext { .. }
        | Command::CheckCalls { .. }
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
        | Command::NoteAnchorsPrepared { .. }
        | Command::Status
        | Command::StatusRecords { .. }
        | Command::Version
        | Command::Events { .. } => Authority::Coordination,
    }
}

pub fn owner_grant_effect(command: &Command) -> Option<&'static str> {
    if authority(command) != Authority::OwnerGrant {
        return None;
    }
    Some(match command {
        Command::SetPolicy { .. } => "changes the policy every session's admission meets",
        Command::WorkspaceRemove { .. } => "ends a workspace's sessions, notes and messages",
        _ => "acts with the owner's authority",
    })
}

#[cfg(test)]
mod tests {
    use crate::{Authority, Command, authority, owner_grant_effect};

    fn command(json: &str) -> Command {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json}: {error}"))
    }

    #[test]
    fn owner_grants_are_the_commands_that_act_beyond_coordination_state() {
        for json in [
            r#"{"op":"set_policy","workspace_id":"w","case":"conflict","policy":"refuse"}"#,
            r#"{"op":"workspace_remove","workspace_id":"w"}"#,
        ] {
            assert_eq!(authority(&command(json)), Authority::OwnerGrant, "{json}");
            let effect = owner_grant_effect(&command(json));
            assert!(
                effect.is_some_and(|effect| effect != "acts with the owner's authority"),
                "{json}: {effect:?}"
            );
        }
        assert_eq!(authority(&Command::Status), Authority::Coordination);
        assert_eq!(owner_grant_effect(&Command::Status), None);
    }
}
