use crate::semantic::*;

const MODULE: &str = "src/core.rs";
const OTHER_MODULE: &str = "src/other.rs";
const CALLER: &str = "src/status.rs";
const MIDDLE: &str = "src/middle.rs";
const SYMBOL: &str = "Clock";

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn admit_cmd(by: &str, path: &str, ttl_ms: u64) -> Command {
    Command::AdmitTool {
        session_id: by.into(),
        paths: vec![path.into()],
        ttl_ms,
        operation: ToolIdentity {
            operation_id: "edit".into(),
            source: "dst".into(),
            tool: "Edit".into(),
            input_digest: "a".repeat(64),
        },
        base: vec![],
        regions: vec![],
        overwrites: vec![],
        whole_file: vec![],
        keys: vec![],
        called: vec![],
        exclusive_files: false,
        revalidated_from: Vec::new(),
        git_ignored: None,
    }
}

fn holders_cmd(by: &str, path: &str) -> Command {
    Command::Holders {
        session_id: by.into(),
        paths: vec![path.into()],
        base: vec![],
        regions: vec![],
    }
}

fn process(pid: u32, token: &str) -> ProcessIdentity {
    ProcessIdentity {
        pid,
        start_token: token.into(),
    }
}

struct Harness {
    state: State,
    claims: SemanticClaims,
    seq: u64,
}

impl Harness {
    fn new() -> Self {
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        let mut h = Self {
            state,
            claims: SemanticClaims::default(),
            seq: 0,
        };
        h.exec(
            Command::WorkspaceRegister {
                workspace_id: "ws".into(),
                root: "/repo".into(),
            },
            0,
            &[],
        );
        h.register_sessions(0);
        h
    }

    fn register_sessions(&mut self, now: u64) {
        for id in ["holder", "writer"] {
            self.exec(
                Command::SessionRegister {
                    session_id: id.into(),
                    workspace_id: "ws".into(),
                    parent: None,
                    headless: false,
                },
                now,
                &[],
            );
        }
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.seq += 1;
        format!("{prefix}-{}", self.seq)
    }

    fn exec(&mut self, cmd: Command, now: u64, edits: &[SymbolEdit<'_>]) -> Outcome {
        let id = self.next_id("req");
        let decision = decide(&self.state, &cmd, &id, now);
        assert!(
            !matches!(decision.outcome, Outcome::Error { .. }),
            "unexpected error for {cmd:?}: {:?}",
            decision.outcome
        );
        replay_events(
            &mut self.state,
            &decision.events,
            Some((&mut self.claims, edits)),
        )
        .unwrap();
        decision.outcome
    }

    fn hold_exported(
        &mut self,
        ttl_ms: u64,
        now: u64,
        public: bool,
        claimed: bool,
        iface: bool,
    ) -> String {
        let id = self.next_id("lease");
        let decision = decide(&self.state, &admit_cmd("holder", MODULE, ttl_ms), &id, now);
        assert!(
            matches!(decision.outcome, Outcome::Admitted { .. }),
            "holder admit failed: {:?}",
            decision.outcome
        );
        let edits = [SymbolEdit {
            lease_id: &id,
            path: MODULE,
            symbol: SYMBOL,
            public,
            claimed,
            interface_changed: iface,
        }];
        replay_events(
            &mut self.state,
            &decision.events,
            Some((&mut self.claims, &edits)),
        )
        .unwrap();
        id
    }

    fn query_holders(
        &self,
        module: Option<&str>,
        reference: &str,
        now: u64,
        enabled: bool,
    ) -> Vec<Conflict> {
        let uses = [DirectUse {
            workspace: "ws",
            path: CALLER,
            imported_module: module,
            reference,
        }];
        let decision = if enabled {
            decide_with_semantics(
                &self.state,
                &holders_cmd("writer", CALLER),
                "poll",
                now,
                SemanticAdmission {
                    lookup: None,
                    claims: Some(&self.claims),
                    uses: &uses,
                },
            )
        } else {
            decide(&self.state, &holders_cmd("writer", CALLER), "poll", now)
        };
        match decision.outcome {
            Outcome::Holders { holders } => holders,
            other => panic!("expected Holders outcome, got {other:?}"),
        }
    }

    fn try_writer(&self, module: Option<&str>, reference: &str, now: u64) -> Outcome {
        let uses = [DirectUse {
            workspace: "ws",
            path: CALLER,
            imported_module: module,
            reference,
        }];
        decide_with_semantics(
            &self.state,
            &admit_cmd("writer", CALLER, 100),
            "writer-edit",
            now,
            SemanticAdmission {
                lookup: None,
                claims: Some(&self.claims),
                uses: &uses,
            },
        )
        .outcome
    }

    fn expire_at(&mut self, now: u64) -> usize {
        let events = expiry_events(&self.state, now);
        let count = events.len();
        replay_events(&mut self.state, &events, Some((&mut self.claims, &[]))).unwrap();
        count
    }
}

#[test]
fn holders_poll_tracks_semantic_conflict_until_release_or_handoff() {
    for release_via_handoff in [false, true] {
        let mut h = Harness::new();
        let lease_id = h.hold_exported(100, 1, true, true, false);
        assert!(h.query_holders(Some(MODULE), SYMBOL, 2, false).is_empty());
        let active = h.query_holders(Some(MODULE), SYMBOL, 2, true);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].lease_id, lease_id);
        assert_eq!(active[0].session_id, "holder");
        assert_eq!(active[0].paths, vec![MODULE.to_owned()]);
        assert!(matches!(
            h.try_writer(Some(MODULE), SYMBOL, 2),
            Outcome::SemanticConflict { .. }
        ));
        if release_via_handoff {
            h.exec(
                Command::Handoff {
                    session_id: "holder".into(),
                    text: "Unrelated file".into(),
                    paths: vec![OTHER_MODULE.into()],
                },
                3,
                &[],
            );
            assert_eq!(h.query_holders(Some(MODULE), SYMBOL, 4, true).len(), 1);
            h.exec(
                Command::Handoff {
                    session_id: "holder".into(),
                    text: "Handing off core".into(),
                    paths: vec![MODULE.into()],
                },
                5,
                &[],
            );
        } else {
            h.exec(
                Command::Complete {
                    session_id: "holder".into(),
                    lease_id,
                },
                5,
                &[],
            );
        }
        assert!(h.query_holders(Some(MODULE), SYMBOL, 6, true).is_empty());
        assert!(matches!(
            h.try_writer(Some(MODULE), SYMBOL, 6),
            Outcome::Admitted { .. }
        ));
    }
}

#[test]
fn dst_crash_expiry_admit_recovers_after_ttl_reboot_and_resume() {
    for witnessed in [false, true] {
        let mut h = Harness::new();
        let lease_id = h.hold_exported(100, 10, true, true, false);
        h.exec(
            Command::ObserveSessionLiveness {
                session_id: "holder".into(),
                process: process(42, "boot-1"),
                status: if witnessed {
                    LivenessStatus::Alive
                } else {
                    LivenessStatus::Unknown
                },
            },
            20,
            &[],
        );
        h.exec(
            Command::ObserveSessionLiveness {
                session_id: "holder".into(),
                process: process(42, "boot-1"),
                status: LivenessStatus::Exited,
            },
            50,
            &[],
        );
        if witnessed {
            assert!(h.query_holders(Some(MODULE), SYMBOL, 50, true).is_empty());
            assert!(matches!(
                h.try_writer(Some(MODULE), SYMBOL, 50),
                Outcome::Admitted { .. }
            ));
            assert_eq!(h.expire_at(110), 0);
            assert_eq!(h.state.leases[&lease_id].status, LeaseStatus::Completed);
        } else {
            assert_eq!(h.query_holders(Some(MODULE), SYMBOL, 50, true).len(), 1);
            assert!(matches!(
                h.try_writer(Some(MODULE), SYMBOL, 109),
                Outcome::SemanticConflict { .. }
            ));
            assert_eq!(h.query_holders(Some(MODULE), SYMBOL, 110, true).len(), 0);
            assert_eq!(h.expire_at(110), 1);
            assert_eq!(h.state.leases[&lease_id].status, LeaseStatus::Expired);
        }
        assert!(h.query_holders(Some(MODULE), SYMBOL, 110, true).is_empty());
        assert!(matches!(
            h.try_writer(Some(MODULE), SYMBOL, 110),
            Outcome::Admitted { .. }
        ));
    }

    let mut resumed = Harness::new();
    let resumed_lease = resumed.hold_exported(500, 10, true, true, false);
    resumed.exec(
        Command::ObserveSessionLiveness {
            session_id: "holder".into(),
            process: process(77, "tok-1"),
            status: LivenessStatus::Alive,
        },
        15,
        &[],
    );
    assert_eq!(
        resumed.query_holders(Some(MODULE), SYMBOL, 20, true).len(),
        1
    );
    resumed.exec(
        Command::SessionResume {
            session_id: "holder".into(),
            process: process(78, "tok-2"),
            exited: Some(process(77, "tok-1")),
        },
        25,
        &[],
    );
    assert!(!resumed.claims.by_lease.contains_key(&resumed_lease));
    assert!(
        resumed
            .query_holders(Some(MODULE), SYMBOL, 26, true)
            .is_empty()
    );
    assert!(matches!(
        resumed.try_writer(Some(MODULE), SYMBOL, 26),
        Outcome::Admitted { .. }
    ));

    let mut rebooted = Harness::new();
    let _boot_lease = rebooted.hold_exported(500, 10, true, true, false);
    assert_eq!(
        rebooted.query_holders(Some(MODULE), SYMBOL, 20, true).len(),
        1
    );
    let boot = [Event::Booted { generation: 2 }];
    replay_events(
        &mut rebooted.state,
        &boot,
        Some((&mut rebooted.claims, &[])),
    )
    .unwrap();
    rebooted.exec(
        Command::SessionRegister {
            session_id: "writer".into(),
            workspace_id: "ws".into(),
            parent: None,
            headless: false,
        },
        30,
        &[],
    );
    assert!(rebooted.claims.by_lease.is_empty());
    assert!(
        rebooted
            .query_holders(Some(MODULE), SYMBOL, 31, true)
            .is_empty()
    );
    assert!(matches!(
        rebooted.try_writer(Some(MODULE), SYMBOL, 31),
        Outcome::Admitted { .. }
    ));
}

#[test]
fn dst_seeded_semantic_hold_wait_resume_and_crash_invariants() {
    for seed in 0..64 {
        let mut rng = SplitMix64(seed ^ 0x5EED_E060_CAFE_BABE);
        let mut h = Harness::new();
        let mut now: u64 = 10;
        let mut active_lease: Option<(String, u64, bool)> = None;
        let mut holder_live = true;
        let mut pid_gen: u32 = 1;
        let mut witnessed = false;

        for _step in 0..40 {
            now += 1 + rng.below(35);
            if let Some((_, expires_at, _)) = &active_lease
                && *expires_at <= now
                && rng.below(2) == 0
            {
                h.expire_at(now);
                active_lease = None;
            }
            match rng.below(8) {
                0 | 1 => {
                    if !holder_live {
                        h.exec(
                            Command::SessionRegister {
                                session_id: "holder".into(),
                                workspace_id: "ws".into(),
                                parent: None,
                                headless: false,
                            },
                            now,
                            &[],
                        );
                        holder_live = true;
                    }
                    if active_lease.as_ref().is_none_or(|(_, exp, _)| *exp <= now) {
                        let ttl = 20 + rng.below(120);
                        let public = rng.below(2) == 0;
                        let effect = rng.below(3);
                        let claimed = effect == 0;
                        let iface = effect == 1;
                        let lease_id = h.hold_exported(ttl, now, public, claimed, iface);
                        active_lease = Some((lease_id, now + ttl, public && (claimed || iface)));
                    }
                }
                2 => {
                    if let Some((lease_id, expires_at, _)) = active_lease.take()
                        && holder_live
                        && expires_at > now
                    {
                        h.exec(
                            Command::Complete {
                                session_id: "holder".into(),
                                lease_id,
                            },
                            now,
                            &[],
                        );
                    }
                }
                3 => {
                    if holder_live {
                        let covers_module = rng.below(2) == 0;
                        let path = if covers_module { MODULE } else { OTHER_MODULE };
                        h.exec(
                            Command::Handoff {
                                session_id: "holder".into(),
                                text: "handoff".into(),
                                paths: vec![path.into()],
                            },
                            now,
                            &[],
                        );
                        if covers_module {
                            active_lease = None;
                        }
                    }
                }
                4 => {
                    if holder_live {
                        h.exec(
                            Command::SessionEnd {
                                session_id: "holder".into(),
                                trail: None,
                            },
                            now,
                            &[],
                        );
                        holder_live = false;
                        active_lease = None;
                    }
                }
                5 => {
                    if holder_live {
                        let old = process(100 + pid_gen, &format!("t-{pid_gen}"));
                        h.exec(
                            Command::ObserveSessionLiveness {
                                session_id: "holder".into(),
                                process: old.clone(),
                                status: LivenessStatus::Exited,
                            },
                            now,
                            &[],
                        );
                        if witnessed {
                            active_lease = None;
                            holder_live = false;
                            witnessed = false;
                        }
                        if rng.below(2) == 0 {
                            pid_gen += 1;
                            let next = process(100 + pid_gen, &format!("t-{pid_gen}"));
                            h.exec(
                                Command::SessionResume {
                                    session_id: "holder".into(),
                                    process: next,
                                    exited: Some(old),
                                },
                                now + 1,
                                &[],
                            );
                            now += 1;
                            holder_live = true;
                            witnessed = true;
                            active_lease = None;
                        }
                    }
                }
                6 => {
                    let next_gen = h.state.generation + 1;
                    let boot = [Event::Booted {
                        generation: next_gen,
                    }];
                    replay_events(&mut h.state, &boot, Some((&mut h.claims, &[]))).unwrap();
                    h.register_sessions(now);
                    holder_live = true;
                    active_lease = None;
                }
                _ => {
                    if let Some((_, expires_at, _)) = &active_lease {
                        now = (*expires_at).max(now);
                        h.expire_at(now);
                        active_lease = None;
                    }
                }
            }

            let target = [Some(MODULE), Some(MIDDLE), None][rng.below(3) as usize];
            let reference = if rng.below(2) == 0 { SYMBOL } else { "Other" };
            let holder_open = h
                .state
                .sessions
                .get("holder")
                .is_some_and(|session| session.generation == h.state.generation)
                && h.state
                    .activity
                    .get("holder")
                    .is_none_or(|activity| !activity.ended);
            let expected_block = holder_open
                && active_lease
                    .as_ref()
                    .is_some_and(|(_, exp, blocking)| *exp > now && *blocking)
                && target == Some(MODULE)
                && reference == SYMBOL;

            let holders = h.query_holders(target, reference, now, true);
            let outcome = h.try_writer(target, reference, now);
            let blocked = matches!(outcome, Outcome::SemanticConflict { .. });
            assert_eq!(
                blocked,
                !holders.is_empty(),
                "seed {seed}: Holders/AdmitTool mismatch (blocked={blocked}, holders={holders:?})"
            );
            assert_eq!(
                blocked, expected_block,
                "seed {seed}: unexpected semantic decision (blocked={blocked}, expected={expected_block})"
            );
        }

        if let Some((_, expires_at, _)) = active_lease {
            now = now.max(expires_at);
            h.expire_at(now);
        }
        assert!(
            h.query_holders(Some(MODULE), SYMBOL, now, true).is_empty(),
            "seed {seed}: crashed holder still blocked Holders after TTL expiry"
        );
        assert!(
            matches!(
                h.try_writer(Some(MODULE), SYMBOL, now),
                Outcome::Admitted { .. }
            ),
            "seed {seed}: crashed holder still blocked AdmitTool after TTL expiry"
        );
    }
}

#[test]
fn another_sessions_handoff_resume_or_end_keeps_a_live_holders_claim() {
    let mut h = Harness::new();
    h.exec(
        Command::SessionRegister {
            session_id: "bystander".into(),
            workspace_id: "ws".into(),
            parent: None,
            headless: false,
        },
        1,
        &[],
    );
    h.hold_exported(500, 2, true, true, false);
    let still_held = |h: &Harness, step: &str, now: u64| {
        assert!(
            matches!(
                h.try_writer(Some(MODULE), SYMBOL, now),
                Outcome::SemanticConflict { .. }
            ),
            "after the bystander's {step}"
        );
    };
    still_held(&h, "nothing", 3);
    h.exec(
        Command::Handoff {
            session_id: "bystander".into(),
            text: "Handing off core".into(),
            paths: vec![MODULE.into()],
        },
        4,
        &[],
    );
    still_held(&h, "handoff", 5);
    h.exec(
        Command::ObserveSessionLiveness {
            session_id: "bystander".into(),
            process: process(77, "tok-1"),
            status: LivenessStatus::Alive,
        },
        6,
        &[],
    );
    h.exec(
        Command::SessionResume {
            session_id: "bystander".into(),
            process: process(78, "tok-2"),
            exited: Some(process(77, "tok-1")),
        },
        7,
        &[],
    );
    still_held(&h, "resume", 8);
    h.exec(
        Command::SessionEnd {
            session_id: "bystander".into(),
            trail: None,
        },
        9,
        &[],
    );
    still_held(&h, "end", 10);
}
