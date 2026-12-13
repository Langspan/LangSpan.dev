//! A report read on a connection of its own (issue #581), so a report of
//! a long history never holds the state owner while an admission waits.

use super::sql::ANCHOR_LOOKUP;
use super::{Store, StoreResult, anchored_now_ms};
use langspan_core::{ClockAnchor, Event, Outcome, REPORT_HISTORY_EVENTS, TODAY_EVENTS};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::path::Path;
use std::time::Duration;

/// A read-only connection to the store the state owner writes. In WAL
/// mode its reads see one committed snapshot and never block a write.
pub struct ReportReader {
    connection: Connection,
    anchor: Option<ClockAnchor>,
    #[cfg(all(unix, debug_assertions))]
    gate: Option<std::path::PathBuf>,
}

impl ReportReader {
    /// Opens `path`, a store the state owner has already opened, read-only.
    pub fn open(path: &Path) -> StoreResult<Self> {
        if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
            return Err(format!(
                "refusing to open symbolic link {} as the coordination store",
                path.display()
            )
            .into());
        }
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(Duration::from_millis(250))?;
        let newest: Option<String> = connection
            .query_row(ANCHOR_LOOKUP, [i64::MAX], |row| row.get(0))
            .optional()?;
        let anchor = match newest
            .map(|json| serde_json::from_str::<Event>(&json))
            .transpose()?
        {
            Some(Event::ClockAnchored { anchor }) => Some(anchor),
            _ => None,
        };
        Ok(Self {
            connection,
            anchor,
            #[cfg(all(unix, debug_assertions))]
            gate: super::fixture_gate::configured(
                path,
                "LANGSPAN_TEST_REPORT_GATE",
                "report-reading",
            ),
        })
    }

    /// The report the owner's [`Store::report`] would give, from one
    /// snapshot of the log. Refusals that need the state are the owner's,
    /// asked first with `Store::report_refused` at `asked_ms`. The window
    /// ends once the snapshot is open, never before `asked_ms`: a report
    /// that waited behind another reads the writes committed meanwhile,
    /// and its counts and refusal outcomes must both include them.
    pub fn report(
        &mut self,
        workspace_id: &str,
        from_ms: u64,
        asked_ms: u64,
    ) -> StoreResult<Outcome> {
        let read = self.connection.transaction()?;
        // A deferred transaction takes its snapshot at its first read.
        let snapshot_seq: i64 =
            read.query_row("SELECT coalesce(max(seq), 0) FROM snapshots", [], |row| {
                row.get(0)
            })?;
        let wall_ms = asked_ms.max(anchored_now_ms(self.anchor));
        #[cfg(all(unix, debug_assertions))]
        if let Some(gate) = self.gate.take() {
            super::fixture_gate::wait(&gate, Duration::from_secs(10))?;
        }
        Store::read_report(
            &read,
            u64::try_from(snapshot_seq)?,
            (TODAY_EVENTS, REPORT_HISTORY_EVENTS),
            workspace_id,
            from_ms,
            wall_ms,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::wall_now_ms;

    #[test]
    fn report_reader_enforces_read_only_and_refuses_symlinks() {
        let dir = std::env::temp_dir().join(format!("ls-report-reader-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.sqlite3");
        let store = Store::open(&path).unwrap();
        let reader = ReportReader::open(&path).unwrap();
        for sql in [
            "INSERT INTO events(event_json) VALUES ('{}')",
            "DELETE FROM events",
            "CREATE TABLE rogue (id INTEGER)",
        ] {
            let err = reader.connection.execute(sql, []).unwrap_err();
            assert_eq!(
                err.sqlite_error_code(),
                Some(rusqlite::ErrorCode::ReadOnly),
                "ReportReader must enforce SQLITE_OPEN_READ_ONLY for {sql}: {err}"
            );
        }
        #[cfg(unix)]
        {
            let link = dir.join("link.sqlite3");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(ReportReader::open(&link).is_err());
        }
        drop((reader, store));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_report_reads_a_write_placed_after_a_stall_at_open() {
        const AHEAD_MS: u64 = 60 * 60 * 1000;
        let dir = std::env::temp_dir().join(format!(
            "ls-report-reader-anchor-{}-{}",
            std::process::id(),
            wall_now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.sqlite3");
        let mut store =
            Store::open_with_wall_clock(&path, Box::new(|| wall_now_ms() + AHEAD_MS)).unwrap();
        let mut reader = ReportReader::open(&path).unwrap();
        let asked_ms = wall_now_ms();
        let alice = "claude-code.alice";
        for (id, command) in [
            (
                "w",
                langspan_core::Command::WorkspaceRegister {
                    workspace_id: "work".into(),
                    root: "/repos/work".into(),
                },
            ),
            (
                "s",
                langspan_core::Command::SessionRegister {
                    session_id: alice.into(),
                    workspace_id: "work".into(),
                    parent: None,
                    headless: false,
                },
            ),
            (
                "read",
                langspan_core::Command::ObserveSource {
                    session_id: alice.into(),
                    files: vec![langspan_core::ObservedFile {
                        path: "src/lib.rs".into(),
                        state: langspan_core::FileState::Missing,
                    }],
                    origin: langspan_core::SourceOrigin::Read,
                },
            ),
        ] {
            let now = crate::time::clock::BootMs::now().as_millis();
            let outcome = store.execute(id, &command, &command, now).unwrap().outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        }
        let outcome = reader.report("work", 0, asked_ms).unwrap();
        drop((reader, store));
        let _ = std::fs::remove_dir_all(&dir);
        let Outcome::Report { report } = outcome else {
            panic!("{outcome:?}");
        };
        let reads = report
            .sessions
            .iter()
            .find(|row| row.session_id == alice)
            .map(|row| row.counts.reads_reported);
        assert_eq!(reads, Some(1), "{report:#?}");
    }
}
