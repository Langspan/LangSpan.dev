//! Properties of `langspan-core` coordination decisions (issues #114, #129,
//! #161, #262, #531, #686 and #703).

use crate::generators as g;
use langspan::hook::{prompt_line, prompt_line_digests, prompt_summary};
use langspan_core::{
    BRIEF_HORIZON_MS, BuildError, CheckReport, CheckResult, Command, Event, FileKind, FileState,
    InflightSymbol, MAX_BUILD_ERRORS, MAX_TOUCHED, MAX_WRITERS_NAMED, ObservedFile, Outcome,
    SourceOrigin, State, ToolResult, TypedMentions, apply, briefing_concern, briefing_keys, decide,
};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_bugs.txt"
        ),
        128,
    )
}

struct CoreHarness {
    state: State,
    seq: u64,
}

impl CoreHarness {
    fn new() -> Self {
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        let mut harness = Self { state, seq: 0 };
        harness.ok(
            Command::WorkspaceRegister {
                workspace_id: "work".into(),
                root: "/repos/work".into(),
            },
            0,
        );
        harness
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.seq += 1;
        format!("{prefix}-{}", self.seq)
    }

    fn run(&mut self, command: Command, now_ms: u64) -> (Vec<Event>, Outcome) {
        let id = self.next_id("req");
        let decision = decide(&self.state, &command, &id, now_ms);
        for event in &decision.events {
            apply(&mut self.state, event).unwrap();
        }
        (decision.events, decision.outcome)
    }

    fn ok(&mut self, command: Command, now_ms: u64) -> Outcome {
        let (_, outcome) = self.run(command, now_ms);
        assert!(
            !matches!(outcome, Outcome::Error { .. }),
            "unexpected error: {outcome:?}"
        );
        outcome
    }

    fn register(&mut self, session_id: &str, workspace_id: &str, parent: Option<&str>) {
        self.ok(
            Command::SessionRegister {
                session_id: session_id.into(),
                workspace_id: workspace_id.into(),
                parent: parent.map(str::to_owned),
                headless: false,
            },
            0,
        );
    }

    fn end(&mut self, session_id: &str, now_ms: u64) {
        self.ok(
            Command::SessionEnd {
                session_id: session_id.into(),
                trail: None,
            },
            now_ms,
        );
    }

    fn touch(&mut self, session_id: &str, path: &str, now_ms: u64) {
        let op = self.next_id("op");
        self.ok(
            Command::Observe {
                session_id: session_id.into(),
                operation_id: op,
                source: "claude-code".into(),
                tool: "Edit".into(),
                paths: vec![path.into()],
                result: ToolResult::Succeeded,
                lease_id: None,
            },
            now_ms,
        );
    }
}

fn file_state(tag: u8) -> FileState {
    FileState::Present {
        digest: format!("{tag:064x}"),
        kind: FileKind::Regular,
    }
}

fn brief_cmd(session_id: &str, deliver: bool, changes_only: bool, confirm: bool) -> Command {
    Command::Brief {
        session_id: session_id.into(),
        max_peers: 16,
        deliver,
        mid_turn: false,
        recent: false,
        recent_window_ms: None,
        mcp: false,
        left: Vec::new(),
        changes_only,
        confirm,
        confirm_messages: false,
        confirm_inflight: false,
        remote_messages: false,
    }
}

/// Issue #114: one prompt line that never starts with `Task:` or `/`.
fn plain_line() -> impl Strategy<Value = String> {
    "[a-z]{3,8} [a-z0-9]{2,8}".prop_filter("avoid markers", |line| {
        !line.starts_with('/') && !line.to_ascii_lowercase().starts_with("task:")
    })
}

proptest! {
    #![proptest_config(config())]

    /// Issue #114: two live sessions started from prompts that share any
    /// template prefix and diverge on a later line get different task lines.
    #[test]
    fn two_live_sessions_with_differing_prompts_get_different_task_lines(
        shared_prefix in prop::collection::vec(plain_line(), 0..=8),
        diff_a in plain_line(),
        diff_b in plain_line(),
        trailing in prop::collection::vec(plain_line(), 0..=3),
        peer_ended in any::<bool>(),
    ) {
        prop_assume!(diff_a != diff_b);
        let build_prompt = |diff: &str| -> String {
            shared_prefix
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(diff))
                .chain(trailing.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let prompt_a = build_prompt(&diff_a);
        let prompt_b = build_prompt(&diff_b);

        let mut h = CoreHarness::new();
        h.register("s-a", "work", None);
        h.register("s-b", "work", None);

        let sum_a = prompt_summary(&prompt_a).unwrap();
        h.ok(
            Command::SessionPrompt {
                session_id: "s-a".into(),
                summary: sum_a.clone(),
                line_digests: prompt_line_digests(&prompt_a),
            },
            100,
        );
        if peer_ended {
            h.end("s-a", 150);
        }

        let sum_b = prompt_summary(&prompt_b).unwrap();
        let digests_b = prompt_line_digests(&prompt_b);
        let outcome = h.ok(
            Command::SessionPrompt {
                session_id: "s-b".into(),
                summary: sum_b.clone(),
                line_digests: digests_b.clone(),
            },
            200,
        );
        let Outcome::SessionPrompted { shared_lines, .. } = outcome else {
            return Err(TestCaseError::fail(format!("unexpected outcome: {outcome:?}")));
        };

        if peer_ended {
            prop_assert_eq!(shared_lines, 0, "ended peer must not share lines");
        } else {
            prop_assert_eq!(shared_lines as usize, shared_prefix.len());
            if shared_lines > 0 {
                let refined = prompt_line(&prompt_b, shared_lines as usize).unwrap();
                h.ok(
                    Command::SessionPrompt {
                        session_id: "s-b".into(),
                        summary: refined,
                        line_digests: digests_b,
                    },
                    210,
                );
            }
            let task_a = h.state.activity().get("s-a").and_then(|a| a.summary.as_deref());
            let task_b = h.state.activity().get("s-b").and_then(|a| a.summary.as_deref());
            prop_assert_ne!(task_a, task_b, "differing live prompts got same task line");
        }
    }

    /// Issue #129: an on-disk file change that no admitted edit or source
    /// observation explains produces an `UncoordinatedChanged` notice naming
    /// the workspace's Codex session and only the unexplained files.
    #[test]
    fn unexplained_file_changes_produce_an_uncoordinated_notice(
        kinds in prop::collection::vec(0_u8..4, 1..=6),
    ) {
        let mut h = CoreHarness::new();
        h.register("codex.s1", "work", None);
        h.register("claude-code.s2", "work", None);

        let scanned_from = 500_u64;
        let now = 1_000_u64;
        let mut observed = Vec::new();
        let mut expected_unexplained = BTreeSet::new();

        for (i, kind) in kinds.into_iter().enumerate() {
            let path = format!("src/u{i}.rs");
            let state = file_state((i as u8) + 1);
            match kind {
                // 0: unexplained change
                0 => {
                    expected_unexplained.insert(path.clone());
                }
                // 1: covered by an active admission
                1 => {
                    h.ok(
                        Command::Admit {
                            session_id: "claude-code.s2".into(),
                            paths: vec![path.clone()],
                            ttl_ms: 10_000,
                        },
                        400,
                    );
                }
                // 2: exact version explained by ObserveSource before the scan
                2 => {
                    h.ok(
                        Command::ObserveSource {
                            session_id: "claude-code.s2".into(),
                            files: vec![ObservedFile {
                                path: path.clone(),
                                state: state.clone(),
                            }],
                            origin: SourceOrigin::Write,
                        },
                        300,
                    );
                }
                // 3: reported after the scan began reading (stale scan view)
                _ => {
                    h.ok(
                        Command::ObserveSource {
                            session_id: "claude-code.s2".into(),
                            files: vec![ObservedFile {
                                path: path.clone(),
                                state: file_state(200 + i as u8),
                            }],
                            origin: SourceOrigin::Write,
                        },
                        scanned_from + 10,
                    );
                }
            }
            observed.push(ObservedFile { path, state });
        }

        let (events, outcome) = h.run(
            Command::ObserveUncoordinated {
                workspace_id: "work".into(),
                files: observed,
                scanned_from_ms: Some(scanned_from),
            },
            now,
        );
        let Outcome::UncoordinatedObserved { sessions, paths } = outcome else {
            return Err(TestCaseError::fail(format!("unexpected outcome: {outcome:?}")));
        };
        let reported_paths: BTreeSet<String> = paths.into_iter().collect();
        prop_assert_eq!(&reported_paths, &expected_unexplained);

        if expected_unexplained.is_empty() {
            prop_assert!(events.is_empty());
            prop_assert!(sessions.is_empty());
        } else {
            prop_assert_eq!(sessions, vec!["codex.s1".to_owned()]);
            let is_uncoord = matches!(events.as_slice(), [Event::UncoordinatedChanged { .. }]);
            prop_assert!(is_uncoord, "expected UncoordinatedChanged, got {events:?}");
            let Outcome::Briefing { briefing } =
                h.ok(brief_cmd("claude-code.s2", true, false, false), now + 10)
            else {
                return Err(TestCaseError::fail("expected briefing outcome"));
            };
            prop_assert_eq!(briefing.uncoordinated.len(), 1);
            let noticed: BTreeSet<String> = briefing.uncoordinated[0]
                .paths
                .iter()
                .cloned()
                .collect();
            prop_assert_eq!(noticed, expected_unexplained);
        }
    }

    /// Issue #161: adopting an ended session moves exactly its ended
    /// predecessors (`earlier`), leaves live subagents (`live`) and subagents
    /// adopted by other sessions (`kept`) untouched, refuses invalid targets,
    /// and is idempotent on retry by the same adopter.
    #[test]
    fn adopting_an_ended_session_moves_exactly_its_work(
        chain_len in 0_usize..=3,
        resumed_idx in prop::option::of(0_usize..3),
        sub_states in prop::collection::vec(0_u8..3, 0..=4),
        target_live in any::<bool>(),
    ) {
        let mut h = CoreHarness::new();
        h.ok(
            Command::WorkspaceRegister {
                workspace_id: "other-ws".into(),
                root: "/repos/other-ws".into(),
            },
            0,
        );
        h.register("adopter", "work", None);
        h.register("other-adopter", "work", None);
        h.register("foreign", "other-ws", None);
        h.end("foreign", 10);

        // Build chain: c0 -> c1 -> ... -> target
        let mut chain_ids: Vec<String> = (0..chain_len).map(|i| format!("c{i}")).collect();
        chain_ids.push("target".into());
        for id in &chain_ids {
            h.register(id, "work", None);
        }
        let mut t = 100_u64;
        for pair in chain_ids.windows(2) {
            h.end(&pair[0], t);
            t += 10;
            h.ok(
                Command::Adopt {
                    session_id: pair[1].clone(),
                    from: pair[0].clone(),
                    same_task: false,
                },
                t,
            );
            t += 10;
        }

        // Optionally resume one earlier session in the chain (making it live
        // again, so neither it nor its own predecessors may pass on).
        let resumed_pos = resumed_idx.filter(|&idx| idx < chain_len);
        if let Some(pos) = resumed_pos {
            h.ok(
                Command::SessionPrompt {
                    session_id: chain_ids[pos].clone(),
                    summary: "resumed work".into(),
                    line_digests: Vec::new(),
                },
                t,
            );
            t += 10;
        }

        // Attach subagents to `target`:
        // 0 = ended (adopted with target), 1 = live (must be in `live`),
        // 2 = ended and adopted by `other-adopter` (must be in `kept`).
        let mut expected_live = BTreeSet::new();
        let mut expected_kept = BTreeSet::new();
        for (i, state_kind) in sub_states.into_iter().enumerate() {
            let sub = format!("target.sub{i}");
            h.register(&sub, "work", Some("target"));
            match state_kind {
                0 => h.end(&sub, t),
                1 => {
                    expected_live.insert(sub);
                }
                _ => {
                    h.end(&sub, t);
                    t += 5;
                    h.ok(
                        Command::Adopt {
                            session_id: "other-adopter".into(),
                            from: sub.clone(),
                            same_task: false,
                        },
                        t,
                    );
                    expected_kept.insert(sub);
                }
            }
            t += 10;
        }

        if !target_live {
            h.end("target", t);
            t += 10;
        }

        // Refusals: self-adoption and cross-workspace adoption always fail.
        let (_, self_out) = h.run(
            Command::Adopt {
                session_id: "adopter".into(),
                from: "adopter".into(),
                same_task: false,
            },
            t,
        );
        let self_refused =
            matches!(self_out, Outcome::Error { ref code, .. } if code == "invalid_adoption");
        prop_assert!(self_refused, "expected invalid_adoption, got {self_out:?}");
        let (_, foreign_out) = h.run(
            Command::Adopt {
                session_id: "adopter".into(),
                from: "foreign".into(),
                same_task: false,
            },
            t,
        );
        let foreign_refused =
            matches!(foreign_out, Outcome::Error { ref code, .. } if code == "other_workspace");
        prop_assert!(foreign_refused, "expected other_workspace, got {foreign_out:?}");

        let (events, outcome) = h.run(
            Command::Adopt {
                session_id: "adopter".into(),
                from: "target".into(),
                same_task: false,
            },
            t,
        );
        if target_live {
            prop_assert!(events.is_empty());
            let live_refused =
                matches!(outcome, Outcome::Error { ref code, .. } if code == "session_live");
            prop_assert!(live_refused, "expected session_live, got {outcome:?}");
        } else {
            let Outcome::Adopted {
                adoption,
                recorded,
                live,
                earlier,
                kept,
                ..
            } = outcome
            else {
                return Err(TestCaseError::fail(format!("expected Adopted, got {outcome:?}")));
            };
            prop_assert!(recorded);
            prop_assert_eq!(adoption.from, "target");
            prop_assert_eq!(adoption.session_id, "adopter");
            let expected_earlier: BTreeSet<String> = match resumed_pos {
                Some(pos) => chain_ids[(pos + 1)..chain_len].iter().cloned().collect(),
                None => chain_ids[..chain_len].iter().cloned().collect(),
            };
            prop_assert_eq!(earlier.into_iter().collect::<BTreeSet<_>>(), expected_earlier);
            prop_assert_eq!(live.into_iter().collect::<BTreeSet<_>>(), expected_live);
            prop_assert_eq!(kept.into_iter().collect::<BTreeSet<_>>(), expected_kept);

            // Idempotent retry by the same adopter records nothing new.
            let (retry_events, retry_out) = h.run(
                Command::Adopt {
                    session_id: "adopter".into(),
                    from: "target".into(),
                    same_task: false,
                },
                t + 5,
            );
            prop_assert!(retry_events.is_empty());
            let retry_ok = matches!(retry_out, Outcome::Adopted { recorded: false, .. });
            prop_assert!(retry_ok, "expected recorded=false, got {retry_out:?}");

            // A different live session cannot adopt `target` once adopted.
            let (_, stolen_out) = h.run(
                Command::Adopt {
                    session_id: "other-adopter".into(),
                    from: "target".into(),
                    same_task: false,
                },
                t + 10,
            );
            let stolen_refused =
                matches!(stolen_out, Outcome::Error { ref code, .. } if code == "already_adopted");
            prop_assert!(stolen_refused, "expected already_adopted, got {stolen_out:?}");
        }
    }

    /// Issue #262: `BriefPrepared::inflight_partial` rides with the briefing
    /// without changing `changed`, any other briefing field, or any emitted
    /// event or briefing signature.
    #[test]
    fn inflight_partial_never_changes_what_counts_as_news(
        has_peer_edit in any::<bool>(),
        has_inflight in any::<bool>(),
        already_briefed in any::<bool>(),
        changes_only in any::<bool>(),
        mid_turn in any::<bool>(),
        deliver in any::<bool>(),
    ) {
        let mut h = CoreHarness::new();
        h.register("me", "work", None);
        h.register("peer", "work", None);
        if has_peer_edit {
            h.touch("peer", "src/lib.rs", 100);
        }
        let inflight = if has_inflight {
            vec![InflightSymbol {
                workspace_id: "other-wt".into(),
                path: "src/api.rs".into(),
                name: "parse".into(),
                kind: "fn".into(),
                signature: "pub fn parse() -> i32".into(),
                mentioned_in: vec!["src/main.rs".into()],
                renamed_from: None,
            }]
        } else {
            Vec::new()
        };
        let make_cmd = |inflight_partial: bool| Command::BriefPrepared {
            session_id: "me".into(),
            max_peers: 16,
            deliver,
            mid_turn,
            recent: false,
            recent_window_ms: None,
            mcp: false,
            left: Vec::new(),
            changes_only,
            confirm: false,
            confirm_messages: false,
            confirm_inflight: false,
            defer_messages: false,
            remote_messages: false,
            inflight: inflight.clone(),
            inflight_partial,
            mentioned: BTreeSet::new(),
            typed: TypedMentions::default(),
        };
        if already_briefed {
            let mut setup_cmd = make_cmd(false);
            if let Command::BriefPrepared { deliver, .. } = &mut setup_cmd {
                *deliver = true;
            }
            h.ok(setup_cmd, 200);
        }

        let d_false = decide(&h.state, &make_cmd(false), "r-false", 300);
        let d_true = decide(&h.state, &make_cmd(true), "r-true", 300);

        prop_assert_eq!(&d_false.events, &d_true.events);
        let (Outcome::Briefing { briefing: mut b_false }, Outcome::Briefing { briefing: mut b_true }) =
            (d_false.outcome, d_true.outcome)
        else {
            return Err(TestCaseError::fail("expected Briefing outcomes"));
        };
        prop_assert!(!b_false.inflight_partial);
        prop_assert!(b_true.inflight_partial);
        prop_assert_eq!(b_false.changed, b_true.changed);
        // Clearing only the flag must make the two briefings identical.
        b_true.inflight_partial = false;
        b_false.inflight_partial = false;
        prop_assert_eq!(b_false, b_true);
    }

    /// Issue #531: with `Brief { confirm: true }`, newly shown briefing items
    /// remain untold until `ConfirmTold` confirms them, and a repeat briefing
    /// before confirmation still reports them.
    #[test]
    fn briefing_items_count_as_told_only_after_confirm_told(
        peer_edits in prop::collection::vec((g::session(), 0_usize..5), 1..=4),
        confirm_mask in prop::collection::vec(any::<bool>(), 1..=32),
    ) {
        let mut h = CoreHarness::new();
        h.register("me", "work", None);
        for (i, (peer, file_idx)) in peer_edits.into_iter().enumerate() {
            h.register(peer, "work", None);
            h.touch(peer, &format!("src/f{file_idx}.rs"), 100 + (i as u64) * 10);
        }

        let Outcome::Briefing { briefing: first } =
            h.ok(brief_cmd("me", true, true, true), 500)
        else {
            return Err(TestCaseError::fail("expected Briefing"));
        };
        let keys = briefing_keys(&first);
        prop_assert!(first.changed);
        prop_assert!(!keys.is_empty());

        // Before confirmation, none of the newly shown keys are recorded as told.
        let told_before: BTreeSet<u64> = h
            .state
            .activity()
            .get("me")
            .map(|a| a.told.iter().copied().collect())
            .unwrap_or_default();
        prop_assert!(told_before.is_empty(), "unconfirmed items recorded as told: {told_before:?}");

        // A second briefing before confirmation still delivers the same keys.
        let Outcome::Briefing { briefing: repeat } =
            h.ok(brief_cmd("me", true, true, true), 510)
        else {
            return Err(TestCaseError::fail("expected repeat Briefing"));
        };
        prop_assert!(repeat.changed);
        prop_assert_eq!(briefing_keys(&repeat), keys.clone());

        // Confirm a generated subset of keys; exactly those become told.
        let subset: Vec<u64> = keys
            .iter()
            .enumerate()
            .filter(|(i, _)| confirm_mask[i % confirm_mask.len()])
            .map(|(_, &k)| k)
            .collect();
        let subset_set: BTreeSet<u64> = subset.iter().copied().collect();
        h.ok(
            Command::ConfirmTold {
                session_id: "me".into(),
                keys: subset.clone(),
            },
            520,
        );
        let told_after_subset: BTreeSet<u64> = h
            .state
            .activity()
            .get("me")
            .map(|a| a.told.iter().copied().collect())
            .unwrap_or_default();
        prop_assert_eq!(told_after_subset, subset_set);

        // Confirming the same subset again is a no-op.
        let (dup_events, dup_out) = h.run(
            Command::ConfirmTold {
                session_id: "me".into(),
                keys: subset,
            },
            530,
        );
        prop_assert!(dup_events.is_empty());
        let dup_zero = matches!(dup_out, Outcome::ToldConfirmed { confirmed: 0, .. });
        prop_assert!(dup_zero, "expected confirmed=0, got {dup_out:?}");

        // Confirming all keys suppresses the next briefing.
        h.ok(
            Command::ConfirmTold {
                session_id: "me".into(),
                keys,
            },
            540,
        );
        let Outcome::Briefing { briefing: after_all } =
            h.ok(brief_cmd("me", true, true, true), 550)
        else {
            return Err(TestCaseError::fail("expected final Briefing"));
        };
        prop_assert!(!after_all.changed, "confirmed briefing still marked changed: {after_all:?}");
    }

    /// Issue #686: every file a session wrote in the current daemon generation
    /// (up to the newest `MAX_TOUCHED`) stays in its own `briefing_concern`
    /// set even long after `BRIEF_HORIZON_MS`, while peers only see touches
    /// within the horizon.
    #[test]
    fn a_sessions_own_writes_stay_in_its_concern_set_past_the_horizon(
        writes in prop::collection::vec(0_usize..40, 1..=20),
        extra_age_ms in 1_u64..=(5 * BRIEF_HORIZON_MS),
    ) {
        let mut h = CoreHarness::new();
        h.register("me", "work", None);
        h.register("peer", "work", None);

        let mut newest: Vec<String> = Vec::new();
        for (i, file_idx) in writes.into_iter().enumerate() {
            let path = format!("src/w{file_idx}.rs");
            h.touch("me", &path, 1_000 + (i as u64) * 10);
            newest.retain(|p| p != &path);
            newest.insert(0, path);
        }
        newest.truncate(MAX_TOUCHED);
        let expected_own: BTreeSet<String> = newest.into_iter().collect();

        let now = 1_000 + 20 * 10 + BRIEF_HORIZON_MS + extra_age_ms;
        let Some((ws, concerned)) = briefing_concern(&h.state, "me", now) else {
            return Err(TestCaseError::fail("current session missing from briefing_concern"));
        };
        prop_assert_eq!(ws, "work");
        for path in &expected_own {
            prop_assert!(
                concerned.contains(path),
                "own write {path} aged out of concern set at +{extra_age_ms}ms past horizon"
            );
        }

        // Peers still see only activity within `BRIEF_HORIZON_MS`.
        let Outcome::Briefing { briefing } =
            h.ok(brief_cmd("peer", false, false, false), now)
        else {
            return Err(TestCaseError::fail("expected peer Briefing"));
        };
        let me_as_peer = briefing.peers.iter().find(|p| p.session_id == "me");
        prop_assert!(
            me_as_peer.is_none_or(|p| p.recent.is_empty()),
            "peer saw aged-out touches: {me_as_peer:?}"
        );
    }

    /// Issue #703: when a failing `RecordCheck` names build errors, every
    /// running session in the workspace that edited any named file is told
    /// (even if it did not trigger the check), with accurate `yours` and `by`
    /// blame fields.
    #[test]
    fn a_session_whose_file_a_build_error_names_is_told(
        session_edits in prop::collection::vec(
            (prop::collection::btree_set(0_usize..5, 0..=3), any::<bool>()),
            2..=5,
        ),
        error_files in prop::collection::btree_set(0_usize..5, 1..=MAX_BUILD_ERRORS),
    ) {
        let mut h = CoreHarness::new();
        let mut editors_by_path: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut running_sessions = BTreeSet::new();

        for (i, (files, ended)) in session_edits.into_iter().enumerate() {
            let sid = format!("s-{i}");
            h.register(&sid, "work", None);
            for f in files {
                let path = format!("src/b{f}.rs");
                h.touch(&sid, &path, 100 + (i as u64) * 10);
                editors_by_path.entry(path).or_default().insert(sid.clone());
            }
            // Keep `s-0` running as the check's triggering session.
            if i == 0 || !ended {
                running_sessions.insert(sid);
            } else {
                h.end(&sid, 200 + i as u64);
            }
        }

        let errors: Vec<BuildError> = error_files
            .iter()
            .enumerate()
            .map(|(i, f)| BuildError {
                path: format!("src/b{f}.rs"),
                line: (i as u32) + 1,
                message: format!("type mismatch in b{f}"),
            })
            .collect();

        let (events, _) = h.run(
            Command::RecordCheck {
                workspace_id: "work".into(),
                name: "build".into(),
                command: "cargo check".into(),
                tree_oid: "a".repeat(40),
                head_oid: None,
                inputs: Vec::new(),
                result: CheckResult::Failed { exit_code: 1 },
                duration_ms: 50,
                report: Some(Box::new(CheckReport {
                    session_ids: vec!["s-0".into()],
                    tail: "error: build failed".into(),
                    timed_out_s: None,
                    interface: None,
                    index_incomplete: false,
                    dependent_paths: Vec::new(),
                    errors: errors.clone(),
                })),
                tests: None,
                rerun: None,
                writes_before: None,
                command_id: None,
                symbol_findings: None,
            },
            500,
        );

        let mut expected_told = BTreeSet::from(["s-0".to_owned()]);
        for err in &errors {
            if let Some(editors) = editors_by_path.get(&err.path) {
                for editor in editors {
                    if running_sessions.contains(editor) {
                        expected_told.insert(editor.clone());
                    }
                }
            }
        }

        let mut told_notices: BTreeMap<String, Vec<langspan_core::ErrorBlame>> = BTreeMap::new();
        for event in &events {
            if let Event::CheckReported {
                session_ids,
                notice,
            } = event
            {
                for sid in session_ids {
                    told_notices.insert(sid.clone(), notice.errors.clone());
                }
            }
        }

        let actual_told: BTreeSet<String> = told_notices.keys().cloned().collect();
        prop_assert_eq!(&actual_told, &expected_told);

        for (sid, blames) in &told_notices {
            prop_assert_eq!(blames.len(), errors.len());
            for blame in blames {
                let editors = editors_by_path
                    .get(&blame.error.path)
                    .cloned()
                    .unwrap_or_default();
                prop_assert_eq!(blame.yours, editors.contains(sid));
                prop_assert!(!blame.by.contains(sid));
                let expected_by: Vec<String> = editors
                    .into_iter()
                    .filter(|editor| editor != sid)
                    .take(MAX_WRITERS_NAMED)
                    .collect();
                prop_assert_eq!(&blame.by, &expected_by);
            }
        }
    }
}
