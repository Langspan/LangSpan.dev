use langspan_core::{
    ClockAnchor, State as CoreState, StateSummary, TodayQuery, TodayWindow, state_summary,
};
use serde_json::json;

use super::{
    harness::{TEST_SIZES, render_text},
    model::{App, State},
};

fn status_row(text: &str) -> &str {
    text.lines()
        .find(|line| line.ends_with("? for shortcuts"))
        .expect("status line")
}

#[test]
fn fixture_summaries_reconcile_with_state_summary() {
    let app = App::default();
    let expected = [
        (
            "empty",
            StateSummary {
                usage_pct: Some(0),
                ..StateSummary::default()
            },
        ),
        (
            "single",
            StateSummary {
                active: 1,
                total: 1,
                shipped_today: 1,
                usage_pct: Some(8),
                ..StateSummary::default()
            },
        ),
        (
            "steady-swarm",
            StateSummary {
                active: 5,
                total: 5,
                settled: 3,
                snoozed: 1,
                collisions_avoided_today: 3,
                shipped_today: 14,
                usage_pct: Some(42),
                ..StateSummary::default()
            },
        ),
        (
            "bad-day",
            StateSummary {
                active: 5,
                waiting: 4,
                needs_human: 3,
                total: 12,
                collisions_avoided_today: 4,
                shipped_today: 5,
                broken_builds_today: 1,
                usage_pct: Some(91),
                ..StateSummary::default()
            },
        ),
        (
            "overflow-stress",
            StateSummary {
                active: 2,
                waiting: 1,
                needs_human: 3,
                total: 6,
                collisions_avoided_today: 1,
                shipped_today: 2,
                broken_builds_today: 1,
                usage_pct: Some(57),
                ..StateSummary::default()
            },
        ),
        (
            "first-run",
            StateSummary {
                usage_pct: Some(0),
                ..StateSummary::default()
            },
        ),
    ];
    assert_eq!(app.fixtures.len(), expected.len());
    assert_eq!(app.data().name, "steady-swarm");
    for (fixture, want) in app.fixtures.iter().zip(expected) {
        assert_eq!(fixture.name, want.0);
        let summary = fixture.summary();
        assert_eq!(summary, want.1, "fixture {}", fixture.name);
        assert_eq!(
            summary.active + summary.waiting + summary.needs_human,
            summary.total
        );
        assert_eq!(
            summary.total + summary.settled + summary.snoozed,
            fixture.workers.len() as u32
        );
        assert_eq!(
            fixture.tokens_per_min,
            fixture
                .workers
                .iter()
                .map(|worker| worker.tokens_per_min)
                .sum::<usize>()
        );
    }
}

#[test]
fn every_fixture_status_line_shows_the_agent_and_conflict_totals() {
    let mut app = App::default();
    for fixture in 0..app.fixtures.len() {
        app.fixture = fixture;
        for (width, height) in TEST_SIZES {
            let text = render_text(&app, width, height);
            let agents = match app.data().workers.len() {
                0 => "no agents yet".to_owned(),
                1 => "1 agent".to_owned(),
                n => format!("{n} agents"),
            };
            let conflicts = app.summary().collisions_avoided_today;
            let want = format!(
                "{agents} · {conflicts} conflict{} prevented",
                if conflicts == 1 { "" } else { "s" }
            );
            assert_eq!(
                status_row(&text)
                    .trim_start()
                    .strip_suffix("? for shortcuts")
                    .map(str::trim_end),
                Some(want.as_str()),
                "{width}x{height}\n{text}"
            );
        }
    }
}

#[test]
fn the_status_line_keeps_its_totals_across_check_results() {
    let quiet = App::workspace(Some(StateSummary::default()));
    let text = render_text(&quiet, 80, 24);
    assert!(
        status_row(&text).contains("no agents yet · 0 conflicts prevented"),
        "{text}"
    );
    assert!(!status_row(&text).contains("checks ✓"), "{text}");
    let passed = App {
        checks_passed: 2,
        ..App::workspace(Some(StateSummary::default()))
    };
    let text = render_text(&passed, 80, 24);
    assert!(
        status_row(&text).contains("no agents yet · 0 conflicts prevented"),
        "{text}"
    );
    let broken = App {
        checks_passed: 2,
        ..App::workspace(Some(StateSummary {
            broken_builds_today: 1,
            ..StateSummary::default()
        }))
    };
    let text = render_text(&broken, 80, 24);
    assert!(
        status_row(&text).contains("no agents yet · 0 conflicts prevented"),
        "{text}"
    );
    assert!(!status_row(&text).contains("checks ✓"), "{text}");
}

#[test]
fn settled_worker_without_shipment_stays_visible_and_counts_nothing() {
    let settled = super::fixtures::fixture(
        "settled-no-ship",
        0,
        0,
        0,
        vec![super::fixtures::worker(0, 4, State::Settled, 12, 0)],
    );
    let app = App {
        fixtures: vec![settled],
        fixture: 0,
        ..App::default()
    };
    let summary = app.summary();
    assert_eq!(summary.settled, 1);
    assert_eq!(summary.shipped_today, 0);
    assert_eq!(summary.total, 0);
    for (width, height) in TEST_SIZES {
        let text = render_text(&app, width, height);
        assert!(
            text.contains("✓ "),
            "the settled agent stays in the row:\n{text}"
        );
        assert!(
            status_row(&text).contains("done · 1 agent · 0 conflicts prevented"),
            "{width}x{height}:\n{text}"
        );
    }
}

#[test]
fn app_renders_canonical_state_summary_directly_from_core() {
    let mut state_value =
        serde_json::to_value(CoreState::default()).expect("serialize empty state");
    state_value["generation"] = json!(2);
    state_value["sessions"]["s1"] = json!({
        "session_id": "s1",
        "workspace_id": "w",
        "generation": 2
    });
    state_value["activity"]["s1"] = json!({
        "session_id": "s1",
        "generation": 2,
        "last_ms": 5000,
        "ended": true
    });
    let core_state: CoreState = serde_json::from_value(state_value).expect("deserialize state");
    let query = TodayQuery {
        workspace_id: None,
        events: &[],
        window: TodayWindow {
            from_ms: 0,
            to_ms: 10000,
        },
        now_ms: 5000,
        anchor: Some(ClockAnchor {
            generation: 2,
            clock_ms: 0,
            wall_ms: 0,
        }),
        earlier: false,
        retained_from_ms: None,
    };
    let core_summary = state_summary(&core_state, None, &query, &Default::default());
    assert_eq!(core_summary.settled, 1);
    assert_eq!(core_summary.shipped_today, 0);
    assert_eq!(core_summary.total, 0);

    let app = App {
        checks_passed: 3,
        ..App::default().with_summary(core_summary.clone())
    };
    assert_eq!(app.data().name, "steady-swarm");
    assert_eq!(app.summary(), core_summary);
    for (width, height) in TEST_SIZES {
        let text = render_text(&app, width, height);
        assert!(
            status_row(&text).contains("done · 1 agent · 0 conflicts prevented"),
            "expected the core summary at {width}x{height}:\n{text}"
        );
    }
}

#[test]
fn workspace_shows_a_pending_approval_and_an_unavailable_state() {
    let pending = StateSummary {
        needs_human: 1,
        total: 1,
        ..StateSummary::default()
    };
    let app = App::workspace(Some(pending));
    let text = render_text(&app, 80, 24);
    assert!(
        status_row(&text).contains("1 agent · 0 conflicts prevented"),
        "{text}"
    );
    assert!(!text.contains("all clear"), "{text}");
    assert!(!app.unavailable);
    let down = App::workspace(None);
    let text = render_text(&down, 80, 24);
    assert!(
        status_row(&text).contains("background service stopped · /doctor"),
        "{text}"
    );
    assert!(!text.contains("all clear"), "{text}");
}
