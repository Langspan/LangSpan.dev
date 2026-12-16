use crossterm::event::KeyCode;
use langspan_core::{Outcome, SemanticEdge, SemanticStatus};
use ratatui::{Terminal, backend::TestBackend};

use super::semantic_conflict;
use crate::tui::{
    App, State, fixtures,
    model::{Relation, Wait},
    shell::render,
};

const SIZES: [(u16, u16); 3] = [(80, 24), (120, 36), (160, 48)];
const SESSIONS: [&str; 4] = ["claude-code.a1", "codex.b2", "grok.c3", "antigravity.d4"];
const EDGE: &str = "uses UnixMs ──✗ [◐ Codex] cli/status.rs (paused · waiting)";
const BANNER: &str = "Breaking change prevented: Codex paused on cli/status.rs while Claude Code updates UnixMs in core";
const LIVE_EDGE: &str = "uses UnixMs ──✗ [◐ b2] cli/status.rs (paused · waiting)";
const LIVE_BANNER: &str =
    "Breaking change prevented: b2 paused on cli/status.rs while a1 updates UnixMs in core";

fn screen(app: &App, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(|frame| render(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_owned()
        })
        .collect()
}

fn banner(rows: &[String]) -> String {
    rows.iter()
        .filter_map(|row| row.trim_start().strip_prefix('▌'))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

fn swarm() -> App {
    swarm_with(|_| {})
}

fn swarm_with(edit: impl FnOnce(&mut Vec<crate::tui::model::Worker>)) -> App {
    let mut workers: Vec<_> = ["Claude Code", "Codex", "Grok Build", "Antigravity"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| {
            let mut worker = fixtures::worker(id, id % 3, State::Moving, 0, 1200 + id * 250);
            worker.name = name;
            worker.session = SESSIONS[id].into();
            worker
        })
        .collect();
    edit(&mut workers);
    App {
        fixtures: vec![fixtures::fixture("live", 18, 0, 0, workers)],
        fixture: 0,
        ..App::default()
    }
}

fn refusal(holder_scope: &str, requested_scope: &str, symbol: &str) -> Outcome {
    Outcome::SemanticConflict {
        semantic_status: Some(SemanticStatus::Warm),
        holder_session_id: "claude-code.a1".into(),
        symbol: symbol.into(),
        edge: SemanticEdge {
            relation: "uses".into(),
            symbol: symbol.into(),
            hops: 1,
        },
        requested_scope: requested_scope.into(),
        holder_scope: holder_scope.into(),
        retry_after_ms: 950,
        summary: String::new(),
    }
}

#[test]
fn live_semantic_conflict_draws_the_map_edge_banner_and_drawer_at_three_sizes() {
    let mut app = swarm();
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let summary = app.summary();
    assert_eq!((summary.active, summary.waiting, summary.total), (3, 1, 4));
    assert_eq!(summary.collisions_avoided_today, 1);
    app.layout = 1;
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        let text = rows.join("\n");
        assert!(rows[0].ends_with("2 Map ·1"), "{}", rows[0]);
        assert!(
            rows[1].contains("3 working · 1 waiting"),
            "{width}x{height} {}",
            rows[1]
        );
        assert!(text.contains(EDGE), "{width}x{height}\n{text}");
        assert!(text.contains("[● Claude Code] core/clock.rs"), "{text}");
        assert_eq!(banner(&rows), BANNER, "{width}x{height}\n{text}");
        let mut open = app.clone();
        open.selection = open
            .visible()
            .iter()
            .position(|&id| id == 1)
            .expect("codex");
        open.handle_key(KeyCode::Enter);
        let drawer = screen(&open, width, height).join("\n");
        for field in [
            "╭ uses UnixMs",
            "Codex uses UnixMs, which Claude Code",
            "with         Claude Code",
            "symbol       UnixMs",
        ] {
            assert!(drawer.contains(field), "{width}x{height} {field}\n{drawer}");
        }
        for gone in ["hops", "retry_after_ms", "SEMANTIC_CONFLICT", "-32005"] {
            assert!(!drawer.contains(gone), "{width}x{height} {gone}\n{drawer}");
        }
        open.handle_key(KeyCode::PageDown);
        open.handle_key(KeyCode::PageDown);
        let scrolled = screen(&open, width, height).join("\n");
        assert!(scrolled.contains("UnixMs"), "{width}x{height}\n{scrolled}");
    }
    app.layout = 0;
    assert_eq!(banner(&screen(&app, 120, 36)), BANNER);
}

#[test]
fn unresolvable_semantic_conflict_leaves_the_map_unchanged() {
    for outcome in [
        refusal("core/other.rs", "cli/status.rs", "UnixMs"),
        refusal("core/clock.rs", "cli/missing.rs", "UnixMs"),
        refusal("core/clock.rs", "cli/status.rs", "Clock"),
        refusal("core/clock.rs", "core/clock.rs", "UnixMs"),
        Outcome::Holders {
            holders: Vec::new(),
        },
    ] {
        let mut app = swarm();
        let before = app.data().clone();
        assert!(
            !semantic_conflict(&mut app, SESSIONS[1], &outcome),
            "{outcome:?}"
        );
        assert_eq!(app.data(), &before);
        app.layout = 1;
        let rows = screen(&app, 80, 24);
        assert_eq!(banner(&rows), "", "{}", rows.join("\n"));
        assert!(!rows.join("\n").contains("──✗"));
    }
}

#[test]
fn semantic_conflict_resolves_both_endpoints_by_session() {
    let mut app = swarm();
    app.fixtures[0].workers[2].file = "cli/status.rs";
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[2],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let workers = &app.data().workers;
    assert_eq!(workers[1].wait, None);
    assert_eq!(workers[1].state, State::Moving);
    assert_eq!(workers[2].state, State::Waiting);
    assert!(
        app.data()
            .notice
            .as_deref()
            .is_some_and(|text| text.starts_with("Breaking change prevented: Grok Build paused")),
        "{:?}",
        app.data().notice
    );
    for (requester, holder) in [(SESSIONS[3], SESSIONS[0]), (SESSIONS[1], "claude-code.z9")] {
        let mut app = swarm();
        let mut outcome = refusal("core/clock.rs", "cli/status.rs", "UnixMs");
        if let Outcome::SemanticConflict {
            holder_session_id, ..
        } = &mut outcome
        {
            *holder_session_id = holder.into();
        }
        let before = app.data().clone();
        assert!(
            !semantic_conflict(&mut app, requester, &outcome),
            "{requester} {holder}"
        );
        assert_eq!(app.data(), &before);
    }
}

#[test]
fn live_refresh_draws_a_daemon_semantic_refusal_and_clears_it_on_release() {
    use langspan_core::{AgentRow, AgentState, Dashboard, EditRow, StateSummary, WorkspaceRow};
    let wire = include_bytes!("../../../fixtures/dashboard-outcome-v10.json");
    let Outcome::Dashboard { dashboard } =
        serde_json::from_slice::<crate::protocol::Response>(wire)
            .expect("dashboard fixture")
            .outcome
    else {
        panic!("dashboard fixture");
    };
    let mut dash = Dashboard {
        swarms: Vec::new(),
        push_turns: Vec::new(),
        checks: Vec::new(),
        interface_changes: Vec::new(),
        collisions: Default::default(),
        ..dashboard
    };
    dash.workspaces = vec![WorkspaceRow {
        workspace_id: "w1".into(),
        group: None,
        root: "/tmp/repo".into(),
        branch_ref: Some("main".into()),
        sessions: 2,
        scan_failure: None,
        publishing: None,
        teammates: 0,
        coverage: None,
    }];
    dash.agents = [
        ("claude-code", AgentState::Editing),
        ("codex", AgentState::Active),
    ]
    .into_iter()
    .zip(SESSIONS)
    .map(|((host, state), sid)| AgentRow {
        id: None,
        group: None,
        local: true,
        machine: None,
        host: host.into(),
        session: sid.rsplit('.').next().unwrap_or(sid).into(),
        session_id: Some(sid.into()),
        workspace_id: "w1".into(),
        branch_ref: Some("main".into()),
        task: None,
        intent: None,
        editing: Vec::new(),
        recent: Vec::new(),
        more_files: 0,
        state,
        liveness: None,
        active_age_ms: Some(60_000),
        heard_age_ms: None,
        adopted_by: None,
        adopted: Vec::new(),
    })
    .collect();
    dash.editing = vec![EditRow {
        workspace_id: "w1".into(),
        path: "core/clock.rs".into(),
        session_id: SESSIONS[0].into(),
        expires_in_ms: 30_000,
        base_unknown: false,
    }];
    dash.denials = serde_json::from_value(serde_json::json!({
        "conflicts": [],
        "semantic_conflicts": [{
            "session_id": SESSIONS[1], "paths": ["cli/status.rs"], "more_paths": 0,
            "holders": [SESSIONS[0]], "age_ms": null,
            "semantic": {
                "symbol": "UnixMs", "holderScope": "core/clock.rs", "retry_after_ms": 950,
                "requestedScope": "cli/status.rs",
                "edge": {"relation": "uses", "symbol": "UnixMs", "hops": 1}
            }
        }],
        "more_conflicts": false, "stale_refusals": [], "more_stale_refusals": false, "window": 5000
    }))
    .expect("denials");
    let refresh = |dash: &langspan_core::Dashboard, waiting: u32| {
        let daemon = StateSummary {
            active: 2 - waiting,
            waiting,
            total: 2,
            ..StateSummary::default()
        };
        Some(super::snapshot("/tmp/repo", daemon, dash))
    };
    let mut app = App::workspace_live(refresh(&dash, 1));
    app.layout = 1;
    assert_eq!(app.summary().collisions_avoided_today, 0);
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        let text = rows.join("\n");
        assert!(rows[1].contains("1 working · 1 waiting"), "{}", rows[1]);
        assert!(text.contains(LIVE_EDGE), "{width}x{height}\n{text}");
        assert!(text.contains("[● a1] core/clock.rs"), "{text}");
        assert_eq!(banner(&rows), LIVE_BANNER, "{width}x{height}\n{text}");
        let mut open = app.clone();
        open.selection = open
            .visible()
            .iter()
            .position(|&id| id == 1)
            .expect("codex");
        open.handle_key(KeyCode::Enter);
        let drawer = screen(&open, width, height).join("\n");
        for field in ["b2 uses UnixMs, which a1", "UnixMs"] {
            assert!(drawer.contains(field), "{width}x{height} {field}\n{drawer}");
        }
        for gone in ["hops", "retry_after_ms", "SEMANTIC_CONFLICT", "-32005"] {
            assert!(!drawer.contains(gone), "{width}x{height} {gone}\n{drawer}");
        }
        open.handle_key(KeyCode::PageDown);
        open.handle_key(KeyCode::PageDown);
        let scrolled = screen(&open, width, height).join("\n");
        assert!(
            scrolled.contains("symbol") && scrolled.contains("UnixMs"),
            "{scrolled}"
        );
    }
    dash.editing.clear();
    app.set_live(refresh(&dash, 0));
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        let text = rows.join("\n");
        assert!(!text.contains("──✗"), "{width}x{height}\n{text}");
        assert_eq!(banner(&rows), "", "{width}x{height}\n{text}");
        assert!(rows[1].contains("2 working · 0 waiting"), "{}", rows[1]);
    }
}

fn occupied(editing: &[(&str, &str)], semantic: serde_json::Value) -> langspan_core::Dashboard {
    let wire = include_bytes!("../../../fixtures/dashboard-outcome-v10.json");
    let Outcome::Dashboard { dashboard } =
        serde_json::from_slice::<crate::protocol::Response>(wire)
            .expect("dashboard fixture")
            .outcome
    else {
        panic!("dashboard fixture");
    };
    let mut wire = serde_json::to_value(dashboard).expect("dashboard");
    let agent = |(host, sid): (&str, &str)| {
        serde_json::json!({
            "id": null, "group": null, "local": true, "machine": null, "host": host,
            "session": sid.rsplit('.').next(), "session_id": sid, "workspace_id": "w1",
            "branch_ref": "main", "task": null, "intent": null, "editing": [], "recent": [],
            "more_files": 0, "state": if host == "claude-code" { "editing" } else { "active" },
            "liveness": null, "active_age_ms": 60_000, "heard_age_ms": null,
            "adopted_by": null, "adopted": []
        })
    };
    for key in ["swarms", "push_turns", "checks", "interface_changes"] {
        wire[key] = serde_json::json!([]);
    }
    wire["collisions"] = serde_json::to_value(langspan_core::CollisionList::default()).unwrap();
    wire["workspaces"] = serde_json::json!([{
        "workspace_id": "w1", "group": null, "root": "/tmp/repo", "branch_ref": "main",
        "sessions": 3, "scan_failure": null, "publishing": null, "teammates": 0, "coverage": null
    }]);
    wire["agents"] = ["claude-code", "codex", "grok"]
        .into_iter()
        .zip(SESSIONS)
        .map(agent)
        .collect();
    wire["editing"] = editing
        .iter()
        .map(|(sid, path)| {
            serde_json::json!({"workspace_id": "w1", "path": path, "session_id": sid,
                "expires_in_ms": 30_000, "base_unknown": false})
        })
        .collect();
    wire["denials"] = serde_json::json!({
        "conflicts": [], "semantic_conflicts": semantic, "more_conflicts": false,
        "stale_refusals": [], "more_stale_refusals": false, "window": 5000
    });
    serde_json::from_value(wire).expect("occupied dashboard")
}

fn refused(
    requester: &str,
    paths: &[&str],
    requested: &str,
    symbol: &str,
    holder: &str,
) -> serde_json::Value {
    serde_json::json!({
        "session_id": requester, "paths": paths, "more_paths": 0, "holders": [SESSIONS[0]],
        "age_ms": null,
        "semantic": {
            "symbol": symbol, "holderScope": holder, "requestedScope": requested,
            "retry_after_ms": 950, "edge": {"relation": "uses", "symbol": symbol, "hops": 1}
        }
    })
}

fn refreshed(
    dash: &langspan_core::Dashboard,
    daily: u32,
    waiting: u32,
) -> Option<(langspan_core::StateSummary, Vec<crate::tui::Worker>)> {
    let daemon = langspan_core::StateSummary {
        active: 3 - waiting,
        waiting,
        total: 3,
        collisions_avoided_today: daily,
        ..langspan_core::StateSummary::default()
    };
    Some(super::snapshot("/tmp/repo", daemon, dash))
}

#[test]
fn live_refusal_names_the_requested_path_not_the_first_one() {
    let dash = occupied(
        &[(SESSIONS[0], "core/clock.rs")],
        serde_json::json!([refused(
            SESSIONS[1],
            &["cli/args.rs", "cli/status.rs"],
            "cli/status.rs",
            "UnixMs",
            "core/clock.rs"
        )]),
    );
    let mut app = App::workspace_live(refreshed(&dash, 0, 1));
    app.layout = 1;
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        let text = rows.join("\n");
        assert!(text.contains(LIVE_EDGE), "{width}x{height}\n{text}");
        assert_eq!(banner(&rows), LIVE_BANNER, "{width}x{height}\n{text}");
    }
}

#[test]
fn one_holder_blocking_two_modules_keeps_both_live_edges() {
    let dash = occupied(
        &[
            (SESSIONS[0], "core/clock.rs"),
            (SESSIONS[0], "core/time.rs"),
        ],
        serde_json::json!([
            refused(
                SESSIONS[2],
                &["cli/print.rs"],
                "cli/print.rs",
                "Instant",
                "core/time.rs"
            ),
            refused(
                SESSIONS[1],
                &["cli/status.rs"],
                "cli/status.rs",
                "UnixMs",
                "core/clock.rs"
            ),
        ]),
    );
    let mut app = App::workspace_live(refreshed(&dash, 0, 2));
    let workers = &app.data().workers;
    assert_eq!(workers[1].wait.map(|w| w.owner), Some(0));
    assert_eq!(workers[2].wait.map(|w| w.owner), Some(0));
    assert_eq!(workers[1].wait_label().as_deref(), Some("uses UnixMs"));
    assert_eq!(workers[2].wait_label().as_deref(), Some("uses Instant"));
    app.layout = 1;
    let rows = screen(&app, 160, 48);
    let text = rows.join("\n");
    assert!(rows[1].contains("1 working · 2 waiting"), "{}", rows[1]);
    assert!(text.contains(LIVE_EDGE), "{text}");
    assert!(
        text.contains("uses Instant ──✗ [◐ c3] cli/print.rs (paused · waiting)"),
        "{text}"
    );
}

#[test]
fn daily_total_stays_canonical_and_the_drawer_clears_after_release() {
    let held = occupied(
        &[(SESSIONS[0], "core/clock.rs")],
        serde_json::json!([refused(
            SESSIONS[1],
            &["cli/status.rs"],
            "cli/status.rs",
            "UnixMs",
            "core/clock.rs"
        )]),
    );
    let released = occupied(&[(SESSIONS[0], "core/clock.rs")], serde_json::json!([]));
    let mut app = App::workspace_live(refreshed(&held, 4, 1));
    assert_eq!(app.summary().collisions_avoided_today, 4);
    let progress = screen(&app, 120, 36).join("\n");
    assert!(progress.contains("4 conflicts prevented"), "{progress}");
    app.layout = 1;
    let map = screen(&app, 120, 36).join("\n");
    assert!(map.contains(LIVE_EDGE), "{map}");
    assert!(map.contains("4 conflicts prevented"), "{map}");
    app.layout = 0;
    app.set_live(refreshed(&released, 4, 0));
    assert_eq!(app.summary().collisions_avoided_today, 4);
    for (width, height) in SIZES {
        let mut open = app.clone();
        open.layout = 1;
        let rows = screen(&open, width, height);
        assert_eq!(banner(&rows), "", "{width}x{height}\n{}", rows.join("\n"));
        open.selection = open
            .visible()
            .iter()
            .position(|&id| id == 1)
            .expect("codex");
        open.handle_key(KeyCode::Enter);
        let drawer = screen(&open, width, height).join("\n");
        assert!(drawer.contains("b2"), "{width}x{height}\n{drawer}");
        for gone in ["SEMANTIC_CONFLICT", "retry_after_ms", "uses UnixMs", "──✗"] {
            assert!(!drawer.contains(gone), "{width}x{height} {gone}\n{drawer}");
        }
    }
}

#[test]
fn semantic_conflict_keeps_the_header_rate_equal_to_the_worker_sum() {
    let mut app = swarm();
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let data = app.data();
    let sum: usize = data.workers.iter().map(|w| w.tokens_per_min).sum();
    assert_eq!((data.tokens_per_min, sum), (4850, 4850));
    app.layout = 1;
    for (width, height) in SIZES {
        let rows = screen(&app, width, height);
        assert!(rows[1].contains("4.8k"), "{width}x{height} {}", rows[1]);
        assert!(!rows[1].contains("6.3k"), "{width}x{height} {}", rows[1]);
    }
}

#[test]
fn semantic_conflict_never_hides_a_worker_already_waiting_on_the_requester() {
    let mut app = swarm_with(|workers| {
        let grok = &mut workers[2];
        grok.file = "cli/status.rs";
        grok.state = State::Waiting;
        grok.tokens_per_min = 0;
        grok.wait = Some(Wait {
            owner: 1,
            relation: Relation::SameFile,
        });
    });
    let before = app.data().clone();
    assert!(!semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs"),
    ));
    let data = app.data();
    let order = data.map_order();
    for (id, worker) in data.workers.iter().enumerate() {
        assert!(
            order.contains(&id),
            "{} missing from {order:?}",
            worker.name
        );
    }
    assert_eq!(data, &before);
    app.layout = 1;
    let rows = screen(&app, 80, 24);
    let text = rows.join("\n");
    assert!(text.contains("same file ──✗ [◐ Grok Build]"), "{text}");
    assert!(!text.contains("──✗ [◐ Codex]"), "{text}");
    assert_eq!(banner(&rows), "", "{text}");
    let mut open = app.clone();
    open.selection = open
        .visible()
        .iter()
        .position(|&id| id == 2)
        .expect("grok selectable");
    open.handle_key(KeyCode::Enter);
    let drawer = screen(&open, 80, 24).join("\n");
    assert!(
        drawer.contains("Grok Build is waiting for Codex"),
        "{drawer}"
    );
    assert!(drawer.contains("with         Codex"), "{drawer}");
}

#[test]
fn semantic_conflict_keeps_a_pending_approval_in_needs_you() {
    let mut app = swarm();
    app.fixtures[0].workers[1].state = State::Hold;
    app.fixtures[0].summary.active -= 1;
    app.fixtures[0].summary.needs_human += 1;
    assert!(semantic_conflict(
        &mut app,
        SESSIONS[1],
        &refusal("core/clock.rs", "cli/status.rs", "UnixMs")
    ));
    let summary = app.summary();
    assert_eq!(
        (summary.active, summary.waiting, summary.needs_human),
        (3, 0, 1)
    );
    assert_eq!(app.data().workers[1].state, State::Hold);
    assert!(app.data().workers[1].wait.is_some());
    app.layout = 1;
    let rows = screen(&app, 80, 24);
    assert!(!rows[1].contains("All clear"), "{}", rows[1]);
    assert!(
        rows.join("\n").contains("uses UnixMs ──✗"),
        "{}",
        rows.join("\n")
    );
}
