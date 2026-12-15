use std::collections::HashSet;

use crossterm::event::KeyCode;
use langspan_core::{
    ClockAnchor, State as CoreState, StateSummary, TodayQuery, TodayWindow, state_summary,
};
use ratatui::{style::Color, text::Line};
use serde_json::json;

use super::{
    harness::{TEST_SIZES, render_buffer, render_text},
    model::{App, LAYOUTS, Relation, State},
    motion::{Motion, Palette},
};

fn parse_header_counts(text: &str) -> (u32, u32, u32) {
    let headline = text.lines().nth(1).expect("headline row");
    let fields: Vec<&str> = headline.trim().split(" · ").collect();
    let needs_human = if fields[0] == "✓ All clear" {
        0
    } else {
        let words: Vec<&str> = fields[0].split_whitespace().collect();
        let count: u32 = words[1].parse().expect("parse needs_human count");
        assert!(count > 0, "never show ! 0 need you: {headline}");
        assert_eq!(
            words,
            [
                "!",
                &count.to_string(),
                if count == 1 { "needs" } else { "need" },
                "you",
            ],
            "unexpected header grammar: {headline}"
        );
        count
    };
    let active = fields[1]
        .strip_suffix(" working")
        .expect("working count")
        .parse::<u32>()
        .expect("parse working count");
    let waiting = fields[2]
        .split_once(" waiting")
        .expect("waiting count")
        .0
        .parse::<u32>()
        .expect("parse waiting count");
    (active, waiting, needs_human)
}

fn check_value_line(text: &str, summary: &StateSummary) {
    let row = text
        .lines()
        .nth(2)
        .expect("value row")
        .strip_prefix(" Today: ")
        .expect("Today prefix");
    let fields: Vec<&str> = row.split(" · ").collect();
    assert_eq!(fields.len(), 3, "expected 3 value fields: {row}");
    let values: Vec<u32> = fields
        .iter()
        .map(|field| {
            field
                .split_once(' ')
                .expect("number prefix")
                .0
                .parse::<u32>()
                .expect("parse value count")
        })
        .collect();
    assert_eq!(
        values,
        [
            summary.shipped_today,
            summary.collisions_avoided_today,
            summary.broken_builds_today,
        ]
    );
    assert!(fields[0].ends_with(" shipped"), "{row}");
    assert!(
        fields[1].ends_with(if summary.collisions_avoided_today == 1 {
            " conflict prevented"
        } else {
            " conflicts prevented"
        }),
        "{row}"
    );
    assert!(
        fields[2].ends_with(if summary.broken_builds_today == 1 {
            " broken build"
        } else {
            " broken builds"
        }),
        "{row}"
    );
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
fn test_backend_renders_all_fixtures_at_three_sizes() {
    assert_eq!(LAYOUTS, ["Progress", "Map"]);
    let mut app = App::default();
    for fixture_index in 0..app.fixtures.len() {
        app.fixture = fixture_index;
        let summary = app.summary();
        assert_eq!(
            summary.active + summary.waiting + summary.needs_human,
            summary.total
        );
        let conflicts = app.data().conflicts();
        let expected_tabs = if conflicts == 0 {
            "1 Progress  2 Map".to_string()
        } else {
            format!("1 Progress  2 Map ·{conflicts}")
        };
        for layout in 0..LAYOUTS.len() {
            app.layout = layout;
            for (width, height) in TEST_SIZES {
                let colored = render_buffer(&app, width, height);
                assert_eq!(colored, render_buffer(&app, width, height));
                let text = render_text(&app, width, height);
                for line in text.lines() {
                    assert!(
                        Line::from(line).width() <= usize::from(width),
                        "line overflow at {width}x{height}: {line}"
                    );
                }
                let tabs = text.lines().next().expect("tab row");
                assert!(tabs.ends_with(&expected_tabs), "tabs row: {tabs}");
                assert!(!text.contains("0 need you") && !text.contains("0 needs you"));
                let (active, waiting, needs_human) = parse_header_counts(&text);
                assert_eq!(
                    (active, waiting, needs_human, active + waiting + needs_human),
                    (
                        summary.active,
                        summary.waiting,
                        summary.needs_human,
                        summary.total,
                    )
                );
                check_value_line(&text, &summary);
                let mut mono_app = app.clone();
                mono_app.palette = Palette::no_color();
                let mono = render_buffer(&mono_app, width, height);
                assert_eq!(text, render_text(&mono_app, width, height));
                assert!(
                    mono.content
                        .iter()
                        .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset),
                    "NO_COLOR frame contained color on {} at {width}x{height}",
                    app.data().name
                );
            }
        }
    }
}

#[test]
fn ticks_are_deterministic_frozen_by_env_and_unaffected_by_navigation() {
    let mut app = App {
        motion: Motion::live(),
        ..App::default()
    };
    for key in [
        KeyCode::Down,
        KeyCode::Char('j'),
        KeyCode::Up,
        KeyCode::Char('k'),
        KeyCode::Char('2'),
        KeyCode::Char('1'),
        KeyCode::Char('s'),
        KeyCode::Enter,
        KeyCode::Esc,
        KeyCode::Char('?'),
        KeyCode::Esc,
        KeyCode::Char('b'),
        KeyCode::Esc,
    ] {
        app.handle_key(key);
    }
    assert_eq!(app.motion.tick, 0);
    app.on_tick();
    assert_eq!(app.motion.tick, 1);
    let at_one = render_buffer(&app, 80, 24);
    assert_eq!(at_one, render_buffer(&app, 80, 24));
    app.on_tick();
    assert_eq!(app.motion.tick, 2);
    assert_ne!(at_one, render_buffer(&app, 80, 24));

    let mut frozen = App::with_env(Some("1"), None);
    assert!(!frozen.motion.animate);
    assert!(frozen.palette.color);
    let before = render_buffer(&frozen, 80, 24);
    frozen.on_tick();
    assert_eq!(frozen.motion.tick, 0);
    assert_eq!(before, render_buffer(&frozen, 80, 24));

    let mut no_color = App::with_env(None, Some("1"));
    assert!(!no_color.palette.color);
    assert!(!no_color.motion.animate);
    let mono_before = render_buffer(&no_color, 80, 24);
    assert!(
        mono_before
            .content
            .iter()
            .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset)
    );
    no_color.on_tick();
    assert_eq!(mono_before, render_buffer(&no_color, 80, 24));

    let empty_env = App::with_env(None, Some(""));
    assert!(empty_env.palette.color);
    assert!(empty_env.motion.animate);

    let mut pulse = Motion::live();
    pulse.mark_changed(0);
    assert!(pulse.is_recent(0));
    for _ in 0..6 {
        pulse.on_tick();
    }
    assert!(!pulse.is_recent(0));
    let mut still = Motion::frozen();
    still.mark_changed(0);
    assert!(!still.is_recent(0));
}

#[test]
fn map_order_and_single_exclusive_owner_invariant() {
    let app = App::default();
    for fixture in &app.fixtures {
        let mut owners = HashSet::new();
        for worker in &fixture.workers {
            if let Some(wait) = worker.wait {
                let owner = &fixture.workers[wait.owner];
                assert_eq!(worker.state, State::Waiting);
                assert!(owner.wait.is_none() && !owner.state.hidden());
                match wait.relation {
                    Relation::SameFile => assert_eq!(owner.file, worker.file),
                    Relation::Uses(symbol) => assert_eq!(owner.symbol, Some(symbol)),
                }
            } else if !worker.state.hidden() {
                assert!(
                    owners.insert(worker.file),
                    "duplicate exclusive owner for {} in {}",
                    worker.file,
                    fixture.name
                );
            }
        }
    }
    assert_eq!(
        app.fixtures[3].map_order(),
        [0, 2, 1, 4, 11, 9, 3, 5, 6, 7, 8, 10]
    );
}

#[test]
fn navigation_keys_respect_two_tabs_visibility_and_bounds() {
    let mut app = App::default();
    assert_eq!(app.visible().len(), 5);
    app.handle_key(KeyCode::Char('s'));
    assert_eq!(app.visible().len(), 9);
    app.handle_key(KeyCode::Char('3'));
    assert_eq!(app.layout, 0);
    app.handle_key(KeyCode::Down);
    app.handle_key(KeyCode::Char('j'));
    assert_eq!(app.selection, 2);
    app.handle_key(KeyCode::Up);
    app.handle_key(KeyCode::Char('k'));
    assert_eq!(app.selection, 0);
    app.handle_key(KeyCode::Enter);
    assert!(app.expanded);
    app.handle_key(KeyCode::PageDown);
    assert_eq!(app.detail_scroll, 1);
    app.handle_key(KeyCode::PageUp);
    assert_eq!(app.detail_scroll, 0);
    app.handle_key(KeyCode::Esc);
    assert!(!app.expanded);
    app.handle_key(KeyCode::Char('f'));
    assert_eq!(app.data().name, "bad-day");
    app.handle_key(KeyCode::Char('1'));
    assert_eq!(app.visible(), [1, 2, 9, 0, 3, 10, 6, 8, 5, 7, 4, 11]);
    app.handle_key(KeyCode::Char('4'));
    assert_eq!(app.layout, 0);
    app.handle_key(KeyCode::Char('2'));
    assert_eq!(app.layout, 1);
    assert_eq!(app.visible(), [0, 2, 1, 4, 11, 9, 3, 5, 6, 7, 8, 10]);
    for expected in [
        "overflow-stress",
        "first-run",
        "empty",
        "single",
        "steady-swarm",
    ] {
        app.handle_key(KeyCode::Char('f'));
        assert_eq!(app.data().name, expected);
    }
    assert!(app.handle_key(KeyCode::Char('q')));
}

#[test]
fn settled_worker_without_shipment_renders_zero_shipped() {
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
            text.contains("Today: 0 shipped"),
            "expected 0 shipped at {width}x{height}:\n{text}"
        );
        check_value_line(&text, &summary);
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

    let mut app = App::default().with_summary(core_summary.clone());
    assert_eq!(app.data().name, "steady-swarm");
    assert_eq!(app.summary(), core_summary);
    for (width, height) in TEST_SIZES {
        let text = render_text(&app, width, height);
        assert!(
            text.contains("✓ All clear · 0 working · 0 waiting"),
            "expected core headline at {width}x{height}:\n{text}"
        );
        assert!(
            text.contains("Today: 0 shipped · 0 conflicts prevented · 0 broken builds"),
            "expected core value line at {width}x{height}:\n{text}"
        );
        check_value_line(&text, &core_summary);
    }

    app.handle_key(KeyCode::Char('f'));
    assert_eq!(app.data().name, "bad-day");
    assert_eq!(app.summary(), app.data().summary);
}

#[test]
fn long_rows_survive_at_80_columns_without_truncation() {
    let mut app = App::default();
    let mut checked_overflow_file = false;
    for fixture_index in 0..app.fixtures.len() {
        app.fixture = fixture_index;
        for layout in 0..LAYOUTS.len() {
            app.layout = layout;
            let text = render_text(&app, 80, 24);
            let lines: Vec<&str> = text.lines().collect();
            assert!(
                lines[1].ends_with(" waiting"),
                "headline truncated at 80x24: {}",
                lines[1]
            );
            assert!(
                lines[2].ends_with(" broken build") || lines[2].ends_with(" broken builds"),
                "value row truncated at 80x24: {}",
                lines[2]
            );
            let data = app.data();
            for (row, worker_id) in app.visible().into_iter().enumerate() {
                let y = 4 + row;
                if y >= 24 {
                    break;
                }
                let worker = &data.workers[worker_id];
                let line = lines[y];
                assert!(
                    line.contains(worker.name) && line.ends_with(worker.file),
                    "worker row truncated on {} at 80x24: expected tail {}, got {line}",
                    data.name,
                    worker.file
                );
                if data.name == "overflow-stress" && worker.file.ends_with("worker_changes.rs") {
                    checked_overflow_file = true;
                }
            }
        }
    }
    assert!(checked_overflow_file);
}

#[test]
fn workspace_shows_a_pending_approval_and_an_unavailable_state() {
    let pending = StateSummary {
        needs_human: 1,
        total: 1,
        ..StateSummary::default()
    };
    let app = App::workspace(Some(pending.clone()));
    let text = render_text(&app, 80, 24);
    assert!(text.contains("! 1 needs you"), "{text}");
    assert!(!text.contains("All clear"), "{text}");
    let mut kept = App::workspace(Some(pending));
    kept.handle_key(KeyCode::Char('f'));
    assert!(
        kept.summary
            .as_ref()
            .is_some_and(|summary| summary.needs_human == 1)
    );
    assert!(!kept.unavailable);
    let down = App::workspace(None);
    let text = render_text(&down, 80, 24);
    assert!(text.contains("Workspace state is unavailable"), "{text}");
    assert!(!text.contains("All clear"), "{text}");
}
