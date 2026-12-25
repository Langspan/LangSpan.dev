//! What touches an agent's files reaches it, however many agents there are.
use crate::records;

use langspan_core::{
    Briefing, Command, FileState, InflightSymbol, Mentioned, ObservedFile, Outcome, SourceOrigin,
    State, ToolIdentity, ToolResult, briefing_keys,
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

fn mentioned() -> Mentioned {
    changed_by_peers()
        .map(|name| (name, BTreeSet::from(["src/mine.rs".to_owned()])))
        .collect()
}

/// A hook's briefing: `keep` cuts it to what the hook's text had room for,
/// and only that is confirmed as told.
fn told(state: &mut State, now: u64, start: bool, keep: impl Fn(&mut Briefing)) -> Briefing {
    let asked = BriefPrepared {
        max_peers: 6,
        deliver: true,
        changes_only: !start,
        confirm: true,
        mentioned: mentioned(),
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
            notice_ids: Vec::new(),
            names: Default::default(),
        },
        now,
    ));
    briefing
}

fn write(session: &str, path: &str, id: &str, ttl_ms: u64) -> Command {
    Command::AdmitTool {
        session_id: session.into(),
        paths: vec![path.into()],
        ttl_ms,
        operation: ToolIdentity {
            operation_id: id.into(),
            source: "test".into(),
            tool: "Edit".into(),
            input_digest: "a".repeat(64),
        },
        base: Vec::new(),
        regions: Vec::new(),
        overwrites: Vec::new(),
        whole_file: Vec::new(),
        called: Vec::new(),
        exclusive_files: false,
        revalidated_from: Vec::new(),
    }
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
    let start = told(&mut state, 10_000, true, |b| b.peers.truncate(4));
    let rest = start.sharing.expect("the others in one line");
    assert_eq!((rest.sessions, rest.files), (69, 1));
    assert_eq!(rest.paths, ["src/shared.rs"]);
    assert_eq!(start.omitted_peers, 25, "only those that share nothing");
    let next = told(&mut state, 10_001, false, |_| {});
    assert_eq!((next.peers.len(), &next.sharing), (2, &None), "{next:?}");
    let named: BTreeSet<&str> = (start.peers.iter().chain(&next.peers))
        .map(|peer| peer.session_id.as_str())
        .collect();
    assert_eq!(named.len(), 6, "none twice");
    assert!(named.is_subset(&sharing));
    let last = told(&mut state, 10_002, false, |_| {});
    assert!(!last.changed && last.peers.is_empty(), "{last:?}");
    edited(&mut state, "p000", &["src/shared.rs".into()], 10_003);
    let new = told(&mut state, 10_004, false, |_| {});
    assert_eq!((new.peers.len(), new.sharing), (1, None));
    assert_eq!(new.peers[0].session_id, "p000");
}

#[test]
fn a_crowd_with_more_shared_files_than_one_answer_records_is_told_over_several() {
    let (mut state, peers) = crowd();
    let shared: Vec<String> = (0..8).map(|n| format!("src/f{n}.rs")).collect();
    edited(&mut state, "me", &shared, 1_000);
    for (n, peer) in peers.iter().enumerate() {
        edited(&mut state, peer, &shared, 2_000 + n as u64);
    }
    let (mut named, mut counted) = (0, 0);
    for step in 0..PEERS as u64 {
        let briefing = told(&mut state, 10_000 + step, step == 0, |_| {});
        if !briefing.changed {
            break;
        }
        named += briefing.peers.len();
        counted += briefing.sharing.map_or(0, |rest| rest.sessions as usize);
    }
    assert_eq!(named + counted, PEERS, "each once");
}

#[test]
fn in_a_crowd_a_hold_on_a_file_read_again_is_told_again() {
    let (mut state, _) = all_on_one_file();
    let shared = ["src/shared.rs".to_owned()];
    ok(run(
        &mut state,
        "hold",
        write("p007", "src/shared.rs", "hold", 60_000),
        9_000,
    ));
    told(&mut state, 10_000, true, |_| {});
    assert!(!told(&mut state, 10_001, false, |_| {}).changed);
    edited(&mut state, "me", &shared, 10_002);
    let again = told(&mut state, 10_003, false, |_| {});
    assert_eq!((again.peers.len(), &again.sharing), (1, &None), "{again:?}");
    assert_eq!(again.peers[0].session_id, "p007");
    assert_eq!(again.omitted_peers, 0, "all were told");
    assert_eq!(again.peers[0].editing, shared);
}

#[test]
fn in_a_crowd_an_agent_once_named_is_followed_and_the_others_are_not() {
    let (mut state, _) = all_on_one_file();
    let start = told(&mut state, 10_000, true, |_| {});
    let named = &start.peers[0].session_id;
    assert_eq!((named.as_str(), start.peers.len()), ("p099", 6));
    for peer in ["p001", "p099"] {
        let end = Command::SessionEnd {
            session_id: peer.into(),
        };
        ok(run(&mut state, &format!("end-{peer}"), end, 10_001));
    }
    for (n, peer) in ["p002", "p098"].into_iter().enumerate() {
        edited(&mut state, peer, &["src/own.rs".into()], 10_002 + n as u64);
    }
    let next = told(&mut state, 10_010, false, |_| {});
    let heard: BTreeSet<(&str, bool, usize)> = (next.peers.iter())
        .map(|peer| (peer.session_id.as_str(), peer.ended, peer.recent.len()))
        .collect();
    let news = BTreeSet::from([("p098", false, 1), ("p099", true, 0)]);
    assert_eq!(heard, news, "{next:?}");
    assert_eq!((next.sharing, next.omitted_peers), (None, 0));
    assert!(!told(&mut state, 10_011, false, |_| {}).changed);
}

#[test]
fn every_other_kind_of_news_comes_beside_the_line_for_the_crowd() {
    let (mut state, peers) = crowd();
    second_worktree(&mut state);
    let mine = ["src/mine.rs".to_owned(), "src/shared.rs".to_owned()];
    edited(&mut state, "me", &mine, 1_000);
    let seen: FileState =
        serde_json::from_value(serde_json::json!({"type": "present", "digest": "1".repeat(64)}))
            .unwrap();
    let read = Command::ObserveSource {
        session_id: "me".into(),
        files: vec![ObservedFile {
            path: "src/read.rs".into(),
            state: seen,
        }],
        origin: SourceOrigin::Read,
    };
    ok(run(&mut state, "read", read, 1_100));
    edited(&mut state, "p000", &mine[1..], 1_200);
    assert_eq!(told(&mut state, 1_500, true, |_| {}).peers.len(), 1);
    changed_by_all(&mut state, &peers[1..2], 1_600);
    for (n, peer) in peers.iter().enumerate().skip(1) {
        edited(&mut state, peer, &mine[1..], 2_000 + n as u64);
    }
    edited(&mut state, "p002", &["src/read.rs".into()], 2_200);
    let moved = Command::ObserveCheckout {
        workspace_id: "main".into(),
        from_branch: Some("refs/heads/main".into()),
        to_branch: Some("refs/heads/next".into()),
        from_head: Some("a".repeat(40)),
        to_head: Some("b".repeat(40)),
        files: 2,
    };
    ok(run(&mut state, "move", moved, 2_300));
    hello(&mut state, "p003", 2_400);
    let briefing = with_work_in_flight(&mut state, 3_000);
    let rest = briefing.sharing.as_ref().map(|rest| rest.sessions);
    assert_eq!((briefing.peers.len(), rest), (6, Some(93)), "{briefing:?}");
    let found = [
        briefing.stale_reads.len(),
        briefing.interface_changes.len(),
        briefing.checkout_changes.len(),
        briefing.messages.len(),
        briefing.inflight.len(),
    ];
    assert_eq!(found, [1; 5], "{briefing:?}");
}

#[test]
fn a_write_is_refused_with_the_name_of_a_holder_the_crowd_line_only_counted() {
    let (mut state, _) = all_on_one_file();
    let start = told(&mut state, 10_000, true, |_| {});
    assert!(start.peers.iter().all(|peer| peer.session_id != "p007"));
    let hold = write("p007", "src/shared.rs", "hold", 60_000);
    ok(run(&mut state, "hold", hold, 10_001));
    let mine = write("me", "src/shared.rs", "mine", 60_000);
    let Outcome::Conflict { holders } = run(&mut state, "mine", mine, 10_002) else {
        panic!("not refused");
    };
    assert_eq!(holders[0].session_id, "p007");
}

#[test]
fn in_a_crowd_the_agent_that_changed_a_function_this_one_calls_comes_first() {
    let (mut state, peers) = crowd();
    edited(&mut state, "me", &["src/mine.rs".into()], 1_000);
    changed_by_all(&mut state, &peers[..1], 2_000);
    for (n, peer) in peers.iter().enumerate() {
        edited(&mut state, peer, &["src/mine.rs".into()], 3_000 + n as u64);
    }
    let start = told(&mut state, 10_000, true, |_| {});
    let named: Vec<&str> = (start.peers.iter())
        .map(|peer| peer.session_id.as_str())
        .collect();
    assert_eq!(named, ["p000", "p099", "p098", "p097", "p096", "p095"]);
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
        let id = format!("write-{step}");
        let mut write = write("me", "src/mine.rs", &id, 1);
        if let Command::AdmitTool { called, .. } = &mut write {
            called.clone_from(&peers);
        }
        match run(&mut state, &id, write, 10_000 + step) {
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

fn second_worktree(state: &mut State) {
    for (id, root) in [("main", "/repos/app"), ("tree", "/repos/tree")] {
        if id == "tree" {
            ok(run(state, "w-tree", records::workspace(id, root), 0));
        }
        ok(run(
            state,
            &format!("g-{id}"),
            Command::ObserveWorkspaceGit {
                workspace_id: id.into(),
                repository_id: "repo".into(),
                branch_ref: Some(format!("refs/heads/{id}")),
            },
            0,
        ));
    }
}

fn with_work_in_flight(state: &mut State, now: u64) -> Briefing {
    let brief = Command::BriefPrepared {
        session_id: "me".into(),
        max_peers: 6,
        deliver: true,
        mid_turn: true,
        recent: false,
        mcp: false,
        changes_only: true,
        confirm: false,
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
        mentioned: mentioned(),
    };
    match ok(run(state, &format!("b-{now}"), brief, now)) {
        Outcome::Briefing { briefing } => briefing,
        other => panic!("{other:?}"),
    }
}

fn hello(state: &mut State, from: &str, now: u64) {
    ok(run(
        state,
        "m1",
        Command::SendMessage {
            workspace_id: "main".into(),
            from: Some(from.into()),
            to: Some("me".into()),
            text: "hello".into(),
            paths: Vec::new(),
            to_paths: Vec::new(),
            sender_source: None,
        },
        now,
    ));
}

fn all_on_one_file() -> (State, Vec<String>) {
    let (mut state, peers) = crowd();
    edited(&mut state, "me", &["src/shared.rs".into()], 1_000);
    for (n, peer) in peers.iter().enumerate() {
        edited(
            &mut state,
            peer,
            &["src/shared.rs".into()],
            2_000 + n as u64,
        );
    }
    (state, peers)
}

#[test]
fn work_in_flight_elsewhere_does_not_wait_until_the_messages_stop() {
    let mut state = records::ready_with("main", "/repos/app", &["me", "bob"]);
    second_worktree(&mut state);
    edited(&mut state, "me", &["src/mine.rs".into()], 1_000);
    hello(&mut state, "bob", 2_000);
    let briefing = with_work_in_flight(&mut state, 3_000);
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
