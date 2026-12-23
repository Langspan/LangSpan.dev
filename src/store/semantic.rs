use super::Store;
use crate::ids::registration::Registration;
use langspan_core::{Command, Decision, Outcome, SemanticStatus};

pub(crate) trait SemanticFacts: Send {
    fn built(&self, of: &Registration) -> bool;
    fn public_symbol(&self, of: &Registration, path: &str, name: &str, base: Option<&str>) -> bool;
    fn direct_use(&self, of: &Registration, module: &str, name: &str, path: &str) -> bool;
}

type Built<'a> = (&'a dyn SemanticFacts, Registration);

impl Store {
    pub(super) fn built_index(&self, workspace: &str) -> Option<Built<'_>> {
        let facts = self.semantic_facts.as_deref()?;
        let of = Registration::of(&self.state, workspace)?;
        facts.built(&of).then_some((facts, of))
    }

    pub(super) fn decide_admission(
        &self,
        cmd: &Command,
        id: &str,
        now: u64,
    ) -> (Decision, Option<Registration>) {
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
        let built = workspace.and_then(|ws| self.built_index(ws));
        let lookup = |module: &str, name: &str, path: &str, base: Option<&str>| {
            built.as_ref().is_some_and(|(facts, of)| {
                facts.public_symbol(of, module, name, base)
                    && facts.direct_use(of, module, name, path)
            })
        };
        let mut decision = if self.semantic_blocking && built.is_some() {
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
            *semantic_status = Some(if built.is_some() {
                SemanticStatus::Warm
            } else {
                SemanticStatus::Cold
            });
        }
        let of = built.map(|(_, of)| of);
        (decision, of)
    }
}
