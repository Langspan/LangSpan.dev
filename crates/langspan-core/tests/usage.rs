//! `record_usage` and the totals `langspan usage` shows (issue #92): pure,
//! with the daemon's clock and the wall clock injected.
use langspan_core::{
    ClockAnchor, Command, Event, Outcome, RecordedEvent, State, TokenCounts, USAGE_ROWS,
    UsageQuery, UsageTotals, decide, usage_totals,
};

/// 2027-03-12T00:00:00Z.
const WALL_ZERO: u64 = 1_804_809_600_000;
const HOUR: u64 = 3_600_000;

fn tokens(input: u64, output: u64) -> TokenCounts {
    TokenCounts {
        input,
        output,
        cache_write: 10 * input,
        cache_read: 100 * input,
    }
}

fn recorded(seq: u64, event: Event) -> RecordedEvent {
    RecordedEvent { seq, event }
}

/// A turn of `session` in workspace `app` with model `m`.
fn turn(seq: u64, session: &str, at_ms: u64, generation: u64, n: TokenCounts) -> RecordedEvent {
    turn_of(seq, session, ("app", "m"), (at_ms, generation), n)
}

fn turn_of(
    seq: u64,
    session: &str,
    (workspace, model): (&str, &str),
    (at_ms, generation): (u64, u64),
    counts: TokenCounts,
) -> RecordedEvent {
    recorded(
        seq,
        Event::UsageRecorded {
            session_id: session.into(),
            workspace_id: workspace.into(),
            model: Some(model.into()),
            tokens: counts,
            at_ms,
            generation,
        },
    )
}

fn anchored(seq: u64, generation: u64) -> RecordedEvent {
    recorded(
        seq,
        Event::ClockAnchored {
            anchor: ClockAnchor {
                generation,
                clock_ms: 0,
                wall_ms: WALL_ZERO,
            },
        },
    )
}

fn totals(
    events: &[RecordedEvent],
    workspace_id: Option<&str>,
    from_ms: Option<u64>,
) -> UsageTotals {
    usage_totals(&UsageQuery {
        workspace_id,
        from_ms,
        events,
        anchor: None,
        older_unread: false,
    })
}

#[test]
fn turns_sum_per_session_and_model_in_session_order() {
    let (opus, haiku) = (("app", "claude-opus-5-5"), ("app", "claude-haiku-5-5"));
    let events = [
        anchored(1, 1),
        turn_of(2, "codex.b", ("app", "gpt-6"), (HOUR, 1), tokens(1, 2)),
        turn_of(3, "claude-code.a", opus, (HOUR, 1), tokens(3, 4)),
        turn_of(4, "claude-code.a", opus, (2 * HOUR, 1), tokens(5, 6)),
        turn_of(5, "claude-code.a", haiku, (2 * HOUR, 1), tokens(7, 8)),
    ];
    let usage = totals(&events, None, None);
    let rows: Vec<_> = usage
        .rows
        .iter()
        .map(|row| {
            let (id, host, model) = (&row.session_id, &row.host, row.model.as_deref());
            (id.as_str(), host.as_str(), model, row.tokens, row.turns)
        })
        .collect();
    let a = ("claude-code.a", "claude-code");
    assert_eq!(
        rows,
        [
            (a.0, a.1, Some(haiku.1), tokens(7, 8), 1),
            (a.0, a.1, Some(opus.1), tokens(8, 10), 2),
            ("codex.b", "codex", Some("gpt-6"), tokens(1, 2), 1),
        ]
    );
    assert_eq!((usage.turns, usage.tokens), (4, tokens(16, 20)));
    assert_eq!((usage.omitted_rows, usage.undated_turns), (0, 0));
}

#[test]
fn a_workspace_and_a_start_leave_out_other_turns() {
    let events = [
        anchored(1, 1),
        turn(2, "claude-code.a", HOUR, 1, tokens(1, 1)),
        turn(3, "claude-code.a", 3 * HOUR, 1, tokens(2, 2)),
        turn_of(4, "claude-code.b", ("other", "m"), (HOUR, 1), tokens(4, 4)),
    ];
    assert_eq!(totals(&events, Some("app"), None).tokens, tokens(3, 3));
    let since = totals(&events, None, Some(WALL_ZERO + 2 * HOUR));
    assert_eq!((since.turns, since.tokens), (1, tokens(2, 2)));
    // The start is inclusive.
    assert_eq!(totals(&events, None, Some(WALL_ZERO + HOUR)).turns, 3);
}

#[test]
fn a_turn_of_an_unanchored_generation_is_counted_only_without_a_start() {
    let events = [
        recorded(1, Event::Booted { generation: 1 }),
        turn(2, "claude-code.a", HOUR, 1, tokens(1, 1)),
        anchored(3, 2),
        turn(4, "claude-code.a", HOUR, 2, tokens(2, 2)),
    ];
    assert_eq!(totals(&events, None, None).turns, 2);
    let since = totals(&events, None, Some(WALL_ZERO));
    assert_eq!((since.turns, since.undated_turns), (1, 1));
}

#[test]
fn rows_past_the_bound_are_counted_in_the_total_only() {
    let mut events = vec![anchored(0, 1)];
    for n in 0..USAGE_ROWS as u64 + 3 {
        let session = format!("claude-code.s{n:04}");
        events.push(turn(n + 1, &session, HOUR, 1, tokens(1, 1)));
    }
    let usage = totals(&events, None, None);
    assert_eq!(usage.rows.len(), USAGE_ROWS);
    assert_eq!(usage.omitted_rows, 3);
    assert_eq!(usage.turns, USAGE_ROWS as u64 + 3);
}

fn registered() -> State {
    let mut state = State::default();
    for command in [
        Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/work/app".into(),
        },
        Command::SessionRegister {
            session_id: "claude-code.a".into(),
            workspace_id: "app".into(),
            parent: None,
            headless: false,
        },
    ] {
        let decision = decide(&state, &command, "r", 1);
        let refused = matches!(decision.outcome, Outcome::Error { .. });
        assert!(!refused, "{decision:?}");
        for event in &decision.events {
            langspan_core::apply(&mut state, event).unwrap();
        }
    }
    state
}

type Recorded = Result<Vec<Event>, String>;

fn record(state: &State, model: Option<&str>) -> Recorded {
    let command = Command::RecordUsage {
        session_id: "claude-code.a".into(),
        model: model.map(str::to_owned),
        tokens: tokens(1, 2),
    };
    let decision = decide(state, &command, "u1", 50);
    match decision.outcome {
        Outcome::UsageRecorded { session_id } => {
            assert_eq!(session_id, "claude-code.a");
            Ok(decision.events)
        }
        Outcome::Error { code, .. } => {
            assert!(decision.events.is_empty());
            Err(code)
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn record_usage_keeps_the_sessions_workspace_and_refuses_unusable_text() {
    let state = registered();
    let events = record(&state, Some("claude-opus-5-5")).unwrap();
    let [
        Event::UsageRecorded {
            workspace_id,
            at_ms,
            ..
        },
    ] = &events[..]
    else {
        panic!("{events:?}");
    };
    assert_eq!((workspace_id.as_str(), *at_ms), ("app", 50));
    assert!(record(&state, None).is_ok());
    for model in ["", "claude opus", "<synthetic>", &"m".repeat(101), "モデル"] {
        let refused = record(&state, Some(model));
        assert_eq!(refused, Err("invalid_model".into()), "{model:?}");
    }
    let unknown = record(&State::default(), None);
    assert_eq!(unknown, Err("session_not_found".into()));
}

#[test]
fn a_recap_shows_each_session_its_own_tokens_and_the_model_it_used_most() {
    use langspan_core::{Command, apply};
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    let mut run = |id: &str, command: Command| {
        for event in decide(&state.clone(), &command, id, 0).events {
            apply(&mut state, &event).unwrap();
        }
    };
    run(
        "w",
        Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/repos/app".into(),
        },
    );
    for session in ["claude-code.a", "claude-code.quiet"] {
        run(
            session,
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "app".into(),
                parent: None,
                headless: false,
            },
        );
    }
    let Outcome::Recap { mut recap } = decide(
        &state,
        &Command::Recap {
            workspace_id: "app".into(),
            tag: None,
            since: None,
        },
        "r",
        0,
    )
    .outcome
    else {
        panic!("not a recap")
    };
    let (opus, haiku) = (("app", "claude-opus-5-5"), ("app", "claude-haiku-5-5"));
    let events = [
        anchored(1, 1),
        turn_of(2, "claude-code.a", opus, (HOUR, 1), tokens(3, 4)),
        turn_of(3, "claude-code.a", opus, (2 * HOUR, 1), tokens(5, 6)),
        turn_of(4, "claude-code.a", haiku, (2 * HOUR, 1), tokens(7, 8)),
    ];
    recap.attach_usage(&totals(&events, Some("app"), None));
    for session in &recap.sessions {
        match session.session_id.as_str() {
            "claude-code.a" => {
                let usage = session.usage.as_ref().expect("usage was recorded");
                assert_eq!(usage.model.as_deref(), Some(opus.1));
                assert_eq!((usage.tokens, usage.turns), (tokens(15, 18), 3));
            }
            _ => assert!(session.usage.is_none(), "no turn, no usage"),
        }
    }
    let json = serde_json::to_string(&recap).unwrap();
    assert_eq!(json.matches("\"usage\"").count(), 1, "absent when none");
}
