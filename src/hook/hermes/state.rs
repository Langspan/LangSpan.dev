//! The directory a Hermes session works in, read from the profile's
//! `state.db` ([ADR 0053](../../../docs/adr/0053-hermes-agent-adapter.md),
//! issue #719).
//!
//! The host runs every hook in its gateway process, so an event's `cwd` is
//! the gateway's directory, not the session's. The host stores the
//! session's directory in the `sessions` table of `$HERMES_HOME/state.db`
//! (default `~/.hermes/state.db`), keyed by the session ID the events carry.
//! This reads that one column, read-only, with a short busy wait, and
//! answers nothing when the file, the table or the row is missing: the
//! caller then gives no decision. It never writes the host's database.

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{path::PathBuf, time::Duration};

/// How long to wait for the host's own write lock; the hook has 5 seconds.
const BUSY: Duration = Duration::from_millis(500);
/// A directory longer than this is not a directory worth trusting.
const MAX_DIRECTORY: usize = 4096;

/// Why a session has no directory: what failed, for the hook's log line.
#[derive(Debug)]
pub(super) struct Unplaced(pub(super) String);

impl std::fmt::Display for Unplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The profile directory: `HERMES_HOME`, else `~/.hermes`.
fn profile() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    set("HERMES_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".hermes")))
}

/// The session's recorded directory, or why there is none.
pub(super) fn session_directory(session: &str) -> Result<String, Unplaced> {
    let profile = profile()
        .ok_or_else(|| Unplaced("no HERMES_HOME or HOME to find the Hermes profile".into()))?;
    directory_in(&profile.join("state.db"), session)
}

fn directory_in(database: &std::path::Path, session: &str) -> Result<String, Unplaced> {
    let connection = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| Unplaced(format!("cannot open {}: {error}", database.display())))?;
    connection.busy_timeout(BUSY).map_err(|error| {
        Unplaced(format!(
            "cannot set the busy wait on {}: {error}",
            database.display()
        ))
    })?;
    let found: Option<Option<String>> = connection
        .query_row("SELECT cwd FROM sessions WHERE id = ?1", [session], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|error| {
            Unplaced(format!(
                "cannot read sessions in {}: {error}",
                database.display()
            ))
        })?;
    found
        .flatten()
        .filter(|cwd| !cwd.is_empty() && cwd.len() <= MAX_DIRECTORY)
        .ok_or_else(|| Unplaced("the session has no directory in the Hermes state.db".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A real SQLite file shaped like the host's `sessions` table: the file
    /// format and the read-only open are what is verified.
    fn database(rows: &[(&str, Option<&str>)]) -> PathBuf {
        let path = scratch().join("state.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT, git_repo_root TEXT);",
            )
            .unwrap();
        for (id, cwd) in rows {
            connection
                .execute("INSERT INTO sessions (id, cwd) VALUES (?1, ?2)", (id, cwd))
                .unwrap();
        }
        path
    }

    fn scratch() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        scratch_with(&NEXT)
    }

    fn scratch_with(next: &AtomicUsize) -> PathBuf {
        loop {
            let dir = std::env::temp_dir().join(format!(
                "ls-hermes-state-{}-{}",
                std::process::id(),
                next.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => return dir,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create {}: {error}", dir.display()),
            }
        }
    }

    #[test]
    fn a_reused_process_id_still_gets_a_fresh_database_directory() {
        let first = scratch_with(&AtomicUsize::new(0));
        let second = scratch_with(&AtomicUsize::new(0));
        assert_ne!(first, second);
        std::fs::remove_dir(first).unwrap();
        std::fs::remove_dir(second).unwrap();
    }

    #[test]
    fn the_row_of_the_sessions_id_gives_its_directory() {
        let path = database(&[("a", Some("/one")), ("b", Some("/two"))]);
        assert_eq!(directory_in(&path, "b").unwrap(), "/two");
    }

    #[test]
    fn a_missing_file_row_or_directory_gives_none() {
        let path = database(&[("a", Some("/one")), ("n", None), ("e", Some(""))]);
        for session in ["zz", "n", "e"] {
            assert!(directory_in(&path, session).is_err(), "{session}");
        }
        assert!(directory_in(&path.with_file_name("absent.db"), "a").is_err());
    }

    #[test]
    fn a_database_without_the_table_gives_none_and_is_not_written() {
        let path = scratch().join("state.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE other (x)")
            .unwrap();
        assert!(directory_in(&path, "a").is_err());
    }
}

#[cfg(test)]
#[path = "../../../tests/properties/hosts_hermes.rs"]
mod properties;
