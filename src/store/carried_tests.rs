use super::carried::{DoesNotFit, carry_along};
use super::{OLDEST_FORMAT, SCHEMA_VERSION, Store, chain, move_aside};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
};

const AS_IT_WAS: &str = include_str!("../../tests/fixtures/store-0.71.0.sql");
const CLEANED_UP: &str = include_str!("../../tests/fixtures/store-0.71.0-cleaned-up.sql");

const RECEIPTS_ONLY_HOOKS_OF_0_71_0_ASK_FOR: &str = r#"
    INSERT INTO receipts (request_id, command_json, outcome_json, recorded_at_ms, prepared_json) VALUES
    ('n1', '{"op":"interface_shown","session_id":"alice","notice_ids":["n"]}', '{}', 1, NULL),
    ('n2', '{"op":"forget_told","session_id":"alice","keys":[7]}', '{}', 1, NULL),
    ('n3', '{"op":"brief","session_id":"alice","confirm_messages":true}', '{}', 1, NULL),
    ('n4', '{"op":"brief","session_id":"alice","confirm_inflight":true}', '{}', 1, NULL),
    ('n5', '{"op":"brief","session_id":"alice"}', '{}', 1,
     '{"op":"brief","session_id":"alice","confirm_messages":false,"confirm_inflight":false}');"#;
const RECEIPTS_THAT_STAY: &str = r#"
    INSERT INTO receipts (request_id, command_json, outcome_json, recorded_at_ms) VALUES
    ('s1', '{"op":"cut off', '{}', 1), ('s2', '{"op":"of_nobody"}', '{}', 1);"#;

struct Written(PathBuf);
impl Written {
    fn new(name: &str, sql: &str) -> Self {
        let id = std::process::id();
        let folder = std::env::temp_dir().join(format!("langspan-carried-{name}-{id}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let written = Self(folder);
        written.run(sql);
        written
    }
    fn path(&self) -> PathBuf {
        self.0.join("state.sqlite3")
    }
    fn run(&self, sql: &str) {
        Connection::open(self.path())
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }
    fn receipts(&self) -> i64 {
        let count = "SELECT count(*) FROM receipts";
        let store = Connection::open(self.path()).unwrap();
        store.query_row(count, [], |row| row.get(0)).unwrap()
    }
    fn all(&self) -> (i64, Vec<String>) {
        content(&self.path())
    }
}
impl Drop for Written {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn content(path: &Path) -> (i64, Vec<String>) {
    let store = Connection::open(path).unwrap();
    let rows = |sql: &str| -> Vec<String> {
        let mut rows = store.prepare(sql).unwrap();
        let rows = rows.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let mut all = rows("SELECT seq || event_json || digest FROM events ORDER BY seq");
    all.extend(rows("SELECT seq || cutoff_ms || state_json FROM snapshots"));
    all.extend(rows("SELECT seq || from_digest || digest FROM chain_gaps"));
    all.extend(rows("SELECT request_id || outcome_json FROM receipts"));
    let format = store.pragma_query_value(None, "user_version", |row| row.get(0));
    (format.unwrap(), all)
}

fn with_a_snapshot_that_deleted_nothing() -> Written {
    let cleaned = Written::new("snapshot-of", CLEANED_UP);
    let of_26: String = Connection::open(cleaned.path())
        .unwrap()
        .query_row("SELECT state_json FROM snapshots", [], |row| row.get(0))
        .unwrap();
    let written = Written::new("as-it-was", AS_IT_WAS);
    written.run(&format!(
        "INSERT INTO snapshots VALUES (26, '{}', 0, 1000)",
        of_26.replace('\'', "''")
    ));
    written
}

#[test]
fn a_store_of_0_71_0_keeps_what_was_said_in_it() {
    for format in OLDEST_FORMAT..SCHEMA_VERSION {
        for (written, parts) in [
            (with_a_snapshot_that_deleted_nothing(), &["early"][..]),
            (Written::new("cleaned", CLEANED_UP), &["early", "late"]),
        ] {
            written.run(&format!("PRAGMA user_version = {format}"));
            let readable = written.receipts();
            written.run(RECEIPTS_ONLY_HOOKS_OF_0_71_0_ASK_FOR);
            written.run(RECEIPTS_THAT_STAY);
            let mut store = Store::open(&written.path()).unwrap();
            let state = store.state();
            let said: Vec<_> = (state.messages().values().flatten())
                .map(|message| message.text.clone())
                .collect();
            let notes: Vec<_> = (state.notes().values().flatten())
                .map(|note| note.text.clone())
                .collect();
            let decided = serde_json::to_value(state).unwrap()["decisions"].to_string();
            for part in parts {
                assert!(said.contains(&format!("{part}: the parser moved")));
                assert!(notes.contains(&format!("{part}: src/gen.rs is generated")));
                assert!(decided.contains(&format!("{part}: errors stay typed")));
            }
            assert_eq!((said.len(), notes.len()), (parts.len(), parts.len()));
            let sessions: Vec<_> = state.sessions().keys().map(ToString::to_string).collect();
            assert_eq!(sessions.len(), 3 + parts.len(), "{sessions:?}");
            let projects: Vec<_> = state.workspaces().keys().map(ToString::to_string).collect();
            assert_eq!(projects, ["app", "site"]);

            assert_eq!(written.all().0, SCHEMA_VERSION);
            let verdict = chain::verify(&written.path()).unwrap();
            assert_eq!((verdict.ok, verdict.unread_receipts), (true, 2));
            assert_eq!(written.receipts(), readable + 2);
            written.run(
                "UPDATE events SET recorded_at_ms = 1000
                 WHERE seq <= (SELECT max(seq) - 8 FROM events)",
            );
            if parts == ["early"] {
                assert_eq!(state_knows(&store), 150, "more than 0.71.0 kept");
            }
            assert!(store.compact(1).unwrap().events > 0, "a clean-up deletes");
            let before = store.state().clone();
            drop(store);
            let again = Store::open(&written.path()).unwrap();
            assert_eq!(again.state().messages(), before.messages());
            assert_eq!(again.state().notes(), before.notes());
        }
    }
}

fn state_knows(store: &Store) -> usize {
    store.state().activity()["alice"].known.iter().count()
}

#[test]
fn a_store_whose_events_or_snapshot_do_not_fit_is_left_as_it_is() {
    let generation = r#"{"generation":1"#;
    assert!(CLEANED_UP.contains(generation));
    for (name, sql, harm) in [
        (
            "changed",
            AS_IT_WAS,
            "UPDATE events SET event_json = replace(event_json, 'parser', 'lexer')",
        ),
        ("deleted", AS_IT_WAS, "DELETE FROM events WHERE seq = 12"),
        (
            "no-snapshot",
            CLEANED_UP,
            "DELETE FROM snapshots; DELETE FROM events WHERE seq > 28",
        ),
        (
            "unreadable",
            CLEANED_UP,
            "UPDATE snapshots SET state_json = '{}'",
        ),
        (
            "other",
            CLEANED_UP,
            "UPDATE snapshots SET state_json = json_set(state_json, '$.state.generation', 7)",
        ),
    ] {
        let written = Written::new(name, sql);
        written.run(harm);
        let before = written.all();
        let error = Store::open(&written.path()).err().expect(name);
        let error = error.downcast::<DoesNotFit>().expect(name);
        assert_eq!(error.format, 9);
        assert!(!error.to_string().contains(&move_aside(&written.path())));
        assert_eq!(written.all(), before, "{name}");
    }
}

#[test]
fn a_store_that_cannot_be_read_just_now_is_neither_marked_nor_called_unfit() {
    let written = Written::new("interrupted", AS_IT_WAS);
    let mut store = Connection::open(written.path()).unwrap();
    let mut steps = 0;
    let interrupt = move || {
        steps += 1;
        steps > 200
    };
    store.progress_handler(1, Some(interrupt)).unwrap();
    let error = carry_along(&mut store, &written.path(), 9).err().unwrap();
    assert_eq!(error.to_string(), "interrupted");
    assert!(!error.is::<DoesNotFit>());
    drop(store);
    assert_eq!(written.all().0, 9);
}
