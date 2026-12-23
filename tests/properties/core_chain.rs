//! Chaining a store's old events a batch at a time (issue #700). Compiled
//! into the library's tests from `src/store/chain.rs`, as the steps are
//! private to the store.

use super::*;
use crate::fs::core_scratch;
use proptest::prelude::*;

/// The most rows one step may chain: a request waits for one step at most.
const STEP_ROWS: usize = 512;

fn digests(connection: &Connection) -> Vec<Option<String>> {
    connection
        .prepare("SELECT digest FROM events ORDER BY seq")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

proptest! {
    #![proptest_config(core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_chain.txt"
        ),
        12,
    ))]

    /// However many rows wait, however many were chained before, and wherever
    /// the coordinator restarts, opening chains nothing, no step chains more
    /// than a batch, and the digests are those of one fold over the log.
    #[test]
    fn chaining_in_batches_gives_the_digests_of_one_fold(
        rows in prop_oneof![1..40_usize, 500..530_usize, 1_000..1_300_usize],
        chained in 0.0..1.0_f64,
        restart_after in 0..4_usize,
    ) {
        let mut expected = Vec::new();
        let mut previous = "0".repeat(64);
        for n in 0..rows {
            let input = format!("{previous}{{\"n\":{n}}}");
            previous = sha256::hex(&sha256::digest(input.as_bytes()));
            expected.push(previous.clone());
        }
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE events (seq INTEGER PRIMARY KEY AUTOINCREMENT, event_json TEXT NOT NULL, digest TEXT);
                 CREATE TABLE chain_gaps (seq INTEGER PRIMARY KEY NOT NULL, from_digest TEXT NOT NULL, digest TEXT NOT NULL);
                 BEGIN;",
            )
            .unwrap();
        let already = (rows as f64 * chained) as usize;
        for (n, digest) in expected.iter().enumerate() {
            connection
                .execute(
                    "INSERT INTO events(event_json, digest) VALUES (?1, ?2)",
                    params![format!("{{\"n\":{n}}}"), (n < already).then_some(digest)],
                )
                .unwrap();
        }
        connection.execute_batch("COMMIT").unwrap();

        let mut head = start(&connection).unwrap();
        let mut waiting = rows - already;
        let mut steps = 0;
        let last = loop {
            let left = digests(&connection).iter().filter(|digest| digest.is_none()).count();
            prop_assert!(waiting - left <= STEP_ROWS, "a step chained {} rows", waiting - left);
            waiting = left;
            let Head::Pending(backfill) = &mut head else {
                break head.chained().unwrap().to_owned();
            };
            if steps == restart_after {
                head = start(&connection).unwrap();
                steps += 1;
                continue;
            }
            prop_assert!(steps < 12, "chaining never ends");
            steps += 1;
            if let Some(done) = step(&connection, backfill).unwrap() {
                head = Head::Chained(done);
            }
        };
        prop_assert_eq!(&last, expected.last().unwrap());
        prop_assert_eq!(
            digests(&connection),
            expected.into_iter().map(Some).collect::<Vec<_>>()
        );
    }
}
