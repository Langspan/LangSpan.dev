//! Properties of protocol event-page filtering (issue #331).
//!
//! A page (`Outcome::Events` or `Outcome::Changes`) encoded for an older
//! protocol version or a restricted capability set holds only event types that
//! client can read, preserves the relative order of kept events, and reports
//! the exact withheld count only when `withheld_events` is granted.

use crate::generators as g;
use langspan::protocol::{
    CAPABILITIES, Capabilities, OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION, Response, encode_for,
    encode_with,
};
use langspan_core::{Event, Outcome, RecordedEvent};
use proptest::prelude::*;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/protocol.txt"
        ),
        128,
    )
}

/// Every event vector in `fixtures/*-event-v10.json`, loaded once.
fn event_pool() -> &'static [Event] {
    static POOL: OnceLock<Vec<Event>> = OnceLock::new();
    POOL.get_or_init(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().ends_with("-event-v10.json"))
            .collect();
        paths.sort();
        paths
            .into_iter()
            .map(|path| serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap())
            .collect()
    })
}

/// The frozen event-type sets for releases that spoke protocol versions 3, 8,
/// and 9 without naming capabilities (`fixtures/event-types/`). Every version
/// in 3..=7 is bounded by 0.3.0 (v8), and v3 itself is bounded by 0.1.0.
fn frozen_allowed(version: u16) -> &'static BTreeSet<String> {
    static V3: OnceLock<BTreeSet<String>> = OnceLock::new();
    static V8: OnceLock<BTreeSet<String>> = OnceLock::new();
    static V9: OnceLock<BTreeSet<String>> = OnceLock::new();
    static V10: OnceLock<BTreeSet<String>> = OnceLock::new();
    let load = |text: &str| text.lines().map(str::to_owned).collect();
    match version {
        3 => V3.get_or_init(|| load(include_str!("../../fixtures/event-types/0.1.0.txt"))),
        4..=8 => V8.get_or_init(|| load(include_str!("../../fixtures/event-types/0.3.0.txt"))),
        9 => V9.get_or_init(|| load(include_str!("../../fixtures/event-types/0.4.0.txt"))),
        _ => V10.get_or_init(|| load(include_str!("../../fixtures/event-types/0.5.0.txt"))),
    }
}

fn page_response(version: u16, indices: &[usize], changes: bool) -> Response {
    let pool = event_pool();
    let events: Vec<RecordedEvent> = indices
        .iter()
        .enumerate()
        .map(|(i, &idx)| RecordedEvent {
            seq: (i as u64) + 1,
            event: pool[idx % pool.len()].clone(),
        })
        .collect();
    let outcome = if changes {
        Outcome::Changes { events, scan: None }
    } else {
        Outcome::Events { events }
    };
    Response {
        version,
        request_id: "r-prop".into(),
        replayed: false,
        generation: 1,
        lease_valid: None,
        outcome,
    }
}

fn encoded_events(wire: &[u8]) -> Result<(Value, Vec<(u64, String)>), TestCaseError> {
    let value: Value =
        serde_json::from_slice(wire).map_err(|e| TestCaseError::fail(e.to_string()))?;
    let items = value["outcome"]["events"]
        .as_array()
        .ok_or_else(|| TestCaseError::fail(format!("missing events array in {value}")))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let seq = item["seq"]
            .as_u64()
            .ok_or_else(|| TestCaseError::fail(format!("missing seq in {item}")))?;
        let kind = item["event"]["type"]
            .as_str()
            .ok_or_else(|| TestCaseError::fail(format!("missing event type in {item}")))?
            .to_owned();
        out.push((seq, kind));
    }
    Ok((value, out))
}

proptest! {
    #![proptest_config(config())]

    /// Issue #331: `encode_for` over every frozen protocol version emits only
    /// event types that version's release reads, in input order, with no
    /// `withheld` field (frozen clients do not declare `withheld_events`).
    #[test]
    fn a_page_encoded_for_a_frozen_version_holds_only_event_types_it_reads(
        version in OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION,
        indices in prop::collection::vec(0_usize..event_pool().len(), 1..=64),
        changes in any::<bool>(),
    ) {
        let response = page_response(version, &indices, changes);
        let wire = encode_for(version, &response)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        let (value, emitted) = encoded_events(&wire)?;
        let allowed = frozen_allowed(version);
        for (_, kind) in &emitted {
            prop_assert!(
                allowed.contains(kind),
                "version {version} received unread event type {kind:?}"
            );
        }
        // Emitted sequence numbers are strictly increasing (order preserved).
        prop_assert!(emitted.windows(2).all(|pair| pair[0].0 < pair[1].0));
        prop_assert!(value.get("withheld").is_none(), "frozen v{version} got withheld");
    }

    /// Issue #331: `encode_with` is monotone in capabilities, accounts for
    /// every withheld event when `withheld_events` is granted, and keeps all
    /// events when `opaque_events` is granted.
    #[test]
    fn capability_filtering_is_monotone_and_counts_withheld_events(
        mask_a in prop::collection::vec(any::<bool>(), CAPABILITIES.len()),
        mask_b in prop::collection::vec(any::<bool>(), CAPABILITIES.len()),
        indices in prop::collection::vec(0_usize..200, 1..=16),
        changes in any::<bool>(),
    ) {
        let pick = |mask: &[bool]| -> Vec<String> {
            CAPABILITIES
                .iter()
                .zip(mask)
                .filter(|&((name, _), &on)| {
                    on && *name != "chained_events" && *name != "opaque_events"
                })
                .map(|((name, _), _)| (*name).to_owned())
                .collect()
        };
        let names_a = pick(&mask_a);
        let union_mask: Vec<bool> = mask_a.iter().zip(&mask_b).map(|(&a, &b)| a || b).collect();
        let names_b = pick(&union_mask);
        let caps_a = Capabilities::negotiate(PROTOCOL_VERSION, Some(&names_a));
        let caps_b = Capabilities::negotiate(PROTOCOL_VERSION, Some(&names_b));
        let response = page_response(PROTOCOL_VERSION, &indices, changes);

        let wire_a = encode_with(caps_a, Some(&names_a), &response)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        let wire_b = encode_with(caps_b, Some(&names_b), &response)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        let (val_a, emitted_a) = encoded_events(&wire_a)?;
        let (_, emitted_b) = encoded_events(&wire_b)?;

        let seqs_a: BTreeSet<u64> = emitted_a.iter().map(|(seq, _)| *seq).collect();
        let seqs_b: BTreeSet<u64> = emitted_b.iter().map(|(seq, _)| *seq).collect();
        prop_assert!(
            seqs_a.is_subset(&seqs_b),
            "adding capabilities dropped events: {seqs_a:?} not subset of {seqs_b:?}"
        );

        let left_out = indices.len() - emitted_a.len();
        if caps_a.has("withheld_events") && left_out > 0 {
            prop_assert_eq!(val_a["withheld"].as_u64(), Some(left_out as u64));
        } else {
            prop_assert!(val_a.get("withheld").is_none());
        }

        // With `opaque_events`, every event stays on the page.
        let opaque_names = vec!["opaque_events".to_owned(), "withheld_events".to_owned()];
        let opaque_caps = Capabilities::negotiate(PROTOCOL_VERSION, Some(&opaque_names));
        let wire_opaque = encode_with(opaque_caps, Some(&opaque_names), &response)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        let (val_opaque, emitted_opaque) = encoded_events(&wire_opaque)?;
        prop_assert_eq!(emitted_opaque.len(), indices.len());
        prop_assert!(val_opaque.get("withheld").is_none());
    }
}
