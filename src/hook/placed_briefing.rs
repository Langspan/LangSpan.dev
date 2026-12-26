use super::*;
use langspan_core::{Briefing, Note, PeerWork, RecentPath, StaleRead};

pub(super) fn peer(id: &str, paths: &[String]) -> PeerWork {
    PeerWork {
        session_id: format!("codex.{id}"),
        workspace_id: "w".into(),
        workspace_root: "/repos/app".into(),
        same_workspace: true,
        branch_ref: Some("refs/heads/main".into()),
        liveness: None,
        ended: false,
        summary: Some("fix the upload retry".into()),
        intent: None,
        editing: Vec::new(),
        recent: paths
            .iter()
            .map(|path| RecentPath {
                path: path.clone(),
                age_ms: 1_000,
                elsewhere: false,
            })
            .collect(),
        overlap: Vec::new(),
        target_overlap: Vec::new(),
        more_shared: 0,
        relation: None,
        place_told: false,
    }
}

pub(super) fn briefing(peers: Vec<PeerWork>) -> Briefing {
    Briefing {
        session_id: "claude-code.me".into(),
        changed: true,
        peers,
        omitted_peers: 0,
        sharing: None,
        unchanged: 0,
        delta: false,
        stale_reads: Vec::new(),
        interface_changes: Vec::new(),
        interface_notice_ids: Vec::new(),
        inflight: Vec::new(),
        omitted_changes: 0,
        notes: Vec::new(),
        messages: Vec::new(),
        more_messages: 0,
        checkout_changes: Vec::new(),
        uncoordinated: Vec::new(),
        left_work: Vec::new(),
        recent: None,
    }
}

fn paths(prefix: &str, count: usize, width: usize) -> Vec<String> {
    (0..count)
        .map(|n| format!("src/{prefix}{n}_{}.rs", "x".repeat(width)))
        .collect()
}

fn assert_placed_items_are_shown(text: &str, placed: &Briefing) {
    for peer in &placed.peers {
        let id = peer.session_id.trim_start_matches("codex.");
        assert!(text.contains(&format!("codex session {id}")), "{text}");
        for path in peer
            .overlap
            .iter()
            .chain(&peer.target_overlap)
            .chain(&peer.editing)
            .chain(peer.recent.iter().map(|recent| &recent.path))
        {
            assert!(text.contains(&quoted(path)), "{path} not in {text}");
        }
        if let Some(summary) = &peer.summary {
            assert!(text.contains(&quoted(summary)), "{text}");
        }
    }
    for note in &placed.notes {
        assert!(text.contains(&format!("{:?}", note.text)), "{text}");
    }
    for stale in &placed.stale_reads {
        assert!(text.contains(&quoted(&stale.path)), "{text}");
    }
}

#[test]
fn the_line_for_the_rest_of_a_crowd_has_room_or_is_not_placed() {
    let mut crowd = briefing(
        (0..6)
            .map(|n| peer(&format!("peer{n}"), &paths("own", 4, 90)))
            .collect(),
    );
    crowd.sharing = Some(langspan_core::Sharing {
        sessions: 94,
        files: 1,
        paths: vec!["src/shared.rs".into()],
        keys: vec![7],
    });
    let line = "\n94 more session(s) work on 1 file(s) of yours: \"src/shared.rs\"\n";
    let (text, placed) = render_peers_placed(&crowd, 2_400, None);
    assert!(text.contains(line) && text.len() <= 2_400, "{text}");
    assert!(langspan_core::briefing_keys(&placed).contains(&7));
    let (text, placed) = render_peers_placed(&crowd, 500, None);
    assert!(
        !text.contains(line) && text.contains("100 other session(s)"),
        "{text}"
    );
    assert!(!langspan_core::briefing_keys(&placed).contains(&7));
}

#[test]
fn a_briefing_that_fits_places_everything() {
    let delivered = briefing(vec![
        peer("bob", &paths("a", 2, 4)),
        peer("carol", &paths("b", 1, 4)),
    ]);
    let (text, placed) = render_briefing_placed(&delivered, BRIEFING_LIMIT, None);
    assert_placed_items_are_shown(&text, &placed);
    assert_eq!(placed, delivered);
}

#[test]
fn a_peer_line_that_does_not_fit_is_not_placed() {
    let delivered = briefing(
        (0..16)
            .map(|n| peer(&format!("peer{n}"), &paths(&format!("p{n}_"), 3, 150)))
            .collect(),
    );
    let (text, placed) = render_briefing_placed(&delivered, BRIEFING_LIMIT, None);
    assert!(text.contains("other session(s)"), "{text}");
    assert!(placed.peers.len() < delivered.peers.len(), "{text}");
    assert_placed_items_are_shown(&text, &placed);
    let kept = langspan_core::briefing_keys(&placed);
    let left_out = briefing(
        delivered
            .peers
            .iter()
            .filter(|peer| !placed.peers.iter().any(|p| p.session_id == peer.session_id))
            .cloned()
            .collect(),
    );
    assert!(!left_out.peers.is_empty());
    for key in langspan_core::briefing_keys(&left_out) {
        assert!(!kept.contains(&key), "a left-out peer is told");
    }
}

#[test]
fn paths_past_a_cut_and_a_task_cut_short_are_not_placed() {
    let mut long = peer("bob", &paths("r", 30, 30));
    long.summary = Some("t".repeat(300));
    let delivered = briefing(vec![long]);
    let (text, placed) = render_briefing_placed(&delivered, BRIEFING_LIMIT, None);
    let shown = &placed.peers[0];
    assert!(!shown.recent.is_empty(), "{text}");
    assert!(shown.recent.len() < 30, "{text}");
    assert_eq!(shown.summary, None, "the task was cut: {text}");
    assert_placed_items_are_shown(&text, &placed);
    let next = &delivered.peers[0].recent[shown.recent.len()].path;
    assert!(
        !text.contains(&format!("{} (1s ago)", quoted(next))),
        "{text}"
    );
}

#[test]
fn notices_without_room_and_a_stale_list_cut_short_are_not_placed() {
    let mut delivered = briefing(Vec::new());
    delivered.notes = (0..10)
        .map(|n| Note {
            note_id: format!("note-{n}"),
            workspace_id: "w".into(),
            author: None,
            text: format!("{n} {}", "n".repeat(300)),
            paths: Vec::new(),
            anchor: None,
            anchor_state: None,
            tags: Vec::new(),
        })
        .collect();
    delivered.stale_reads = paths("s", 30, 30)
        .into_iter()
        .map(|path| StaleRead {
            path,
            session_id: "codex.bob".into(),
            age_ms: 1_000,
        })
        .collect();
    let (text, placed) = render_briefing_placed(&delivered, BRIEFING_LIMIT, None);
    assert!(text.contains("other change(s)"), "{text}");
    assert!(placed.notes.len() < delivered.notes.len(), "{text}");
    assert!(!placed.stale_reads.is_empty(), "{text}");
    assert!(
        placed.stale_reads.len() < delivered.stale_reads.len(),
        "{text}"
    );
    assert_placed_items_are_shown(&text, &placed);
    let next = &delivered.stale_reads[placed.stale_reads.len()].path;
    assert!(!text.contains(&quoted(next)), "{text}");
}

#[test]
fn a_stale_read_names_the_whole_session_id() {
    let session_id = format!("claude-code.{}", "s".repeat(116));
    let mut delivered = briefing(Vec::new());
    delivered.stale_reads = vec![StaleRead {
        path: "src/a.rs".into(),
        session_id: session_id.clone(),
        age_ms: 1_000,
    }];
    let (text, _) = render_briefing_placed(&delivered, BRIEFING_LIMIT, None);
    assert!(
        text.contains(&format!("(edited by session {session_id}, ")),
        "{text}"
    );
}
