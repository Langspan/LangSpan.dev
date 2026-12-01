//! A bounded model check of the interface hold (issue #895, part of #881):
//! no admitted write to a file that depends on a changed symbol, from a
//! session not yet told of that change.
//!
//! It runs every sequence of up to `DEPTH` actions by three sessions in two
//! worktrees of one repository over three files through the real core
//! (`decide`, `apply`), and checks the invariant at each admitted write. It
//! keeps its own ledger of the changes made, read from the events, so a
//! change the core replaces still counts until the session is told a notice
//! that carries it. A violation fails with the action trace that reaches it,
//! the shortest there is, since the search goes breadth first.
//!
//! States reached twice are expanded once: two are the same when their core
//! state and ledger are equal up to an order-preserving renaming of request
//! IDs and times. Every command takes both from one counter, a millisecond
//! apart, so a whole run lasts less than any window the core keeps.

use langspan_core::{
    Command, Event, FileState, InterfaceChange, InterfaceNotice, ObservedFile, Outcome,
    SourceOrigin, State, ToolIdentity, ToolResult, apply, decide,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const SESSIONS: [&str; 3] = ["s0", "s1", "s2"];
const WORKSPACES: [&str; 2] = ["main", "tree"];
/// The worktree of each session: s0 and s1 share `main`, s2 works in `tree`.
const HOME: [usize; 3] = [0, 0, 1];
const FILES: [&str; 3] = ["src/a.rs", "src/b.rs", "src/c.rs"];
/// The name each file calls: a change listing a file changes that name.
const CALLS: [&str; 3] = ["open", "save", "load"];
/// Long enough for every counterexample of three steps, such as a second
/// change to a file dropping the first one's dependents before they write;
/// within 10 s on a CI runner.
const DEPTH: usize = 3;
/// The time of command 0; IDs are `x0000x` up.
const T0: u64 = 1_000_000;

#[derive(Debug, Clone, Copy)]
enum Action {
    /// `by` edits `path`, changing the names `deps` (bits 0 and 1: the next
    /// two files) call; the notice lists those files of its worktree.
    Change {
        by: usize,
        path: usize,
        deps: usize,
    },
    /// The indexer finds `path` of the other worktree calling the newest
    /// notice's names.
    Found {
        path: usize,
    },
    Read {
        by: usize,
        path: usize,
    },
    /// `by`'s briefing showed the newest notice.
    Shown {
        by: usize,
    },
    Between {
        by: usize,
    },
    /// `by`'s host writes `path`, retrying once if held, as an agent does.
    Write {
        by: usize,
        path: usize,
    },
    End {
        by: usize,
    },
}

fn actions(node: &Node) -> Vec<Action> {
    let mut all: Vec<Action> = (1..3).map(|path| Action::Found { path }).collect();
    for by in (0..3).filter(|by| !node.ended[*by]) {
        for path in 0..3 {
            if path < 2 {
                all.extend((1..4).map(|deps| Action::Change { by, path, deps }));
            }
            if path > 0 {
                all.push(Action::Read { by, path });
            }
            all.push(Action::Write { by, path });
        }
        all.extend([
            Action::Shown { by },
            Action::Between { by },
            Action::End { by },
        ]);
    }
    all
}

/// A change as the checker records it from its event, or a held notice as
/// the core shows it: the names changed and the (worktree, file) pairs listed.
#[derive(Clone, Serialize)]
struct Change {
    id: String,
    author: Option<String>,
    workspace: String,
    path: String,
    names: BTreeSet<String>,
    listed: BTreeSet<(String, String)>,
}

impl Change {
    fn of(notice: &InterfaceNotice) -> Self {
        let here = notice
            .dependents
            .iter()
            .map(|path| (&notice.workspace_id, path));
        let there = notice
            .elsewhere
            .iter()
            .map(|file| (&file.workspace_id, &file.path));
        Change {
            id: notice.notice_id.clone(),
            author: notice.by_session.clone(),
            workspace: notice.workspace_id.clone(),
            path: notice.path.clone(),
            names: notice.changes.iter().map(|c| c.name.clone()).collect(),
            listed: here
                .chain(there)
                .map(|(ws, path)| (ws.clone(), path.clone()))
                .collect(),
        }
    }

    /// Whether being told `self` tells `older`: the same author's notice for
    /// the same file, with all its names and files.
    fn covers(&self, older: &Change) -> bool {
        (&self.author, &self.workspace, &self.path)
            == (&older.author, &older.workspace, &older.path)
            && self.names.is_superset(&older.names)
            && self.listed.is_superset(&older.listed)
    }
}

#[derive(Clone)]
struct Node {
    state: State,
    clock: u64,
    /// Every change made, oldest first.
    ledger: Vec<Change>,
    /// (session, change) pairs: a session was told a notice that covers it.
    told: BTreeSet<(String, String)>,
    ended: [bool; 3],
    trace: Vec<Action>,
}

impl Node {
    fn start() -> Node {
        let mut node = Node {
            state: State::default(),
            clock: 0,
            ledger: Vec::new(),
            told: BTreeSet::new(),
            ended: [false; 3],
            trace: Vec::new(),
        };
        apply(&mut node.state, &Event::Booted { generation: 1 }).unwrap();
        for workspace_id in WORKSPACES {
            node.run_ok(Command::WorkspaceRegister {
                workspace_id: workspace_id.into(),
                root: format!("/repos/{workspace_id}"),
            });
            node.run_ok(Command::ObserveWorkspaceGit {
                workspace_id: workspace_id.into(),
                repository_id: "repo-app".into(),
                branch_ref: Some("refs/heads/main".into()),
            });
        }
        for (by, session_id) in SESSIONS.into_iter().enumerate() {
            node.run_ok(Command::SessionRegister {
                session_id: session_id.into(),
                workspace_id: WORKSPACES[HOME[by]].into(),
                parent: None,
                headless: false,
            });
        }
        node
    }

    fn run(&mut self, command: Command) -> Outcome {
        let id = format!("x{:04}x", self.clock);
        let decision = decide(&self.state, &command, &id, T0 + self.clock);
        self.clock += 1;
        for event in &decision.events {
            apply(&mut self.state, event).unwrap();
            match event {
                Event::InterfaceChanged { notice } => self.ledger.push(Change::of(notice)),
                Event::InterfaceDependentsFound {
                    notice_id, files, ..
                } => {
                    let change = self.ledger.iter_mut().find(|c| c.id == *notice_id).unwrap();
                    let found = files
                        .iter()
                        .map(|f| (f.workspace_id.clone(), f.path.clone()));
                    change.listed.extend(found);
                }
                Event::InterfaceNoticesTold {
                    session_id,
                    notice_ids,
                    ..
                }
                | Event::InterfaceAlerted {
                    session_id,
                    notice_ids,
                } => {
                    for id in notice_ids {
                        // What the session was told: the notice as held, or
                        // as made if it is no longer held.
                        let mut held = self.state.interface_notices().values().flatten();
                        let told = match held.find(|n| n.notice_id == *id) {
                            Some(notice) => Change::of(notice),
                            None => self.ledger.iter().find(|c| c.id == *id).unwrap().clone(),
                        };
                        for change in self.ledger.iter().filter(|c| told.covers(c)) {
                            self.told.insert((session_id.clone(), change.id.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
        decision.outcome
    }

    fn run_ok(&mut self, command: Command) {
        let outcome = self.run(command);
        assert!(
            !matches!(outcome, Outcome::Error { .. }),
            "{:?}: {outcome:?}",
            self.trace
        );
    }

    fn edited(&mut self, by: usize, path: usize, lease_id: Option<String>) {
        self.run_ok(Command::Observe {
            session_id: SESSIONS[by].into(),
            operation_id: format!("x{:04}x", self.clock),
            source: "model".into(),
            tool: "Edit".into(),
            paths: vec![FILES[path].into()],
            result: ToolResult::Succeeded,
            lease_id,
        });
    }

    fn admit(&mut self, by: usize, path: usize) -> Outcome {
        self.run(Command::AdmitTool {
            session_id: SESSIONS[by].into(),
            paths: vec![FILES[path].into()],
            ttl_ms: 60_000,
            operation: ToolIdentity {
                operation_id: format!("x{:04}x", self.clock),
                source: "model".into(),
                tool: "Edit".into(),
                input_digest: "a".repeat(64),
            },
            base: Vec::new(),
            regions: Vec::new(),
            overwrites: Vec::new(),
            whole_file: Vec::new(),
            keys: Vec::new(),
            called: Vec::new(),
        })
    }

    /// The newest notice the core holds: (its worktree, its ID).
    fn newest(&self) -> Option<(String, String)> {
        let notices = self.state.interface_notices();
        let held = notices
            .iter()
            .flat_map(|(ws, list)| list.iter().map(move |n| (ws, n)));
        held.max_by_key(|(_, notice)| notice.notice_id.clone())
            .map(|(ws, notice)| (ws.clone(), notice.notice_id.clone()))
    }

    /// Takes `action`; an error is a violation.
    fn take(&mut self, action: Action) -> Result<(), String> {
        self.trace.push(action);
        let command = match action {
            Action::Change { by, path, deps } => {
                self.edited(by, path, None);
                let called = [(path + 1) % 3, (path + 2) % 3]
                    .into_iter()
                    .enumerate()
                    .filter(|(bit, _)| deps & (1 << bit) != 0)
                    .map(|(_, file)| file);
                let changes = called.clone().map(|file| InterfaceChange {
                    name: CALLS[file].into(),
                    kind: "function".into(),
                    change: "signature_changed".into(),
                    before: Some(format!("fn {}(x: &Item)", CALLS[file])),
                    after: Some(format!("fn {}(x: &Item, sync: bool)", CALLS[file])),
                    after_name: None,
                    before_name: None,
                    evidence: None,
                    before_path: None,
                    private: false,
                    before_arity: None,
                    after_arity: None,
                    before_count: None,
                    after_count: None,
                });
                Command::ObserveInterface {
                    workspace_id: WORKSPACES[HOME[by]].into(),
                    path: FILES[path].into(),
                    changes: changes.collect(),
                    dependents: called.map(|file| FILES[file].into()).collect(),
                }
            }
            Action::Found { path } => {
                let Some((notice_workspace_id, notice_id)) = self.newest() else {
                    return Ok(());
                };
                let other = WORKSPACES.into_iter().find(|ws| *ws != notice_workspace_id);
                Command::ObserveInterfaceDependents {
                    notice_workspace_id,
                    notice_id,
                    workspace_id: other.unwrap().into(),
                    paths: vec![FILES[path].into()],
                }
            }
            Action::Read { by, path } => Command::ObserveSource {
                session_id: SESSIONS[by].into(),
                files: vec![ObservedFile {
                    path: FILES[path].into(),
                    state: FileState::Present {
                        digest: "a".repeat(64),
                        kind: Default::default(),
                    },
                }],
                origin: SourceOrigin::Read,
            },
            Action::Shown { by } => {
                let Some((_, notice)) = self.newest() else {
                    return Ok(());
                };
                Command::InterfaceShown {
                    session_id: SESSIONS[by].into(),
                    notice_ids: vec![notice],
                }
            }
            Action::Between { by } => Command::BetweenSteps {
                session_id: SESSIONS[by].into(),
                stops: None,
                prompt_id: None,
            },
            Action::End { by } => {
                self.ended[by] = true;
                Command::SessionEnd {
                    session_id: SESSIONS[by].into(),
                    trail: None,
                }
            }
            Action::Write { by, path } => return self.write(by, path),
        };
        self.run_ok(command);
        Ok(())
    }

    fn write(&mut self, by: usize, path: usize) -> Result<(), String> {
        let me = SESSIONS[by];
        let at = (WORKSPACES[HOME[by]].to_owned(), FILES[path].to_owned());
        let mut outcome = self.admit(by, path);
        if matches!(outcome, Outcome::InterfaceHeld { .. }) {
            // The hold told the session, so its retry goes through.
            outcome = self.admit(by, path);
        }
        let Outcome::Admitted { lease } = outcome else {
            return Err(format!("{me}'s retry of {at:?} was refused: {outcome:?}"));
        };
        let untold = self.ledger.iter().find(|c| {
            c.author.as_deref() != Some(me)
                && c.listed.contains(&at)
                && !self.told.contains(&(me.to_owned(), c.id.clone()))
        });
        if let Some(change) = untold {
            return Err(format!("{me} wrote {at:?} untold of change {}", change.id));
        }
        self.edited(by, path, Some(lease.lease_id.clone()));
        self.run_ok(Command::Complete {
            session_id: me.into(),
            lease_id: lease.lease_id,
        });
        Ok(())
    }

    /// The state and ledger with IDs and times renamed in order of value.
    fn key(&self) -> String {
        let mut value = json!([self.state, self.ledger, self.told]);
        let mut seen = BTreeSet::new();
        stamps(&mut value, &mut |stamp| {
            seen.insert(stamp);
            stamp
        });
        let rank: BTreeMap<u64, u64> = seen.into_iter().zip(0..).collect();
        stamps(&mut value, &mut |stamp| rank[&stamp]);
        value.to_string()
    }
}

/// Calls `f` on each counter value in `value`, as an ID `x0042x` (in a key
/// or a string) or a time `T0 + 42`, and puts back what it returns.
fn stamps(value: &mut Value, f: &mut impl FnMut(u64) -> u64) {
    let id = |text: &str| {
        let digits = text.strip_prefix('x')?.strip_suffix('x')?;
        digits.parse::<u64>().ok().filter(|_| digits.len() == 4)
    };
    match value {
        Value::Number(number) => {
            if let Some(time) = number.as_u64().filter(|time| *time >= T0) {
                *value = json!(T0 + f(time - T0));
            }
        }
        Value::String(text) => {
            if let Some(stamp) = id(text) {
                *text = format!("x{:04}x", f(stamp));
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| stamps(item, f)),
        Value::Object(map) => {
            for (key, mut item) in std::mem::take(map) {
                stamps(&mut item, f);
                let key = id(&key).map_or(key, |stamp| format!("x{:04}x", f(stamp)));
                map.insert(key, item);
            }
        }
        Value::Bool(_) | Value::Null => {}
    }
}

#[test]
fn no_write_to_a_dependent_is_admitted_before_its_session_is_told_in_any_reachable_state() {
    let root = Node::start();
    let mut seen = HashSet::from([root.key()]);
    let mut frontier = vec![root];
    let mut checked = 0;
    for depth in 1..=DEPTH {
        let mut next = Vec::new();
        for node in &frontier {
            for action in actions(node) {
                let mut child = node.clone();
                if let Err(violation) = child.take(action) {
                    panic!("{violation}, after {:?}", child.trace);
                }
                checked += 1;
                // Nothing is taken after the last level, so it needs no key.
                if depth < DEPTH && seen.insert(child.key()) {
                    next.push(child);
                }
            }
        }
        frontier = next;
    }
    eprintln!(
        "{checked} states checked to depth {DEPTH}, {} distinct below it",
        seen.len()
    );
    assert!(checked > 10_000, "checked only {checked} states");
}
