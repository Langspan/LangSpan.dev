use super::*;
use langspan_core::{
    ChangeKind, FileState, KeyedWrite, ObservedFile, SemanticStatus, ToolIdentity, UnitKey,
};
use sha2::{Digest, Sha256};

#[path = "semantic_live.rs"]
mod live;
#[path = "semantic_page.rs"]
mod page;

const SOURCE: &str = "pub struct Clock;\npub(crate) struct Local;\n";
const OPTIONS: &[(&str, &str)] = &[("LANGSPAN_TEST_SCAN_EVERY_MS", "40")];

fn holder(name: &str, kind: ChangeKind) -> Command {
    let digest: String = Sha256::digest(SOURCE.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Command::AdmitTool {
        session_id: "alice".into(),
        paths: vec!["api.rs".into()],
        ttl_ms: 60_000,
        operation: ToolIdentity {
            operation_id: "holder".into(),
            source: "test".into(),
            tool: "Edit".into(),
            input_digest: digest.clone(),
        },
        base: vec![ObservedFile {
            path: "api.rs".into(),
            state: FileState::Present {
                digest: digest.clone(),
                kind: langspan_core::FileKind::Regular,
            },
        }],
        regions: vec![],
        overwrites: vec![],
        whole_file: vec![],
        keys: vec![KeyedWrite {
            key: UnitKey::Symbol {
                path: "api.rs".into(),
                symbol: vec![name.into()],
            },
            kind,
            base_version: 0,
            base_hash: digest.clone(),
            observed_hash: digest,
            renamed_to: None,
        }],
        called: vec![],
        exclusive_files: false,
        revalidated_from: Vec::new(),
        git_ignored: None,
    }
}

fn requester() -> Command {
    Command::Admit {
        session_id: "bob".into(),
        paths: vec!["caller.rs".into()],
        ttl_ms: 60_000,
    }
}

fn release(f: &Fixture, by: &str, lease: &str) {
    assert!(matches!(
        f.call(
            &format!("release-{lease}"),
            Command::Complete {
                session_id: by.into(),
                lease_id: lease.into(),
            }
        )
        .outcome,
        Outcome::Completed { .. }
    ));
}

fn warm(f: &Fixture) {
    support::wait_until("warm semantic index", Duration::from_secs(20), || {
        matches!(f.call("status", Command::Status).outcome, Outcome::Status {
            summary: Some(summary),
            ..
        } if summary.semantic_status.get("w") == Some(&SemanticStatus::Warm))
    });
}

fn indexed_fixture(options: &[(&str, &str)]) -> Fixture {
    let mut f = Fixture::new();
    let root = f.root.join("workspace");
    support::git(&root, &["init", "-q"]);
    for (file, body) in [
        ("api.rs", SOURCE),
        ("lib.rs", "mod api; mod caller;"),
        (
            "caller.rs",
            "use crate::api::{Clock, Local};\nfn run(_: Clock, _: Local) {}",
        ),
    ] {
        fs::write(root.join(file), body).unwrap();
    }
    support::git(&root, &["add", "api.rs", "lib.rs", "caller.rs"]);
    support::git(&root, &["commit", "-qm", "fixture"]);
    f.start_with(options);
    f.setup();
    warm(&f);
    f
}

#[test]
fn restored_public_claim_and_signature_change_refuse_until_release_or_handoff() {
    let mut f = indexed_fixture(OPTIONS);
    f.stop();
    f.start_with(OPTIONS);
    for id in ["alice", "bob"] {
        assert!(matches!(
            f.call(
                &format!("new-{id}"),
                Command::SessionRegister {
                    session_id: id.into(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: false
                }
            )
            .outcome,
            Outcome::Session { .. }
        ));
    }
    warm(&f);
    for (i, (name, kind, blocks)) in [
        ("Local", ChangeKind::SignatureChange, false),
        ("Clock", ChangeKind::BodyEdit, false),
        ("Clock", ChangeKind::Replace, true),
        ("Clock", ChangeKind::SignatureChange, true),
    ]
    .into_iter()
    .enumerate()
    {
        let grant = format!("grant-{i}");
        let caller = format!("caller-{i}");
        let outcome = f.call(&grant, holder(name, kind)).outcome;
        assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
        let outcome = f.call(&caller, requester()).outcome;
        if blocks {
            assert!(
                matches!(outcome, Outcome::SemanticConflict { ref symbol, .. } if symbol == name),
                "{outcome:?}"
            );
            if kind == ChangeKind::SignatureChange {
                f.call(
                    "handoff",
                    Command::Handoff {
                        session_id: "alice".into(),
                        text: "Take over".into(),
                        paths: vec!["api.rs".into()],
                    },
                );
            } else {
                release(&f, "alice", &grant);
            }
            let resumed = format!("resumed-{i}");
            assert!(matches!(
                f.call(&resumed, requester()).outcome,
                Outcome::Admitted { .. }
            ));
            release(&f, "bob", &resumed);
        } else {
            assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
            release(&f, "bob", &caller);
            release(&f, "alice", &grant);
        }
    }
}

#[test]
fn semantic_refusal_names_the_holder_and_reserves_no_requested_paths() {
    let f = indexed_fixture(OPTIONS);
    assert!(matches!(
        f.call("lease-a", holder("Clock", ChangeKind::SignatureChange))
            .outcome,
        Outcome::Admitted { .. }
    ));
    let request = Command::Admit {
        session_id: "bob".into(),
        paths: vec!["free.rs".into(), "caller.rs".into()],
        ttl_ms: 60_000,
    };
    let outcome = f.call("mixed", request).outcome;
    assert!(matches!(
        outcome,
        Outcome::SemanticConflict {
            holder_session_id, holder_scope, requested_scope, symbol,
            semantic_status: Some(SemanticStatus::Warm), ..
        } if holder_session_id == "alice" && holder_scope == "api.rs"
            && requested_scope == "caller.rs" && symbol == "Clock"
    ));
    let Outcome::Status { state, .. } = f.call("after-refusal", Command::Status).outcome else {
        panic!("expected daemon status");
    };
    assert_eq!(state.leases().len(), 1);
    let lease = &state.leases()["lease-a"];
    assert_eq!(lease.session_id, "alice");
    assert_eq!(lease.paths, ["api.rs"]);
    assert!(lease.regions.is_empty());
    assert!(matches!(
        f.call(
            "free",
            Command::Admit {
                session_id: "alice".into(),
                paths: vec!["free.rs".into()],
                ttl_ms: 60_000,
            }
        )
        .outcome,
        Outcome::Admitted { .. }
    ));
}

#[test]
fn held_public_claim_stops_refusing_after_private_reparse() {
    let f = indexed_fixture(OPTIONS);
    assert!(matches!(
        f.call("claim", holder("Clock", ChangeKind::Replace))
            .outcome,
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        f.call("public", requester()).outcome,
        Outcome::SemanticConflict { .. }
    ));
    fs::write(f.root.join("workspace/api.rs"), "struct Clock;\n").unwrap();
    let mut attempt = 0;
    support::wait_until(
        "caller admitted after private reparse",
        Duration::from_secs(20),
        || {
            attempt += 1;
            matches!(
                f.call(&format!("private-{attempt}"), requester()).outcome,
                Outcome::Admitted { .. }
            )
        },
    );
}

#[test]
fn semantic_same_path_new_registration_has_no_old_public_evidence() {
    let f = indexed_fixture(OPTIONS);
    let root = f.root.join("workspace");
    support::owner_grants(&f.state_dir(), true);
    assert!(matches!(
        f.call(
            "remove",
            Command::WorkspaceRemove {
                workspace_id: "w".into(),
                apply: true
            }
        )
        .outcome,
        Outcome::WorkspaceRemoval { applied: true, .. }
    ));
    fs::write(root.join("caller.rs"), "fn independent() {}").unwrap();
    assert!(matches!(
        f.call(
            "reregister",
            Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: root.to_string_lossy().into_owned()
            }
        )
        .outcome,
        Outcome::Workspace { .. }
    ));
    for id in ["alice", "bob"] {
        assert!(matches!(
            f.call(
                &format!("again-{id}"),
                Command::SessionRegister {
                    session_id: id.into(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: false
                }
            )
            .outcome,
            Outcome::Session { .. }
        ));
    }
    warm(&f);
    assert!(matches!(
        f.call("claim", holder("Clock", ChangeKind::Replace))
            .outcome,
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        f.call("no-edge", requester()).outcome,
        Outcome::Admitted { .. }
    ));
}

fn holders(f: &Fixture, id: &str) -> Vec<langspan_core::Conflict> {
    match f
        .call(
            id,
            Command::Holders {
                session_id: "bob".into(),
                paths: vec!["caller.rs".into()],
                base: vec![],
                regions: vec![],
            },
        )
        .outcome
    {
        Outcome::Holders { holders } => holders,
        other => panic!("expected holders, got {other:?}"),
    }
}

#[test]
fn semantic_holders_poll_follows_the_claim() {
    let f = indexed_fixture(OPTIONS);
    assert!(matches!(
        f.call("holder", holder("Clock", ChangeKind::SignatureChange))
            .outcome,
        Outcome::Admitted { .. }
    ));
    let outcome = f.call("caller", requester()).outcome;
    assert!(
        matches!(outcome, Outcome::SemanticConflict { ref symbol, .. } if symbol == "Clock"),
        "{outcome:?}"
    );
    let held = holders(&f, "poll-held");
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].session_id, "alice");
    assert_eq!(held[0].paths, ["api.rs"]);
    release(&f, "alice", "holder");
    assert!(holders(&f, "poll-free").is_empty());
    assert!(matches!(
        f.call("resumed", requester()).outcome,
        Outcome::Admitted { .. }
    ));
}

#[test]
fn dashboard_carries_the_semantic_refusal_for_the_live_map() {
    let f = indexed_fixture(OPTIONS);
    assert!(matches!(
        f.call("holder", holder("Clock", ChangeKind::SignatureChange))
            .outcome,
        Outcome::Admitted { .. }
    ));
    let refused = f.call("caller", requester()).outcome;
    let Outcome::SemanticConflict { retry_after_ms, .. } = refused else {
        panic!("expected a semantic refusal, got {refused:?}");
    };
    let Outcome::Dashboard { dashboard } = f.call("dashboard", Command::Dashboard).outcome else {
        panic!("expected the dashboard");
    };
    let denials = serde_json::to_value(&dashboard.denials).unwrap();
    let rows = denials["semantic_conflicts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        rows.iter().any(|row| row["session_id"] == "bob"
            && row["holders"] == serde_json::json!(["alice"])
            && row["paths"] == serde_json::json!(["caller.rs"])
            && row["semantic"]
                == serde_json::json!({
                    "symbol": "Clock",
                    "edge": {"relation": "uses", "symbol": "Clock", "hops": 1},
                    "holderScope": "api.rs",
                    "requestedScope": "caller.rs",
                    "retry_after_ms": retry_after_ms,
                })),
        "{denials:#}"
    );
}

fn denials_of(f: &Fixture, id: &str) -> serde_json::Value {
    let Outcome::Dashboard { dashboard } = f.call(id, Command::Dashboard).outcome else {
        panic!("expected the dashboard");
    };
    serde_json::to_value(&dashboard.denials).unwrap()
}

#[test]
fn dashboard_semantic_rows_keep_the_requested_path_and_spare_literal_conflicts() {
    let f = indexed_fixture(OPTIONS);
    let admit = |id: &str, session: &str, paths: &[&str]| {
        f.call(
            id,
            Command::Admit {
                session_id: session.into(),
                paths: paths.iter().map(|p| (*p).into()).collect(),
                ttl_ms: 60_000,
            },
        )
        .outcome
    };
    assert!(matches!(
        admit("lib", "alice", &["lib.rs"]),
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        admit("literal", "bob", &["lib.rs"]),
        Outcome::Conflict { .. }
    ));
    assert!(matches!(
        f.call("holder", holder("Clock", ChangeKind::SignatureChange))
            .outcome,
        Outcome::Admitted { .. }
    ));
    for n in 0..=langspan_core::DASHBOARD_ITEMS / 2 {
        let outcome = admit(&format!("caller-{n}"), "bob", &["free.rs", "caller.rs"]);
        assert!(
            matches!(&outcome, Outcome::SemanticConflict { requested_scope, .. } if requested_scope == "caller.rs"),
            "{outcome:?}"
        );
    }
    let denials = denials_of(&f, "held");
    let literal = denials["conflicts"].as_array().cloned().unwrap_or_default();
    assert!(
        literal
            .iter()
            .any(|row| row["paths"] == serde_json::json!(["lib.rs"])
                && row["holders"] == serde_json::json!(["alice"])),
        "{denials:#}"
    );
    assert!(
        literal.iter().all(|row| row.get("semantic").is_none()),
        "{denials:#}"
    );
    let semantic = denials["semantic_conflicts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(!semantic.is_empty(), "{denials:#}");
    for row in &semantic {
        assert_eq!(
            row["paths"],
            serde_json::json!(["free.rs", "caller.rs"]),
            "{row:#}"
        );
        assert_eq!(row["semantic"]["requestedScope"], "caller.rs", "{row:#}");
        assert_eq!(row["semantic"]["holderScope"], "api.rs", "{row:#}");
    }
    release(&f, "alice", "holder");
    assert!(matches!(
        admit("unrelated", "alice", &["api.rs"]),
        Outcome::Admitted { .. }
    ));
    let after = denials_of(&f, "reacquired");
    assert!(
        after["semantic_conflicts"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{after:#}"
    );
}

#[test]
fn production_daemon_refuses_a_direct_importer_by_default() {
    let f = indexed_fixture(&[]);
    assert!(matches!(
        f.call("holder", holder("Clock", ChangeKind::SignatureChange))
            .outcome,
        Outcome::Admitted { .. }
    ));
    let outcome = f.call("caller", requester()).outcome;
    assert!(
        matches!(outcome, Outcome::SemanticConflict { ref symbol, .. } if symbol == "Clock"),
        "{outcome:?}"
    );
}

#[test]
fn semantic_blocking_can_be_disabled_on_a_warm_graph_for_tests() {
    let f = indexed_fixture(&[("LANGSPAN_TEST_SEMANTIC_BLOCKING_OFF", "1")]);
    assert!(matches!(
        f.call("holder", holder("Clock", ChangeKind::SignatureChange))
            .outcome,
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        f.call("caller", requester()).outcome,
        Outcome::Admitted { .. }
    ));
}

#[test]
#[ignore = "measure fresh semantic refusal requests through the daemon socket"]
fn semantic_refusal_latency() {
    let f = indexed_fixture(OPTIONS);
    assert!(matches!(
        f.call("lease", holder("Clock", ChangeKind::SignatureChange))
            .outcome,
        Outcome::Admitted { .. }
    ));
    let mut samples = Vec::new();
    for n in 0..512 {
        let id = format!("attempt-{n}");
        let command = requester();
        let start = Instant::now();
        let reply = f.call(&id, command);
        samples.push(start.elapsed());
        assert!(!reply.replayed);
        assert!(matches!(
            reply.outcome,
            Outcome::SemanticConflict {
                semantic_status: Some(SemanticStatus::Warm),
                ..
            }
        ));
    }
    samples.sort_unstable();
    println!(
        "512 fresh socket refusals: p50 {:?}, p99 {:?}, max {:?}",
        samples[256], samples[506], samples[511]
    );
    assert!(samples[506] <= Duration::from_millis(1));
}
