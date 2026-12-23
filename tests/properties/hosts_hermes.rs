//! Issue #719: where a Hermes session works. Compiled into the library's
//! tests from `src/hook/hermes/state.rs`.

use super::*;
use crate::hook::hosts_support::{self, Scratch};
use proptest::prelude::*;
use std::collections::BTreeMap;

proptest! {
    #![proptest_config(hosts_support::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts_hermes.txt"
        ),
        32,
    ))]

    /// However many sessions one gateway runs, each is placed in the
    /// directory its own row records, and one without a usable row in none.
    #[test]
    fn a_hermes_session_is_placed_only_where_its_own_row_says(
        rows in prop::collection::btree_map(
            "[a-c]{1,2}",
            prop::option::of(prop_oneof![
                4 => "/[a-z]{1,5}(/[a-z ]{1,5}){0,2}",
                1 => Just(String::new()),
                1 => Just(format!("/{}", "d".repeat(MAX_DIRECTORY))),
            ]),
            0..8,
        ),
        asked in prop::collection::vec("[a-c]{1,2}", 1..4),
    ) {
        let rows: BTreeMap<String, Option<String>> = rows;
        let dir = Scratch::new("hermes");
        let path = dir.0.join("state.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch("CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT);")
            .unwrap();
        for row in &rows {
            connection
                .execute("INSERT INTO sessions (id, cwd) VALUES (?1, ?2)", row)
                .unwrap();
        }
        drop(connection);
        for session in rows.keys().chain(&asked) {
            let recorded = rows
                .get(session)
                .cloned()
                .flatten()
                .filter(|cwd| !cwd.is_empty() && cwd.len() <= 4096);
            prop_assert_eq!(directory_in(&path, session).ok(), recorded, "{}", session);
        }
    }
}
