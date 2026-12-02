//! The bounded status view and the paged record list, on states built in
//! memory: no I/O is needed to decide what a status answer holds.

use langspan_core::{
    FileState, KnownVersion, Lease, LeaseStatus, Note, STATUS_RECENT_MS, Session, SessionActivity,
    State, StatusRecord, TouchedPath, Workspace, shrink_status, status_records, status_view,
};

const NOW: u64 = 10 * STATUS_RECENT_MS;

fn lease(id: &str, session: &str, status: LeaseStatus) -> Lease {
    Lease {
        lease_id: id.into(),
        session_id: session.into(),
        workspace_id: "w".into(),
        paths: vec![format!("src/{id}.rs")],
        generation: 2,
        expires_at_ms: NOW + 60_000,
        status,
        operation: None,
        base_unknown: Vec::new(),
        regions: Vec::new(),
        renamed_to: Vec::new(),
        rebased: Vec::new(),
    }
}

fn session(state: &mut State, id: &str, last_ms: Option<u64>) {
    langspan_core::StatusRecord::Session {
        key: id.into(),
        session: Session {
            session_id: id.into(),
            workspace_id: "w".into(),
            generation: 2,
            parent: None,
            headless: false,
        },
    }
    .apply(state)
    .unwrap();
    if let Some(last_ms) = last_ms {
        langspan_core::StatusRecord::Activity {
            key: id.into(),
            activity: SessionActivity {
                session_id: id.into(),
                generation: 2,
                last_ms,
                ..SessionActivity::default()
            },
        }
        .apply(state)
        .unwrap();
    }
}

fn base() -> State {
    let mut state = State::default();
    state.set_generation(2);
    langspan_core::StatusRecord::Workspace {
        key: "w".into(),
        workspace: Workspace {
            workspace_id: "w".into(),
            root: "/w".into(),
            verified_overlaps: Vec::new(),
        },
    }
    .apply(&mut state)
    .unwrap();
    state
}

fn size(state: &State, summary: &langspan_core::StatusSummary) -> usize {
    serde_json::to_vec(&(state, summary)).unwrap().len()
}

#[test]
fn the_view_lists_open_admissions_counts_closed_ones_and_hides_idle_sessions() {
    let mut state = base();
    session(&mut state, "recent", Some(NOW - 1000));
    session(&mut state, "idle", Some(NOW - STATUS_RECENT_MS - 1));
    session(&mut state, "idle-holder", Some(NOW - STATUS_RECENT_MS - 1));
    session(&mut state, "just-registered", None);
    langspan_core::StatusRecord::Lease {
        key: "open".into(),
        lease: lease("open", "idle-holder", LeaseStatus::Active),
    }
    .apply(&mut state)
    .unwrap();
    for (index, status) in [
        LeaseStatus::Completed,
        LeaseStatus::Expired,
        LeaseStatus::Invalidated,
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("closed-{index}");
        langspan_core::StatusRecord::Lease {
            key: id.clone(),
            lease: lease(&id, "idle", status),
        }
        .apply(&mut state)
        .unwrap();
    }
    langspan_core::StatusRecord::Lease {
        key: "done".into(),
        lease: lease("done", "recent", LeaseStatus::Completed),
    }
    .apply(&mut state)
    .unwrap();

    let (view, summary) = status_view(&state, NOW);
    assert_eq!(view.leases().keys().collect::<Vec<_>>(), ["open"]);
    assert_eq!(summary.closed_admissions["idle"], 3);
    assert_eq!(summary.closed_admissions["recent"], 1);
    assert_eq!(
        view.sessions().keys().collect::<Vec<_>>(),
        ["idle-holder", "just-registered", "recent"]
    );
    assert!(!view.activity().contains_key("idle"));
    assert_eq!(summary.omitted_sessions, 1);
    assert!(summary.omitted.is_empty());
    assert!(view.workspaces().contains_key("w"));
}

#[test]
fn an_oversized_view_sheds_history_then_idle_sessions_but_keeps_open_admissions() {
    let mut state = base();
    for index in 0..400 {
        let id = format!("session-{index:03}");
        session(&mut state, &id, Some(NOW - index));
        let mut activity = state.activity()[&id].clone();
        activity.known = (0..20)
            .map(|file| KnownVersion {
                path: format!("src/{id}/file-{file}.rs"),
                state: FileState::Missing,
                at_ms: NOW,
            })
            .collect();
        activity.touched = vec![TouchedPath {
            path: format!("src/{id}/main.rs"),
            at_ms: NOW,
        }];
        StatusRecord::Activity {
            key: id.clone(),
            activity,
        }
        .apply(&mut state)
        .unwrap();
    }
    for index in 0..40 {
        let id = format!("open-{index:02}");
        langspan_core::StatusRecord::Lease {
            key: id.clone(),
            lease: lease(
                &id,
                &format!("session-{:03}", 399 - index),
                LeaseStatus::Active,
            ),
        }
        .apply(&mut state)
        .unwrap();
    }
    for index in 0..64 {
        StatusRecord::Note {
            key: "w".into(),
            note: Note {
                note_id: format!("note-{index}"),
                workspace_id: "w".into(),
                author: None,
                text: "x".repeat(400),
                paths: Vec::new(),
                anchor: None,
                anchor_state: None,
                tags: Vec::new(),
            },
        }
        .apply(&mut state)
        .unwrap();
    }
    let (mut view, mut summary) = status_view(&state, NOW);
    assert!(
        size(&view, &summary) > 48 * 1024,
        "the fixture must start too large"
    );

    shrink_status(&mut view, &mut summary, |state, summary| {
        size(state, summary) <= 48 * 1024
    });
    assert!(size(&view, &summary) <= 48 * 1024);
    assert_eq!(
        view.leases().len(),
        40,
        "open admissions are never shed first"
    );
    assert_eq!(summary.omitted_open, 0);
    assert!(summary.omitted.iter().any(|part| part == "activity.known"));
    assert!(summary.omitted.iter().any(|part| part == "notes"));
    assert!(summary.omitted_sessions > 0);
    for lease in view.leases().values() {
        assert!(
            view.sessions().contains_key(&lease.session_id),
            "a session holding an open admission stays"
        );
    }
    // The least recently active go first.
    assert!(!view.sessions().contains_key("session-359"));
    assert!(view.workspaces().contains_key("w"));
}

/// Sixteen sessions in one checkout, each holding an admission and told a
/// thousand in-flight signatures, beside 300 old worktrees registered once.
fn shared_checkout() -> State {
    let mut state = base();
    for index in 0..16u64 {
        let id = format!("session-{index:02}");
        session(&mut state, &id, Some(NOW - index));
        let mut activity = state.activity()[&id].clone();
        activity.inflight_told = (0..1024)
            .map(|signature| format!("{signature:064x}"))
            .collect();
        StatusRecord::Activity {
            key: id.clone(),
            activity,
        }
        .apply(&mut state)
        .unwrap();
        let lease_id = format!("open-{index:02}");
        langspan_core::StatusRecord::Lease {
            key: lease_id.clone(),
            lease: lease(&lease_id, &id, LeaseStatus::Active),
        }
        .apply(&mut state)
        .unwrap();
    }
    for index in 0..300 {
        let id = format!("old-worktree-{index:03}");
        langspan_core::StatusRecord::Workspace {
            key: id.as_str().into(),
            workspace: Workspace {
                workspace_id: id.as_str().into(),
                root: format!("/Users/someone/worktrees/{id}"),
                verified_overlaps: Vec::new(),
            },
        }
        .apply(&mut state)
        .unwrap();
        langspan_core::apply(
            &mut state,
            &langspan_core::Event::DiskObserved {
                observation: langspan_core::DiskObservation {
                    observation_id: format!("obs-{index}"),
                    workspace_id: id.clone(),
                    path: "src/a.rs".into(),
                    before: Some(FileState::Present {
                        digest: "a".repeat(64),
                        kind: langspan_core::FileKind::Regular,
                    }),
                    after: FileState::Missing {},
                    related_operation_ids: Vec::new(),
                    observed_at_ms: NOW,
                    generation: 2,
                },
            },
        )
        .unwrap();
        langspan_core::StatusRecord::ScanCoverage {
            key: id,
            coverage: Default::default(),
        }
        .apply(&mut state)
        .unwrap();
    }
    state
}

#[test]
fn sixteen_sessions_in_one_checkout_keep_what_each_holds_within_a_frame() {
    let state = shared_checkout();
    let (mut view, mut summary) = status_view(&state, NOW);
    assert!(
        size(&view, &summary) > 48 * 1024,
        "the fixture must start too large"
    );
    shrink_status(&mut view, &mut summary, |state, summary| {
        size(state, summary) <= 48 * 1024
    });
    assert!(size(&view, &summary) <= 48 * 1024);
    assert_eq!(
        view.sessions().len(),
        16,
        "every session holding work stays"
    );
    assert_eq!(view.leases().len(), 16);
    assert_eq!(summary.omitted_open, 0);
    assert_eq!(view.workspaces().keys().collect::<Vec<_>>(), ["w"]);
    assert!(view.writes().is_empty() && view.scan_coverage().is_empty());
    for part in ["activity.inflight_told", "workspaces"] {
        assert!(summary.omitted.iter().any(|name| name == part), "{part}");
    }

    // A caller that needs every workspace reads them back.
    langspan_core::restore_status(&mut view, &mut summary, &state, &["workspaces"]);
    assert_eq!(view.workspaces().len(), 301);
    assert_eq!(view.writes().len(), 300);
    assert!(!summary.omitted.iter().any(|name| name == "workspaces"));
}

#[test]
fn sessions_whose_admissions_were_left_out_go_too_newest_kept() {
    let mut state = shared_checkout();
    // Each intent is about 9 KiB, never left out while its session is shown:
    // sixteen cannot fit one frame.
    for index in 0..16u64 {
        let id = format!("session-{index:02}");
        langspan_core::StatusRecord::Intent {
            key: id.clone(),
            intent: langspan_core::Intent {
                session_id: id.clone(),
                workspace_id: "w".into(),
                paths: (0..64)
                    .map(|path| format!("src/{id}/{path:0120}.rs"))
                    .collect(),
                summary: "refresh sessions".into(),
                generation: 2,
                changes: Vec::new(),
                reads: Vec::new(),
                parts: Vec::new(),
            },
        }
        .apply(&mut state)
        .unwrap();
    }
    let (mut view, mut summary) = status_view(&state, NOW);
    shrink_status(&mut view, &mut summary, |state, summary| {
        size(state, summary) <= 48 * 1024
    });
    assert!(size(&view, &summary) <= 48 * 1024);
    assert!(summary.omitted_open > 0);
    assert!(!view.sessions().is_empty());
    assert_eq!(summary.omitted_sessions, 16 - view.sessions().len() as u64);
    // The most recently active stay: session-00 was seen last.
    assert!(view.sessions().contains_key("session-00"));
    assert!(!view.sessions().contains_key("session-15"));
    for id in view.intents().keys() {
        assert!(view.sessions().contains_key(id.as_str()), "{id}");
    }
}

#[test]
fn a_page_resumes_after_its_cursor_at_every_split_without_loss_or_repeat() {
    let mut state = base();
    for index in 0..5 {
        let id = format!("s{index}");
        session(&mut state, &id, Some(NOW));
        langspan_core::StatusRecord::Lease {
            key: format!("l{index}"),
            lease: lease(&format!("l{index}"), &id, LeaseStatus::Completed),
        }
        .apply(&mut state)
        .unwrap();
    }
    for workspace in ["a", "b:c", "w"] {
        for index in 0..3 {
            StatusRecord::Note {
                key: workspace.into(),
                note: Note {
                    note_id: format!("{workspace}-{index}"),
                    workspace_id: workspace.into(),
                    author: None,
                    text: format!("note {index}"),
                    paths: Vec::new(),
                    anchor: None,
                    anchor_state: None,
                    tags: Vec::new(),
                },
            }
            .apply(&mut state)
            .unwrap();
        }
    }
    // What the workspace learned about tests that flip is one record.
    let mut learning = langspan_core::TestLearning::default();
    learning.tests.insert(
        "tests".into(),
        [(
            "net::times_out".into(),
            langspan_core::TestHistory {
                runs: vec![true, false, true],
                flaky: true,
                last_flip_ms: NOW,
            },
        )]
        .into_iter()
        .collect(),
    );
    langspan_core::StatusRecord::TestLearning {
        key: "w".into(),
        learning,
    }
    .apply(&mut state)
    .unwrap();
    let all: Vec<(String, StatusRecord)> = status_records(&state, None)
        .unwrap()
        .1
        .map(|(position, record)| (position.after(), record))
        .collect();
    assert_eq!(all.len(), 1 + 5 + 5 + 5 + 9 + 1);
    for split in 0..all.len() {
        let rest: Vec<StatusRecord> = status_records(&state, Some(&all[split].0))
            .unwrap()
            .1
            .map(|(_, record)| record)
            .collect();
        let expected: Vec<StatusRecord> = all[split + 1..]
            .iter()
            .map(|(_, record)| record.clone())
            .collect();
        assert_eq!(rest, expected, "resuming after record {split}");
    }
    let mut rebuilt = State::default();
    rebuilt.set_generation(state.generation());
    for (_, record) in all {
        record.apply(&mut rebuilt).unwrap();
    }
    assert_eq!(rebuilt, state);
}

#[test]
fn a_cursor_position_at_the_integer_limit_is_refused_not_overflowed() {
    let mut state = base();
    StatusRecord::Note {
        key: "w".into(),
        note: Note {
            note_id: "n".into(),
            workspace_id: "w".into(),
            author: None,
            text: "note".into(),
            paths: Vec::new(),
            anchor: None,
            anchor_state: None,
            tags: Vec::new(),
        },
    }
    .apply(&mut state)
    .unwrap();
    // The position after this one does not exist: before the fix, adding one
    // to it panicked in a debug build and wrapped to the first in release.
    let cursor = format!("note:{}:w", usize::MAX);
    match status_records(&state, Some(&cursor)) {
        Err(error) => assert_eq!(error.code, "invalid_cursor"),
        Ok((_, records)) => panic!("accepted, giving {} record(s)", records.count()),
    }
}

fn adoption(from: &str, to: &str) -> langspan_core::Adoption {
    langspan_core::Adoption {
        from: from.into(),
        session_id: to.into(),
        workspace_id: "w".into(),
        reason: None,
        at_ms: NOW,
        generation: 2,
    }
}

#[test]
fn paged_records_carry_adoptions_so_the_whole_state_rebuilds_them() {
    let mut state = base();
    session(&mut state, "ended", Some(NOW - 2 * STATUS_RECENT_MS));
    session(&mut state, "adopter", Some(NOW));
    StatusRecord::Adoption {
        key: "ended".into(),
        adoption: adoption("ended", "adopter"),
    }
    .apply(&mut state)
    .unwrap();
    let mut rebuilt = State::default();
    rebuilt.set_generation(state.generation());
    for (_, record) in status_records(&state, None).unwrap().1 {
        record.apply(&mut rebuilt).unwrap();
    }
    assert_eq!(rebuilt.adoptions(), state.adoptions());
    assert_eq!(rebuilt, state);
}

#[test]
fn a_session_that_adopted_many_ended_sessions_still_gets_a_bounded_status() {
    let mut state = base();
    session(&mut state, "adopter", Some(NOW));
    // Independent ended sessions, each adopted by the same caller: no chain
    // limit applies, so only the view's own trimming bounds this map.
    for index in 0..2000 {
        let from = format!("ended-session-with-a-long-identifier-{index:05}");
        StatusRecord::Adoption {
            key: from.clone(),
            adoption: adoption(&from, "adopter"),
        }
        .apply(&mut state)
        .unwrap();
    }
    let (mut view, mut summary) = status_view(&state, NOW);
    assert!(
        size(&view, &summary) > 48 * 1024,
        "the fixture must start too large"
    );
    shrink_status(&mut view, &mut summary, |state, summary| {
        size(state, summary) <= 48 * 1024
    });
    assert!(size(&view, &summary) <= 48 * 1024);
    assert!(summary.omitted.iter().any(|part| part == "adoptions"));
    assert!(view.sessions().contains_key("adopter"));

    // Restored, it holds only the adoptions of sessions still in the view.
    // The view without session `adopter`: its JSON form, less that session.
    let mut json = serde_json::to_value(&view).unwrap();
    json["sessions"].as_object_mut().unwrap().remove("adopter");
    let mut view: State = serde_json::from_value(json).unwrap();
    session(&mut view, "other", Some(NOW));
    StatusRecord::Adoption {
        key: "ended-other".into(),
        adoption: adoption("ended-other", "other"),
    }
    .apply(&mut state)
    .unwrap();
    langspan_core::restore_status(&mut view, &mut summary, &state, &["adoptions"]);
    assert_eq!(view.adoptions().keys().collect::<Vec<_>>(), ["ended-other"]);
    assert!(!summary.omitted.iter().any(|part| part == "adoptions"));
}

#[test]
fn a_cursor_this_coordinator_did_not_give_is_refused() {
    let state = base();
    for cursor in ["", "lease", "lease:x:key", "unknown:0:key"] {
        let Err(error) = status_records(&state, Some(cursor)) else {
            panic!("{cursor:?} was accepted");
        };
        assert_eq!(error.code, "invalid_cursor");
    }
}

/// Issue #888: on the dogfood store the live view alone was 64 KB of scan
/// failures, which nothing left out, so `status` could not answer.
#[test]
fn scan_failures_past_a_frame_are_left_out_and_restored_on_request() {
    let mut state = base();
    session(&mut state, "a", Some(NOW));
    for index in 0..300 {
        let record = serde_json::json!({
            "kind": "scan_failure",
            "key": format!("worktree-{index:03}"),
            "failure": {
                "workspace_id": format!("worktree-{index:03}"),
                "detail": "x".repeat(200),
                "at_ms": NOW,
                "generation": 2,
            },
        });
        serde_json::from_value::<StatusRecord>(record)
            .unwrap()
            .apply(&mut state)
            .unwrap();
    }
    let (mut view, mut summary) = status_view(&state, NOW);
    assert!(
        size(&view, &summary) > 48 * 1024,
        "the fixture must start too large"
    );
    shrink_status(&mut view, &mut summary, |state, summary| {
        size(state, summary) <= 48 * 1024
    });
    assert!(size(&view, &summary) <= 48 * 1024);
    assert!(summary.omitted.iter().any(|name| name == "scan_failures"));
    assert!(view.scan_failures().is_empty());

    langspan_core::restore_status(&mut view, &mut summary, &state, &["scan_failures"]);
    assert_eq!(view.scan_failures().len(), 300);
}

#[path = "support/status_projection.rs"]
mod status_projection;

proptest::proptest! {
    #[test]
    fn default_status_projects_open_admissions_and_counts_closed_ones(
        rows in proptest::collection::vec((0u8..8, 0usize..4), 0..65),
    ) {
        let dispositions = ["active", "completed", "expired", "invalidated"];
        let rows: Vec<_> = rows.iter().map(|&(owner, index)| (owner, dispositions[index])).collect();
        status_projection::check(&rows);
    }
}

#[test]
fn every_status_projection_through_three_admissions_and_two_owners() {
    let dispositions = ["active", "completed", "expired", "invalidated"];
    let mut checked = 0;
    for length in 0..=3 {
        for mut assignment in 0..8usize.pow(length) {
            let mut rows = Vec::new();
            for _ in 0..length {
                let choice = assignment % 8;
                rows.push(((choice / 4) as u8, dispositions[choice % 4]));
                assignment /= 8;
            }
            status_projection::check(&rows);
            checked += 1;
        }
    }
    assert_eq!(checked, 585);
}

#[path = "status/holding.rs"]
mod holding;
