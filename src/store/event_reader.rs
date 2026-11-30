//! Committed events read on a connection of their own, for the
//! subscriptions' fan-out (ADR 0043, "Transport"): a subscriber never
//! holds the state owner, and a frame never carries an uncommitted event.

use super::{StoreResult, shown_event};
use crate::protocol::Link;
use langspan_core::{Event, Intent};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// One committed event, as an event page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Committed {
    pub(crate) seq: u64,
    pub(crate) digest: Option<String>,
    pub(crate) event: Event,
}

/// A read-only connection to the store the state owner writes.
pub(crate) struct EventReader {
    connection: Connection,
}

impl EventReader {
    /// Opens `path`, a store the state owner has already opened, read-only.
    pub(crate) fn open(path: &Path) -> StoreResult<Self> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(Duration::from_millis(250))?;
        Ok(Self { connection })
    }

    /// The oldest sequence the log still keeps and the newest committed
    /// one; both 0 for an empty log.
    pub(crate) fn kept(&self) -> StoreResult<(u64, u64)> {
        let (first, head): (i64, i64) = self.connection.query_row(
            "SELECT coalesce(min(seq), 0), coalesce(max(seq), 0) FROM events",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((u64::try_from(first)?, u64::try_from(head)?))
    }

    /// The intent `session_id` last set before `seq`: what an `intent_ended`
    /// event ended, which names only the session. `None` when the log no
    /// longer keeps it.
    pub(crate) fn intent_before(&self, session_id: &str, seq: u64) -> StoreResult<Option<Intent>> {
        let seq = i64::try_from(seq).unwrap_or(i64::MAX);
        let mut statement = self.connection.prepare_cached(
            "SELECT event_json FROM events
             WHERE seq < ?1 AND event_json LIKE '{\"type\":\"intent_set\",%'
               AND json_valid(event_json)
               AND json_extract(event_json, '$.type') = 'intent_set'
               AND json_extract(event_json, '$.intent.session_id') = ?2
             ORDER BY seq DESC LIMIT 1",
        )?;
        let mut rows = statement.query(params![seq, session_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let stored: String = row.get(0)?;
        Ok(match serde_json::from_str::<Event>(&stored)? {
            Event::IntentSet { intent } => Some(intent),
            _ => None,
        })
    }

    /// The chain's link of each event from `first` to `last`.
    pub(crate) fn links(&self, first: u64, last: u64) -> StoreResult<BTreeMap<u64, Link>> {
        super::chain::links(&self.connection, first, last)
    }

    /// At most `limit` events after `after`, oldest first.
    pub(crate) fn after(&self, after: u64, limit: u32) -> StoreResult<Vec<Committed>> {
        let after = i64::try_from(after).unwrap_or(i64::MAX);
        let mut statement = self.connection.prepare_cached(
            "SELECT seq, digest, event_json FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        )?;
        let mut rows = statement.query(params![after, limit])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let stored: String = row.get(2)?;
            let (event, _) = shown_event(serde_json::from_str(&stored)?, stored)?;
            events.push(Committed {
                seq: u64::try_from(seq)?,
                digest: row.get(1)?,
                event,
            });
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use langspan_core::Command;

    /// A real store file: the reader must see what the owner committed, and
    /// only that, through SQLite's own snapshot rules.
    #[test]
    fn the_reader_sees_committed_events_in_order_with_their_digests() {
        let dir = std::env::temp_dir().join(format!("ls-event-reader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.sqlite3");
        let mut store = Store::open(&path).unwrap();
        let reader = EventReader::open(&path).unwrap();
        let (first, head) = reader.kept().unwrap();
        assert_eq!(first, 1);
        assert!(head >= 2, "booted and clock_anchored");
        let register = Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/work/app".into(),
        };
        store.execute("r-1", &register, &register, 1000).unwrap();
        let events = reader.after(head, 10).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].seq, head + 1);
        assert!(matches!(events[0].event, Event::WorkspaceRegistered { .. }));
        assert_eq!(events[0].digest.as_ref().map(String::len), Some(64));
        assert_eq!(reader.after(0, 1).unwrap()[0].seq, 1);
        // Both closed first: Windows refuses to delete an open file.
        drop((reader, store));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
