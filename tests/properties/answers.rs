//! What a client names changes nothing about the answer it is sent (issue
//! #331, ADR 0037). Compiled into the library's tests from
//! `src/protocol.rs`, as `encode_answer` is private to the crate.

use super::*;
use langspan_core::{Event, Outcome, RecordedEvent};
use proptest::prelude::*;
use std::path::Path;
use std::sync::OnceLock;

// Each property module of the library loads its own copy.
#[allow(dead_code, clippy::duplicate_mod)]
#[path = "generators.rs"]
mod generators;

fn config() -> ProptestConfig {
    generators::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/answers.txt"
        ),
        128,
    )
}

/// Every event vector in `fixtures/*-event-v10.json`, loaded once.
fn event_pool() -> &'static [Event] {
    static POOL: OnceLock<Vec<Event>> = OnceLock::new();
    POOL.get_or_init(|| {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        let mut paths: Vec<_> = std::fs::read_dir(fixtures)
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

/// Names as a request may carry them: known ones, some twice, and some this
/// build does not know.
fn names() -> impl Strategy<Value = Option<Vec<String>>> {
    let known = prop::sample::select(CAPABILITIES).prop_map(str::to_owned);
    let name = prop_oneof![8 => known, 1 => "[a-z_]{1,12}"];
    prop::option::of(prop::collection::vec(name, 0..80))
}

proptest! {
    #![proptest_config(config())]

    /// The page holds every event, in order, whatever the client named; only
    /// a client that named an unknown capability is also told the known ones
    /// it named.
    #[test]
    fn a_page_is_whole_whatever_the_client_names(
        named in names(),
        picks in prop::collection::vec(any::<prop::sample::Index>(), 1..=16),
    ) {
        let response = Response {
            version: PROTOCOL_VERSION,
            request_id: "r-prop".into(),
            replayed: false,
            generation: 1,
            lease_valid: None,
            outcome: Outcome::Events {
                events: picks
                    .iter()
                    .zip(1..)
                    .map(|(pick, seq)| RecordedEvent {
                        seq,
                        event: pick.get(event_pool()).clone(),
                    })
                    .collect(),
            },
        };
        let whole: Value = serde_json::from_slice(&encode(&response).unwrap()).unwrap();
        let sent = encode_answer(named.as_deref(), &response, &BTreeMap::new()).unwrap();
        let mut sent: Value = serde_json::from_slice(&sent).unwrap();
        let granted = sent.as_object_mut().unwrap().remove("capabilities");
        prop_assert_eq!(sent, whole);

        let named = named.unwrap_or_default();
        let known = |name: &str| CAPABILITIES.contains(&name);
        let expected = named.iter().any(|name| !known(name)).then(|| {
            CAPABILITIES
                .iter()
                .filter(|known| named.iter().any(|name| name == *known))
                .copied()
                .collect::<Vec<_>>()
        });
        prop_assert_eq!(granted, expected.map(Value::from));
    }
}
