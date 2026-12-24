//! Properties of `mcp::frame::bounded_result` (issue #143). Compiled into the
//! library's tests from `src/mcp/frame.rs`, as `bounded_result` is private to
//! the crate.
//!
//! - Every tool result `bounded_result` produces fits one MCP frame with room
//!   left for the JSON-RPC envelope (`fits_one_frame`), even when heavy JSON
//!   escaping (`"` and `\`) expands a daemon response that fits 48 KiB past
//!   the 64 KiB frame limit once duplicated as JSON text.
//! - A response that already fits is returned unchanged.
//! - An oversized response that cannot be cut becomes a fitting
//!   `reply_too_large` error that preserves `request_id` and `outcome`.

use super::*;
use crate::protocol::PROTOCOL_VERSION;
use langspan_core::{Command, State, apply, decide};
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
                ttl_ms: None,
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
    Status {
        sessions: usize,
        intent_bytes: usize,
        notes: usize,
        note_bytes: usize,
        kind: TextKind,
        with_summary: bool,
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

proptest! {
    #![proptest_config(config())]

    /// Issue #143: `bounded_result` always fits one MCP frame across every
    /// outcome shape, preserves fitting replies verbatim, cuts a status view
    /// with a `CUT_NOTE`, and turns un-cuttable overflows into a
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

        prop_assert!(
            fits_one_frame(&result),
            "result exceeded REPLY_BYTES ({} > {REPLY_BYTES})",
            encoded_len(&result)
        );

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
            Outcome::Status { summary: None, .. }
            | Outcome::Error { .. }
            | Outcome::PromptTargets { .. } => {
                prop_assert_eq!(result.is_error, Some(true));
                prop_assert_eq!(val["code"].as_str(), Some("reply_too_large"));
            }
            Outcome::Status { summary: Some(_), .. } => {}
            _ => {}
        }
    }
}
