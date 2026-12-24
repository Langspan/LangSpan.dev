//! What touches an agent's files reaches it, however many agents there are.
use crate::records;

use langspan_core::{Briefing, Command, Outcome, State, ToolResult, briefing_keys};
use records::{Brief, ok, run};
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

/// A hook's briefing: `keep` cuts it to what the hook's text had room for,
/// and only that is confirmed as told.
fn told(state: &mut State, now: u64, start: bool, keep: impl Fn(&mut Briefing)) -> Briefing {
    let asked = Brief {
        max_peers: 6,
        deliver: true,
        changes_only: !start,
        confirm: true,
        ..Brief::default()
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
    let peers: Vec<String> = (0..PEERS).map(|n| format!("p{n:03}")).collect();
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
