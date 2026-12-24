//! What touches an agent's files reaches it, however many agents there are.
use crate::records;

use langspan_core::{
    Briefing, Command, FileState, InflightSymbol, ObservedFile, Outcome, SourceOrigin, State,
    ToolIdentity, ToolResult, briefing_keys,
};
use records::{BriefPrepared, Change, ok, run};
use std::collections::BTreeSet;

const PEERS: usize = 100;

fn edited(state: &mut State, session: &str, paths: &[String], now: u64) {
    ok(run(
        state,
        &format!("o-{session}-{now}"),
        Command::Observe {
            session_id: session.into(),
            operation_id: format!("op-{session}-{now}"),
            source: "test".into(),
            tool: "Edit".into(),
            paths: paths.to_vec(),
            result: ToolResult::Succeeded,
            lease_id: None,
        },
        now,
    ));
}

fn changed_by_peers() -> impl Iterator<Item = String> {
    (0..PEERS).map(|n| format!("p{n:03}"))
}

/// A hook's briefing: `keep` cuts it to what the hook's text had room for,
/// and only that is confirmed as told.
fn told(state: &mut State, now: u64, start: bool, keep: impl Fn(&mut Briefing)) -> Briefing {
    let asked = BriefPrepared {
        max_peers: 6,
        deliver: true,
        changes_only: !start,
        confirm: true,
        mentioned: changed_by_peers()
            .map(|name| (name, BTreeSet::from(["src/mine.rs".to_owned()])))
            .collect(),
        ..BriefPrepared::default()
    };
    let mut briefing = match ok(run(state, &format!("b-{now}"), asked.of("me"), now)) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    };
    keep(&mut briefing);
    ok(run(
        state,
        &format!("c-{now}"),
        Command::ConfirmTold {
            session_id: "me".into(),
            keys: briefing_keys(&briefing),
        },
        now,
    ));
    briefing
}

/// `me` and a hundred agents in one checkout.
fn crowd() -> (State, Vec<String>) {
    let peers: Vec<String> = changed_by_peers().collect();
    let mut all: Vec<&str> = peers.iter().map(String::as_str).collect();
    all.push("me");
    (records::ready_with("main", "/repos/app", &all), peers)
}

#[test]
fn every_agent_that_shares_a_file_is_told_once_and_the_rest_is_a_true_count() {
    let (mut state, peers) = crowd();
    edited(&mut state, "me", &["src/shared.rs".into()], 1_000);
    for (n, peer) in peers.iter().enumerate() {
        let own = format!("src/{peer}.rs");
        let paths = [own, "src/shared.rs".into()];
        let count = if n % 4 == 0 { 1 } else { 2 };
        edited(&mut state, peer, &paths[..count], 2_000 + n as u64);
    }
    let sharing: BTreeSet<&str> = (0..PEERS)
        .filter(|n| n % 4 != 0)
        .map(|n| peers[n].as_str())
        .collect();
    let mut heard = BTreeSet::new();
    for step in 0..PEERS as u64 {
        let briefing = told(&mut state, 10_000 + step, step == 0, |b| {
            b.peers.truncate(4)
        });
        for peer in &briefing.peers {
            assert_eq!(peer.overlap, ["src/shared.rs"], "{briefing:?}");
            assert!(
                heard.insert(peer.session_id.clone()),
                "told twice: {peer:?}"
            );
        }
        if briefing.peers.is_empty() {
            assert!(!briefing.changed, "{briefing:?}");
            assert_eq!(briefing.omitted_peers, 25, "only those that share nothing");
            break;
        }
    }
    let heard: BTreeSet<&str> = heard.iter().map(String::as_str).collect();
    assert_eq!(heard, sharing);
}

#[test]
fn every_file_shared_with_one_agent_is_told_once() {
    let (mut state, _) = crowd();
    let shared: Vec<String> = (0..30).map(|n| format!("src/f{n:02}.rs")).collect();
    edited(&mut state, "me", &shared, 1_000);
    edited(&mut state, "p000", &shared, 2_000);
    let mut heard = Vec::new();
    for step in 0..30 {
        let briefing = told(&mut state, 10_000 + step, step == 0, |_| {});
        let Some(peer) = briefing.peers.first() else {
            break;
        };
        heard.extend(peer.overlap.iter().cloned());
        assert_eq!(peer.more_shared as usize, 30 - heard.len(), "{peer:?}");
    }
    heard.sort();
    assert_eq!(heard, shared);
}

#[test]
fn a_crowd_that_shares_nothing_is_a_number_after_the_start() {
    let (mut state, peers) = crowd();
    for (n, peer) in peers.iter().enumerate() {
        edited(
            &mut state,
            peer,
            &[format!("src/{peer}.rs")],
            2_000 + n as u64,
        );
    }
    let start = told(&mut state, 10_000, true, |_| {});
    assert_eq!((start.peers.len(), start.omitted_peers), (6, 94));
    for step in 1..5 {
        let peer = &peers[step as usize];
        edited(
            &mut state,
            peer,
            &[format!("src/new{step}.rs")],
            10_000 + step,
        );
        let next = told(&mut state, 10_010 + step, false, |_| {});
        assert!(!next.changed && next.peers.is_empty(), "{next:?}");
        assert_eq!(next.omitted_peers, 100);
    }
}

/// `count` agents each change one function that `src/mine.rs` calls.
fn changed_by_all(state: &mut State, peers: &[String], now: u64) -> Vec<String> {
    let changed = peers.iter().enumerate().map(|(n, peer)| {
        let path = format!("src/{peer}.rs");
        edited(state, peer, std::slice::from_ref(&path), now + n as u64);
        let change = Change {
            before: Some(format!("fn {peer}(x: u8)")),
            after: Some(format!("fn {peer}(x: u8, y: u8)")),
            ..Change::default()
        };
        ok(run(
            state,
            &format!("i-{peer}"),
            Command::ObserveInterface {
                workspace_id: "main".into(),
                path: path.clone(),
                changes: vec![change.of(peer.as_str(), "function", "signature_changed")],
                unwatched: false,
            },
            now + n as u64,
        ));
        path
    });
    changed.collect()
}

#[test]
fn every_interface_change_that_touches_a_file_is_told_once() {
    let (mut state, peers) = crowd();
    edited(&mut state, "me", &["src/mine.rs".into()], 1_000);
    let changed = changed_by_all(&mut state, &peers, 2_000);
    let mut heard = Vec::new();
    for step in 0..PEERS as u64 {
        let briefing = told(&mut state, 10_000 + step, step == 0, |_| {});
        if briefing.interface_changes.is_empty() {
            break;
        }
        heard.extend(briefing.interface_changes.into_iter().map(|c| c.path));
    }
    heard.sort();
    assert_eq!(heard, changed);
}

#[test]
fn a_write_is_refused_until_its_agent_heard_the_oldest_of_a_hundred_changes() {
    let (mut state, peers) = crowd();
    edited(&mut state, "me", &["src/mine.rs".into()], 1_000);
    let changed = changed_by_all(&mut state, &peers, 2_000);
    let mut heard = Vec::new();
    for step in 0..PEERS as u64 {
        let write = Command::AdmitTool {
            session_id: "me".into(),
            paths: vec!["src/mine.rs".into()],
            ttl_ms: 1,
            operation: ToolIdentity {
                operation_id: format!("write-{step}"),
                source: "test".into(),
                tool: "Edit".into(),
                input_digest: "a".repeat(64),
            },
            base: Vec::new(),
            regions: Vec::new(),
            overwrites: Vec::new(),
            whole_file: Vec::new(),
            called: peers.clone(),
            exclusive_files: false,
            revalidated_from: Vec::new(),
        };
        match run(&mut state, &format!("write-{step}"), write, 10_000 + step) {
            Outcome::InterfaceHeld { changes } => {
                heard.extend(changes.into_iter().map(|change| change.path));
            }
            _ => break,
        }
    }
    heard.sort();
    assert_eq!(heard, changed);
}

#[test]
fn a_file_written_before_forty_others_still_counts_as_this_agents() {
    let (mut state, _) = crowd();
    for n in 0..41 {
        edited(&mut state, "me", &[format!("src/f{n:02}.rs")], 1_000 + n);
    }
    edited(&mut state, "p000", &["src/f00.rs".into()], 2_000);
    let briefing = told(&mut state, 3_000, true, |_| {});
    assert_eq!(briefing.peers[0].overlap, ["src/f00.rs"], "{briefing:?}");
}

#[test]
fn every_move_of_the_checkout_is_told_once() {
    let (mut state, _) = crowd();
    edited(&mut state, "me", &["src/mine.rs".into()], 1_000);
    let branches: Vec<String> = (0..9).map(|n| format!("refs/heads/b{n}")).collect();
    for (n, branch) in branches.iter().enumerate() {
        ok(run(
            &mut state,
            &format!("move-{n}"),
            Command::ObserveCheckout {
                workspace_id: "main".into(),
                from_branch: Some("refs/heads/main".into()),
                to_branch: Some(branch.clone()),
                from_head: Some("a".repeat(40)),
                to_head: Some("b".repeat(40)),
                files: 2,
            },
            2_000 + n as u64,
        ));
    }
    let mut heard = Vec::new();
    for step in 0..9 {
        let briefing = told(&mut state, 10_000 + step, step == 0, |_| {});
        heard.extend(briefing.checkout_changes.into_iter().map(|c| c.to_branch));
    }
    heard.sort();
    assert_eq!(heard, branches.into_iter().map(Some).collect::<Vec<_>>());
}

#[test]
fn every_change_no_agent_reported_is_told_once() {
    let codex: Vec<String> = (0..12).map(|n| format!("codex.s{n:02}")).collect();
    let mut all: Vec<&str> = codex.iter().map(String::as_str).collect();
    all.push("me");
    let mut state = records::ready_with("main", "/repos/app", &all);
    let files: Vec<String> = (0..6).map(|n| format!("src/f{n}.rs")).collect();
    for (n, file) in files.iter().enumerate() {
        let seen: FileState = serde_json::from_value(
            serde_json::json!({"type": "present", "digest": "1".repeat(64)}),
        )
        .unwrap();
        ok(run(
            &mut state,
            &format!("scan-{n}"),
            Command::ObserveUncoordinated {
                workspace_id: "main".into(),
                files: vec![ObservedFile {
                    path: file.clone(),
                    state: seen,
                }],
                scanned_from_ms: None,
            },
            2_000 + n as u64,
        ));
    }
    let mut heard = Vec::new();
    for step in 0..8 {
        let briefing = told(&mut state, 10_000 + step, step == 0, |_| {});
        heard.extend(briefing.uncoordinated.into_iter().flat_map(|u| u.paths));
    }
    heard.sort();
    assert_eq!(heard, files);
}

#[test]
fn work_in_flight_elsewhere_does_not_wait_until_the_messages_stop() {
    let mut state = records::ready_with("main", "/repos/app", &["me", "bob"]);
    for (id, root) in [("main", "/repos/app"), ("tree", "/repos/tree")] {
        if id == "tree" {
            ok(run(&mut state, "w-tree", records::workspace(id, root), 0));
        }
        ok(run(
            &mut state,
            &format!("g-{id}"),
            Command::ObserveWorkspaceGit {
                workspace_id: id.into(),
                repository_id: "repo".into(),
                branch_ref: Some(format!("refs/heads/{id}")),
            },
            0,
        ));
    }
    edited(&mut state, "me", &["src/mine.rs".into()], 1_000);
    ok(run(
        &mut state,
        "m1",
        Command::SendMessage {
            workspace_id: "main".into(),
            from: Some("bob".into()),
            to: Some("me".into()),
            text: "hello".into(),
            paths: Vec::new(),
            to_paths: Vec::new(),
            sender_source: None,
        },
        2_000,
    ));
    let brief = Command::BriefPrepared {
        session_id: "me".into(),
        max_peers: 6,
        deliver: true,
        mid_turn: true,
        recent: false,
        mcp: false,
        changes_only: true,
        confirm: false,
        confirm_messages: false,
        confirm_inflight: false,
        defer_messages: false,
        left: Vec::new(),
        inflight: vec![InflightSymbol {
            workspace_id: "tree".into(),
            path: "src/quota.rs".into(),
            name: "quota".into(),
            kind: "function".into(),
            signature: "fn quota() -> u64".into(),
            mentioned_in: vec!["src/mine.rs".into()],
            renamed_from: None,
        }],
        mentioned: Default::default(),
    };
    let Outcome::Briefing { briefing } = ok(run(&mut state, "b1", brief, 3_000)) else {
        panic!("not a briefing");
    };
    assert_eq!((briefing.messages.len(), briefing.inflight.len()), (1, 1));
}

#[test]
fn an_edit_of_any_file_read_in_the_last_half_hour_is_told() {
    let (mut state, _) = crowd();
    let files: Vec<String> = (0..200).map(|n| format!("src/f{n:03}.rs")).collect();
    let seen: FileState =
        serde_json::from_value(serde_json::json!({"type": "present", "digest": "1".repeat(64)}))
            .unwrap();
    for (n, file) in files.iter().enumerate() {
        ok(run(
            &mut state,
            &format!("read-{n}"),
            Command::ObserveSource {
                session_id: "me".into(),
                files: vec![ObservedFile {
                    path: file.clone(),
                    state: seen.clone(),
                }],
                origin: SourceOrigin::Read,
            },
            1_000 + n as u64,
        ));
    }
    for (n, some) in files.chunks(50).enumerate() {
        edited(&mut state, "p000", some, 5_000 + n as u64);
    }
    let mut heard = Vec::new();
    for step in 0..30 {
        let briefing = told(&mut state, 10_000 + step, step == 0, |_| {});
        heard.extend(briefing.stale_reads.into_iter().map(|stale| stale.path));
    }
    heard.sort();
    assert_eq!(heard, files);
}
