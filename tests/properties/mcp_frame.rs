//! Properties of `mcp::frame::bounded_result` (issue #143). Compiled into the
//! library's tests from `src/mcp/frame.rs`, as `bounded_result` is private to
//! the crate.
//!
//! - Every tool result `bounded_result` produces fits one MCP frame with room
//!   left for the JSON-RPC envelope (`fits_one_frame`), even when heavy JSON
//!   escaping (`"` and `\`) expands a daemon response that fits 48 KiB past
//!   the 64 KiB frame limit once duplicated as JSON text.
//! - A response that already fits is returned unchanged.
//! - A cut `Events` or `Changes` page is the longest fitting non-empty prefix,
//!   carries a `CUT_NOTE` naming the next `after` cursor, and paging through
//!   it recovers every event in order without gaps or duplicates.
//! - An oversized response that cannot be cut becomes a fitting
//!   `reply_too_large` error that preserves `request_id` and `outcome`.

use super::*;
use crate::protocol::PROTOCOL_VERSION;
use langspan_core::{Command, Event, RecordedEvent, ScanSummary, State, apply, decide};
use proptest::prelude::*;
use serde_json::Value;

// Each property module of the library loads its own copy.
#[allow(dead_code, clippy::duplicate_mod)]
#[path = "generators.rs"]
mod generators;

use generators as g;

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/mcp_frame.txt"
        ),
        64,
    )
}

#[derive(Debug, Clone, Copy)]
enum TextKind {
    Plain,
    Escaping,
    MixedUtf8,
}

fn text_kind() -> impl Strategy<Value = TextKind> {
    prop_oneof![
        1 => Just(TextKind::Plain),
        3 => Just(TextKind::Escaping),
        1 => Just(TextKind::MixedUtf8),
    ]
}

/// Build a single-line string (no control chars) of at most `max_bytes` using
/// characters of `kind`. `Escaping` stresses double-escaping (`"` and `\`).
fn make_text(tag: usize, kind: TextKind, target_bytes: usize) -> String {
    let prefix = format!("t{tag:03} ");
    let mut out = prefix;
    let unit = match kind {
        TextKind::Plain => "abcd",
        TextKind::Escaping => "\"\\",
        TextKind::MixedUtf8 => "é\"\\x",
    };
    while out.len() + unit.len() <= target_bytes.max(out.len()) {
        out.push_str(unit);
    }
    out
}

fn make_response(request_id: String, outcome: Outcome) -> Response {
    Response {
        version: PROTOCOL_VERSION,
        request_id,
        replayed: false,
        generation: 1,
        lease_valid: None,
        outcome,
    }
}

fn make_event(seq: u64, summary: String) -> RecordedEvent {
    RecordedEvent {
        seq,
        event: Event::SessionPrompted {
            session_id: "claude-code.s1".into(),
            summary,
            line_digests: Vec::new(),
            at_ms: 1_000 + seq,
            generation: 1,
        },
    }
}

/// Build a real core `State` with `sessions` intent-holding sessions and
/// `notes` remembered notes, using `kind` text payloads.
fn build_state(
    sessions: usize,
    intent_bytes: usize,
    notes: usize,
    note_bytes: usize,
    kind: TextKind,
) -> State {
    let mut state = State::default();
    let mut now = 1_000_u64;
    let mut run = |state: &mut State, cmd: Command, req: &str| {
        let decision = decide(state, &cmd, req, now);
        now += 10;
        for event in &decision.events {
            apply(state, event).expect("setup event applies");
        }
        assert!(
            !matches!(decision.outcome, Outcome::Error { .. }),
            "setup command failed: {:?}",
            decision.outcome
        );
    };
    run(
        &mut state,
        Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/tmp/app".into(),
        },
        "w0",
    );
    for i in 0..sessions {
        let sid = format!("claude-code.s{i:02}");
        run(
            &mut state,
            Command::SessionRegister {
                session_id: sid.clone(),
                workspace_id: "app".into(),
                parent: None,
                headless: false,
            },
            &format!("sr{i}"),
        );
        run(
            &mut state,
            Command::IntentSet {
                session_id: sid,
                paths: vec![format!("src/f{i:02}.rs")],
                summary: make_text(i, kind, intent_bytes.clamp(16, 1800)),
            },
            &format!("is{i}"),
        );
    }
    for i in 0..notes {
        run(
            &mut state,
            Command::Remember {
                workspace_id: "app".into(),
                author: None,
                text: make_text(i, kind, note_bytes.clamp(16, 380)),
                paths: Vec::new(),
                symbol: None,
                tags: Vec::new(),
            },
            &format!("n{i}"),
        );
    }
    state
}

#[derive(Debug, Clone)]
enum Case {
    Events {
        sizes: Vec<(TextKind, usize)>,
        changes: bool,
        with_scan: bool,
    },
    SingleHugeEvent {
        kind: TextKind,
        bytes: usize,
        changes: bool,
    },
    Status {
        sessions: usize,
        intent_bytes: usize,
        notes: usize,
        note_bytes: usize,
        kind: TextKind,
        with_summary: bool,
    },
    Recap {
        sessions: usize,
        intent_bytes: usize,
        notes: usize,
        note_bytes: usize,
        kind: TextKind,
    },
    NonCuttableError {
        kind: TextKind,
        bytes: usize,
    },
    NonCuttableTargets {
        kind: TextKind,
        paths: usize,
        path_bytes: usize,
    },
}

fn case_strategy() -> impl Strategy<Value = Case> {
    prop_oneof![
        3 => (
            prop::collection::vec((text_kind(), 20_usize..=2_200), 1..=36),
            any::<bool>(),
            any::<bool>(),
        )
            .prop_map(|(sizes, changes, with_scan)| Case::Events {
                sizes,
                changes,
                with_scan,
            }),
        1 => (text_kind(), 18_000_usize..=26_000, any::<bool>()).prop_map(
            |(kind, bytes, changes)| Case::SingleHugeEvent {
                kind,
                bytes,
                changes,
            }
        ),
        2 => (
            1_usize..=16,
            100_usize..=1_800,
            0_usize..=24,
            60_usize..=360,
            text_kind(),
            any::<bool>(),
        )
            .prop_map(
                |(sessions, intent_bytes, notes, note_bytes, kind, with_summary)| Case::Status {
                    sessions,
                    intent_bytes,
                    notes,
                    note_bytes,
                    kind,
                    with_summary,
                }
            ),
        2 => (
            1_usize..=16,
            100_usize..=1_800,
            0_usize..=24,
            60_usize..=360,
            text_kind(),
        )
            .prop_map(
                |(sessions, intent_bytes, notes, note_bytes, kind)| Case::Recap {
                    sessions,
                    intent_bytes,
                    notes,
                    note_bytes,
                    kind,
                }
            ),
        1 => (text_kind(), 20_usize..=24_000)
            .prop_map(|(kind, bytes)| Case::NonCuttableError { kind, bytes }),
        1 => (text_kind(), 1_usize..=40, 20_usize..=900).prop_map(
            |(kind, paths, path_bytes)| Case::NonCuttableTargets {
                kind,
                paths,
                path_bytes,
            }
        ),
    ]
}

fn build_case_response(case: &Case, request_id: String) -> Response {
    let outcome = match case {
        Case::Events {
            sizes,
            changes,
            with_scan,
        } => {
            let events: Vec<RecordedEvent> = sizes
                .iter()
                .enumerate()
                .map(|(i, &(kind, len))| make_event((i as u64) + 1, make_text(i, kind, len)))
                .collect();
            if *changes {
                let scan = with_scan.then(|| ScanSummary {
                    workspace_id: "app".into(),
                    observed_at_ms: 1_000,
                    generation: 1,
                    file_count: 10,
                    branch_count: 1,
                    head_oid: Some("0123456789abcdef".into()),
                    branch_ref: Some("refs/heads/trunk".into()),
                    coverage: None,
                });
                Outcome::Changes { events, scan }
            } else {
                Outcome::Events { events }
            }
        }
        Case::SingleHugeEvent {
            kind,
            bytes,
            changes,
        } => {
            let events = vec![make_event(1, make_text(0, *kind, *bytes))];
            if *changes {
                Outcome::Changes { events, scan: None }
            } else {
                Outcome::Events { events }
            }
        }
        Case::Status {
            sessions,
            intent_bytes,
            notes,
            note_bytes,
            kind,
            with_summary,
        } => {
            let state = build_state(*sessions, *intent_bytes, *notes, *note_bytes, *kind);
            if *with_summary {
                decide(&state, &Command::Status, "st", 50_000).outcome
            } else {
                Outcome::Status {
                    state,
                    summary: None,
                }
            }
        }
        Case::Recap {
            sessions,
            intent_bytes,
            notes,
            note_bytes,
            kind,
        } => {
            let state = build_state(*sessions, *intent_bytes, *notes, *note_bytes, *kind);
            decide(
                &state,
                &Command::Recap {
                    workspace_id: "app".into(),
                    tag: None,
                    since: None,
                },
                "rc",
                50_000,
            )
            .outcome
        }
        Case::NonCuttableError { kind, bytes } => Outcome::Error {
            code: "test_error".into(),
            message: make_text(0, *kind, *bytes),
        },
        Case::NonCuttableTargets {
            kind,
            paths,
            path_bytes,
        } => Outcome::PromptTargets {
            session_id: "claude-code.s1".into(),
            paths: (0..*paths)
                .map(|i| make_text(i, *kind, *path_bytes))
                .collect(),
        },
    };
    make_response(request_id, outcome)
}

fn text_blocks(result: &CallToolResult) -> Vec<&str> {
    result
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect()
}

fn verify_prefix_page(
    response: &Response,
    orig_events: &[RecordedEvent],
    scan: Option<&ScanSummary>,
    tool_name: &str,
    result: &CallToolResult,
    val: &Value,
    notes: &[&str],
) -> Result<(), TestCaseError> {
    let render_prefix = |prefix: &[RecordedEvent]| -> CallToolResult {
        let outcome = if tool_name == "langspan_changes" {
            Outcome::Changes {
                events: prefix.to_vec(),
                scan: scan.cloned(),
            }
        } else {
            Outcome::Events {
                events: prefix.to_vec(),
            }
        };
        let note = continue_after(prefix.last(), prefix.len(), tool_name);
        with_note(
            tool_result(response.with_outcome(outcome)).expect("encode prefix"),
            note,
        )
    };

    if result.is_error == Some(true) {
        // Fallback error only when not even a 1-event cut page fits.
        if !orig_events.is_empty() {
            let one = render_prefix(&orig_events[..1]);
            prop_assert!(
                !fits_one_frame(&one),
                "returned reply_too_large even though 1 event fit ({} bytes)",
                encoded_len(&one)
            );
        }
        return Ok(());
    }

    let kept = val["outcome"]["events"]
        .as_array()
        .ok_or_else(|| TestCaseError::fail(format!("missing events in {val}")))?;
    let k = kept.len();
    prop_assert!(
        k >= 1 && k < orig_events.len(),
        "cut page must keep a non-empty strict prefix (kept {k} of {})",
        orig_events.len()
    );
    let kept_seqs: Vec<u64> = kept
        .iter()
        .map(|e| e["seq"].as_u64().unwrap_or(0))
        .collect();
    let expected_seqs: Vec<u64> = orig_events[..k].iter().map(|e| e.seq).collect();
    prop_assert_eq!(kept_seqs, expected_seqs);

    // Maximality: adding one more event would exceed one frame.
    let one_more = render_prefix(&orig_events[..k + 1]);
    prop_assert!(
        !fits_one_frame(&one_more),
        "cut page was not maximal: {} events also fit ({} bytes)",
        k + 1,
        encoded_len(&one_more)
    );

    let last_seq = orig_events[k - 1].seq;
    let cut_note = notes
        .iter()
        .copied()
        .find(|n| n.starts_with(CUT_NOTE))
        .ok_or_else(|| TestCaseError::fail("cut page lacked CUT_NOTE"))?;
    prop_assert!(
        cut_note.contains(&format!("after {last_seq}")) && cut_note.contains(tool_name),
        "cut note lacked cursor or tool name: {cut_note}"
    );
    Ok(())
}

proptest! {
    #![proptest_config(config())]

    /// Issue #143: `bounded_result` always fits one MCP frame across every
    /// outcome shape, preserves fitting replies verbatim, cuts cuttable pages
    /// maximally with a `CUT_NOTE`, and turns un-cuttable overflows into a
    /// fitting `reply_too_large` error.
    #[test]
    fn bounded_result_always_fits_one_mcp_frame(
        case in case_strategy(),
        req_suffix in "[a-z0-9]{1,8}",
    ) {
        let request_id = format!("r-{req_suffix}");
        let response = build_case_response(&case, request_id.clone());
        let whole = tool_result(response.clone())
            .map_err(|e| TestCaseError::fail(format!("tool_result failed: {e:?}")))?;
        let result = bounded_result(response.clone())
            .map_err(|e| TestCaseError::fail(format!("bounded_result failed: {e:?}")))?;

        // Universal property: every MCP tool result fits one frame with
        // ENVELOPE_ROOM_BYTES left for the JSON-RPC envelope.
        prop_assert!(
            fits_one_frame(&result),
            "result exceeded REPLY_BYTES ({} > {REPLY_BYTES})",
            encoded_len(&result)
        );

        // Structured content and its first text block always agree.
        let val = result
            .structured_content
            .as_ref()
            .ok_or_else(|| TestCaseError::fail("missing structured_content"))?;
        let texts = text_blocks(&result);
        prop_assert!(!texts.is_empty(), "missing JSON text block");
        let parsed: Value = serde_json::from_str(texts[0])
            .map_err(|e| TestCaseError::fail(format!("text block not JSON: {e}")))?;
        prop_assert_eq!(&parsed, val);

        if fits_one_frame(&whole) {
            prop_assert_eq!(&result, &whole);
            return Ok(());
        }

        // Uncut response did not fit.
        if result.is_error == Some(true) {
            let whole_val = whole
                .structured_content
                .as_ref()
                .ok_or_else(|| TestCaseError::fail("missing whole structured_content"))?;
            prop_assert_eq!(val["type"].as_str(), Some("adapter_error"));
            prop_assert_eq!(val["code"].as_str(), Some("reply_too_large"));
            prop_assert_eq!(val["request_id"].as_str(), Some(request_id.as_str()));
            prop_assert_eq!(val["limit"].as_u64(), Some(REPLY_BYTES as u64));
            prop_assert!(
                val["bytes"].as_u64().is_some_and(|b| b > REPLY_BYTES as u64),
                "bytes should exceed REPLY_BYTES: {val}"
            );
            prop_assert_eq!(val.get("outcome"), whole_val.pointer("/outcome/type"));
        } else {
            prop_assert!(
                texts[1..].iter().any(|note| note.starts_with(CUT_NOTE)),
                "cut result lacked CUT_NOTE"
            );
        }

        match &response.outcome {
            Outcome::Events { events } => {
                verify_prefix_page(&response, events, None, "langspan_events", &result, val, &texts[1..])?;
            }
            Outcome::Changes { events, scan } => {
                verify_prefix_page(
                    &response,
                    events,
                    scan.as_ref(),
                    "langspan_changes",
                    &result,
                    val,
                    &texts[1..],
                )?;
            }
            Outcome::Status { summary: None, .. }
            | Outcome::Error { .. }
            | Outcome::PromptTargets { .. } => {
                prop_assert_eq!(result.is_error, Some(true));
                prop_assert_eq!(val["code"].as_str(), Some("reply_too_large"));
            }
            Outcome::Status { summary: Some(_), .. } | Outcome::Recap { .. } => {}
            _ => {}
        }
    }

    /// Issue #143: a daemon event page under 48 KiB filled with escaping
    /// characters (`"` and `\`) expands past 64 KiB as an MCP reply, and
    /// paging through `bounded_result` via its `after` cursor keeps every
    /// frame bounded and recovers every event in order.
    #[test]
    fn paging_an_escaping_event_page_through_bounded_result_recovers_every_event(
        count in 12_usize..=32,
        per_event_bytes in 800_usize..=1_400,
        changes in any::<bool>(),
    ) {
        let events: Vec<RecordedEvent> = (0..count)
            .map(|i| make_event((i as u64) + 1, make_text(i, TextKind::Escaping, per_event_bytes)))
            .collect();
        let make = |slice: &[RecordedEvent]| {
            let outcome = if changes {
                Outcome::Changes {
                    events: slice.to_vec(),
                    scan: None,
                }
            } else {
                Outcome::Events {
                    events: slice.to_vec(),
                }
            };
            make_response("r-page".into(), outcome)
        };

        let mut remaining = events.as_slice();
        let mut recovered = Vec::new();
        while !remaining.is_empty() {
            let result = bounded_result(make(remaining))
                .map_err(|e| TestCaseError::fail(format!("bounded_result failed: {e:?}")))?;
            prop_assert!(fits_one_frame(&result));
            prop_assert_eq!(result.is_error, Some(false));
            let val = result
                .structured_content
                .as_ref()
                .ok_or_else(|| TestCaseError::fail("missing structured_content"))?;
            let page = val["outcome"]["events"]
                .as_array()
                .ok_or_else(|| TestCaseError::fail("missing events"))?;
            prop_assert!(!page.is_empty());
            for item in page {
                recovered.push(item["seq"].as_u64().unwrap_or(0));
            }
            remaining = &remaining[page.len()..];
        }
        let expected: Vec<u64> = events.iter().map(|e| e.seq).collect();
        prop_assert_eq!(recovered, expected);
    }
}
