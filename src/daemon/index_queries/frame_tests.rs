use super::*;
use crate::protocol;
use langspan_core::{GraphCoverage, SymbolRef};

#[test]
fn a_long_answer_keeps_the_definitions_that_fit_one_frame() {
    let symbol = |index: usize| SymbolRef {
        path: format!("src/file{index}.rs"),
        name: "upload".into(),
        signature: "x".repeat(1200),
        ..SymbolRef::default()
    };
    let coverage = GraphCoverage::default();
    let mut few: Vec<SymbolRef> = (0..3).map(symbol).collect();
    assert!(!fit_frame(&mut few, &coverage));
    assert_eq!(few.len(), 3);

    let mut many: Vec<SymbolRef> = (0..200).map(symbol).collect();
    assert!(fit_frame(&mut many, &coverage), "left out, and said so");
    assert!(many.len() > 10, "{}", many.len());
    let response = Response {
        version: PROTOCOL_VERSION,
        request_id: "r".repeat(128),
        replayed: false,
        generation: u64::MAX,
        lease_valid: None,
        outcome: Outcome::Graph {
            symbols: many,
            references: Vec::new(),
            coverage,
            truncated: true,
        },
    };
    protocol::encode(&response).expect("fits one frame");
}

/// Twelve names of `definitions` definitions, each with `dependents`
/// dependents and five mentioning files, every path `long` bytes.
fn context(definitions: usize, dependents: usize, long: usize) -> Vec<langspan_core::NameContext> {
    let path = |what: &str, n: usize| format!("{what}/{n:03}/{}.rs", "x".repeat(long));
    (0..12)
        .map(|n| langspan_core::NameContext {
            name: format!("name_{n}"),
            definitions: (0..definitions)
                .map(|d| SymbolRef {
                    path: path("defs", n * 10 + d),
                    name: format!("name_{n}"),
                    dependents: Some(
                        (0..dependents)
                            .map(|c| langspan_core::Dependent {
                                path: path("callers", c),
                                mentions: 1,
                                rank_reasons: Vec::new(),
                            })
                            .collect(),
                    ),
                    dependent_count: Some(dependents as u32 + 4),
                    ..SymbolRef::default()
                })
                .collect(),
            mentioned_in: (0..5).map(|c| path("callers", c)).collect(),
            truncated: false,
            definition_count: definitions as u32 + 1,
        })
        .collect()
}

fn encodes(matches: Vec<langspan_core::NameContext>) {
    let response = Response {
        version: PROTOCOL_VERSION,
        request_id: "r".repeat(128),
        replayed: false,
        generation: u64::MAX,
        lease_valid: None,
        outcome: Outcome::GraphContext {
            matches,
            coverage: GraphCoverage::default(),
        },
    };
    protocol::encode(&response).expect("fits one frame");
}

#[test]
fn a_code_context_that_fits_one_frame_is_left_whole() {
    let coverage = GraphCoverage::default();
    let whole = context(3, 5, 20);
    let mut fitted = whole.clone();
    fit_context(&mut fitted, &coverage);
    assert_eq!(fitted, whole);
}

#[test]
fn a_code_context_too_long_for_one_frame_empties_its_last_names_and_says_so() {
    let coverage = GraphCoverage::default();
    for (long, kept) in [(1900, 1), (8000, 0)] {
        let whole = context(3, 5, long);
        let mut fitted = whole.clone();
        fit_context(&mut fitted, &coverage);
        assert_eq!(fitted[..kept], whole[..kept]);
        assert_eq!(fitted.len(), whole.len(), "every name is still there");
        for (cut, whole) in fitted.iter().zip(&whole).skip(kept) {
            assert!(cut.truncated && cut.definitions.is_empty() && cut.mentioned_in.is_empty());
            assert_eq!((&cut.name, 4), (&whole.name, cut.definition_count));
        }
        encodes(fitted);
    }
}
