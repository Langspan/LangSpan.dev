use super::Store;
use crate::{graph::semantic::SemanticIndex, ids::registration::Registration};
use langspan_core::{
    ChangeKind, Command, Decision, FileState, Outcome, SemanticAdmission, SemanticStatus,
    SymbolEdit, UnitKey,
};
use std::sync::Arc;

impl Store {
    pub(super) fn semantic_snapshot(&self, workspace: &str) -> Option<Arc<SemanticIndex>> {
        self.semantic_cache
            .snapshot(&Registration::of(&self.state, workspace)?)
    }

    pub(super) fn decide_admission(
        &self,
        cmd: &Command,
        id: &str,
        now: u64,
    ) -> (Decision, Option<Arc<SemanticIndex>>) {
        let session = match cmd {
            Command::Admit { session_id, .. }
            | Command::AdmitExpected { session_id, .. }
            | Command::AdmitTool { session_id, .. } => session_id,
            _ => return (langspan_core::decide(&self.state, cmd, id, now), None),
        };
        let workspace = self
            .state
            .sessions()
            .get(session.as_str())
            .map(|s| s.workspace_id.as_str());
        let snapshot = workspace.and_then(|ws| self.semantic_snapshot(ws));
        let lookup = |module: &str, name: &str, path: &str, base: Option<&str>| {
            snapshot.as_ref().is_some_and(|index| {
                base.map_or_else(
                    || index.known_public(module, name),
                    |digest| index.public_symbol(module, name, digest),
                ) && index.direct_use(module, name, path)
            })
        };
        let semantic = SemanticAdmission {
            claims: (self.semantic_blocking && snapshot.is_some()).then_some(&self.semantic_claims),
            uses: &[],
            lookup: Some(&lookup),
        };
        let mut decision =
            langspan_core::decide_with_semantics(&self.state, cmd, id, now, semantic);
        if let Outcome::Conflict {
            semantic_status, ..
        }
        | Outcome::SemanticConflict {
            semantic_status, ..
        } = &mut decision.outcome
        {
            *semantic_status = Some(if snapshot.is_some() {
                SemanticStatus::Warm
            } else {
                SemanticStatus::Cold
            });
        }
        (decision, snapshot)
    }

    pub(super) fn note_semantic_grant(
        &mut self,
        cmd: &Command,
        outcome: &Outcome,
        index: Option<&SemanticIndex>,
    ) {
        let (Command::AdmitTool { keys, base, .. }, Outcome::Admitted { lease }) = (cmd, outcome)
        else {
            return;
        };
        for key in keys {
            let UnitKey::Symbol { path, symbol } = &key.key else {
                continue;
            };
            let [name] = symbol.as_slice() else { continue };
            let Some(FileState::Present { digest, .. }) =
                base.iter().find(|f| &f.path == path).map(|f| &f.state)
            else {
                continue;
            };
            self.semantic_claims.record_edit(
                &SymbolEdit {
                    lease_id: &lease.lease_id,
                    path,
                    symbol: name,
                    public: index.is_some_and(|index| index.public_symbol(path, name, digest)),
                    claimed: key.kind == ChangeKind::Replace,
                    interface_changed: matches!(
                        key.kind,
                        ChangeKind::SignatureChange | ChangeKind::Rename | ChangeKind::Remove
                    ),
                },
                Some(digest),
            );
        }
    }
}
