use super::Store;
use crate::ids::registration::Registration;
use langspan_core::{Command, Decision, Outcome, SemanticStatus};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

const QUESTIONS_BUDGET: Duration = Duration::from_millis(50);

/// `None` is a question that failed or that its deadline cut off.
pub(crate) trait SemanticFacts: Send {
    fn built(&self, of: &Registration, deadline: Instant) -> Option<bool>;
    fn public_symbol(
        &self,
        of: &Registration,
        symbol: (&str, &str),
        base: Option<&str>,
        deadline: Instant,
    ) -> Option<bool>;
    fn direct_use(
        &self,
        of: &Registration,
        symbol: (&str, &str),
        path: &str,
        deadline: Instant,
    ) -> Option<bool>;
}

impl Store {
    pub(super) fn built_index(
        &self,
        workspace: &str,
        deadline: Instant,
    ) -> Option<(&dyn SemanticFacts, Registration)> {
        let facts = self.semantic_facts.as_deref()?;
        let of = Registration::of(&self.state, workspace)?;
        facts.built(&of, deadline)?.then_some((facts, of))
    }

    /// A symbol nobody could be asked about counts as public: the block itself
    /// asks again before it refuses anyone.
    pub(super) fn record_grant(&mut self, cmd: &Command, outcome: &Outcome) {
        let Outcome::Admitted { lease } = outcome else {
            return;
        };
        let deadline = Instant::now() + QUESTIONS_BUDGET;
        let facts = self.semantic_facts.as_deref();
        let of = Registration::of(&self.state, &lease.workspace_id);
        self.semantic_claims
            .record_grant(cmd, outcome, |path, name, digest| {
                facts.zip(of.as_ref()).is_some_and(|(facts, of)| {
                    facts
                        .public_symbol(of, (path, name), Some(digest), deadline)
                        .unwrap_or(true)
                })
            });
    }

    pub(super) fn decide_admission(&self, cmd: &Command, id: &str, now: u64) -> Decision {
        let session = match cmd {
            Command::Admit { session_id, .. }
            | Command::AdmitExpected { session_id, .. }
            | Command::AdmitTool { session_id, .. }
            | Command::Holders { session_id, .. } => session_id,
            _ => return langspan_core::decide(&self.state, cmd, id, now),
        };
        let workspace = self
            .state
            .sessions()
            .get(session.as_str())
            .map(|s| s.workspace_id.as_str());
        let deadline = Instant::now() + QUESTIONS_BUDGET;
        let built = workspace.and_then(|ws| self.built_index(ws, deadline));
        let unanswered = Cell::new(false);
        let lookup = |module: &str, name: &str, path: &str, base: Option<&str>| {
            built.as_ref().is_some_and(|(facts, of)| {
                let symbol = (module, name);
                let used = match facts.public_symbol(of, symbol, base, deadline) {
                    Some(true) => facts.direct_use(of, symbol, path, deadline),
                    other => other,
                };
                unanswered.set(unanswered.get() || used.is_none());
                used == Some(true)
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
            *semantic_status = Some(if built.is_some() && !unanswered.get() {
                SemanticStatus::Warm
            } else {
                SemanticStatus::Cold
            });
        }
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{
        ChangeKind, FileKind, FileState, KeyedWrite, ObservedFile, ToolIdentity, UnitKey,
    };
    use std::sync::{Arc, Mutex};

    /// The digest `api.rs` is indexed at, or no answer to anything about it.
    #[derive(Clone)]
    struct Facts(Arc<Mutex<Option<&'static str>>>);

    impl SemanticFacts for Facts {
        fn built(&self, _: &Registration, _: Instant) -> Option<bool> {
            self.0.lock().unwrap().map(|_| true)
        }

        fn public_symbol(
            &self,
            _: &Registration,
            _: (&str, &str),
            base: Option<&str>,
            _: Instant,
        ) -> Option<bool> {
            let indexed = *self.0.lock().unwrap();
            indexed.map(|digest| base.is_none_or(|base| base == digest))
        }

        fn direct_use(
            &self,
            _: &Registration,
            (module, _): (&str, &str),
            path: &str,
            _: Instant,
        ) -> Option<bool> {
            (path != "broken.rs").then_some((module, path) == ("api.rs", "caller.rs"))
        }
    }

    fn claim() -> Command {
        Command::AdmitTool {
            session_id: "alice".into(),
            paths: vec!["api.rs".into()],
            ttl_ms: 60_000,
            operation: ToolIdentity {
                operation_id: "claim".into(),
                source: "test".into(),
                tool: "Edit".into(),
                input_digest: "a".repeat(64),
            },
            base: vec![ObservedFile {
                path: "api.rs".into(),
                state: FileState::Present {
                    digest: "a".repeat(64),
                    kind: FileKind::Regular,
                },
            }],
            regions: vec![],
            overwrites: vec![],
            whole_file: vec![],
            keys: vec![KeyedWrite {
                key: UnitKey::Symbol {
                    path: "api.rs".into(),
                    symbol: vec!["Clock".into()],
                },
                kind: ChangeKind::SignatureChange,
                base_version: 0,
                base_hash: "a".repeat(64),
                observed_hash: "a".repeat(64),
                renamed_to: None,
            }],
            called: vec![],
            exclusive_files: false,
            revalidated_from: Vec::new(),
            git_ignored: None,
        }
    }

    #[test]
    fn a_failed_question_reads_cold_and_does_not_lose_the_hold() {
        let directory =
            std::env::temp_dir().join(format!("ls-semantic-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir(&directory).unwrap();
        let mut store = Store::open(&directory.join("state.sqlite3")).unwrap();
        let facts = Facts(Arc::default());
        store.semantic_facts = Some(Box::new(facts.clone()));
        store.semantic_blocking = true;
        let mut asked = 0;
        let mut ask = |command: Command| {
            asked += 1;
            store
                .execute(&format!("r{asked}"), &command, &command, 1)
                .unwrap()
                .outcome
        };
        ask(Command::WorkspaceRegister {
            workspace_id: "w".into(),
            root: "/w".into(),
        });
        for id in ["alice", "bob"] {
            ask(Command::SessionRegister {
                session_id: id.into(),
                workspace_id: "w".into(),
                parent: None,
                headless: false,
            });
        }
        let write = |paths: &[&str]| Command::Admit {
            session_id: "bob".into(),
            paths: paths.iter().map(|path| (*path).into()).collect(),
            ttl_ms: 60_000,
        };
        let status = |outcome: &Outcome| match outcome {
            Outcome::Conflict {
                semantic_status, ..
            }
            | Outcome::SemanticConflict {
                semantic_status, ..
            } => *semantic_status,
            other => panic!("expected a refusal, got {other:?}"),
        };
        let outcome = ask(claim());
        assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
        let failed = ask(write(&["api.rs"]));
        assert_eq!(status(&failed), Some(SemanticStatus::Cold), "{failed:?}");
        *facts.0.lock().unwrap() = Some("the version after the edit");
        let held = ask(write(&["caller.rs"]));
        assert!(
            matches!(&held, Outcome::SemanticConflict { symbol, .. } if symbol == "Clock"),
            "{held:?}"
        );
        assert_eq!(status(&held), Some(SemanticStatus::Warm));
        let partly = ask(write(&["broken.rs", "caller.rs"]));
        assert!(matches!(partly, Outcome::SemanticConflict { .. }));
        assert_eq!(status(&partly), Some(SemanticStatus::Cold), "{partly:?}");
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
