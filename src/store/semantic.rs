use super::Store;
use crate::ids::registration::Registration;
use langspan_core::{Command, Decision, Outcome, SemanticStatus};
use std::sync::Arc;

pub(crate) trait SemanticFacts: Send + Sync {
    fn public_symbol(&self, path: &str, name: &str, base: Option<&str>) -> bool;
    fn direct_use(&self, module: &str, name: &str, path: &str) -> bool;
}

pub(crate) trait SemanticSource: Send + Sync {
    fn snapshot(&self, of: &Registration) -> Option<Arc<dyn SemanticFacts>>;
    fn forget(&self, workspace: &str);
}

impl Store {
    pub(super) fn semantic_snapshot(&self, workspace: &str) -> Option<Arc<dyn SemanticFacts>> {
        self.semantic_cache
            .as_ref()?
            .snapshot(&Registration::of(&self.state, workspace)?)
    }

    pub(super) fn decide_admission(
        &self,
        cmd: &Command,
        id: &str,
        now: u64,
    ) -> (Decision, Option<Arc<dyn SemanticFacts>>) {
        let session = match cmd {
            Command::Admit { session_id, .. }
            | Command::AdmitExpected { session_id, .. }
            | Command::AdmitTool { session_id, .. }
            | Command::Holders { session_id, .. } => session_id,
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
                index.public_symbol(module, name, base) && index.direct_use(module, name, path)
            })
        };
        let mut decision = if self.semantic_blocking && snapshot.is_some() {
            self.semantic_claims
                .decide(&self.state, cmd, id, now, &lookup)
        } else {
            langspan_core::decide(&self.state, cmd, id, now)
        };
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
}
