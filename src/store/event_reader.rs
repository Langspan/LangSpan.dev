//! Read-only committed event reader for subscription fan-out (ADR 0043).

use super::messages::{find_sent, retracted_after};
use super::{StoreResult, shown_event};
use crate::protocol::Link;
use langspan_core::{Event, Intent, Message};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{collections::BTreeMap, path::Path, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Committed {
    pub(crate) seq: u64,
    pub(crate) digest: Option<String>,
    pub(crate) event: Event,
}

pub(crate) struct EventReader {
    connection: Connection,
}

impl EventReader {
    pub(crate) fn open(path: &Path) -> StoreResult<Self> {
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
        #[cfg(test)]
        let connection = super::work::counted(connection, path);
        connection.busy_timeout(Duration::from_millis(250))?;
        Ok(Self { connection })
    }

    /// First sequence with every later event kept, and the newest (`(0, 0)` when empty).
    pub(crate) fn kept(&self) -> StoreResult<(u64, u64)> {
        let (first, head): (i64, i64) = self.connection.query_row(
            "SELECT max(coalesce(min(seq), 0),
                        coalesce((SELECT max(seq) + 1 FROM snapshots WHERE cutoff_ms > 0), 0)),
                    coalesce(max(seq), 0) FROM events",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((u64::try_from(first)?, u64::try_from(head)?))
    }

    /// Last intent `session_id` set before `seq`, or `None` if no longer kept.
    pub(crate) fn intent_before(&self, session_id: &str, seq: u64) -> StoreResult<Option<Intent>> {
        let stored: Option<String> = self
            .connection
            .prepare_cached(
                "SELECT event_json FROM events
                 WHERE seq < ?1 AND event_json LIKE '{\"type\":\"intent_set\",%'
                   AND json_valid(event_json)
                   AND json_extract(event_json, '$.type') = 'intent_set'
                   AND json_extract(event_json, '$.intent.session_id') = ?2
                 ORDER BY seq DESC LIMIT 1",
            )?
            .query_row(
                params![i64::try_from(seq).unwrap_or(i64::MAX), session_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(
            match stored.as_deref().map(serde_json::from_str).transpose()? {
                Some(Event::IntentSet { intent }) => Some(intent),
                _ => None,
            },
        )
    }

    /// The messages sent to `session_id` in the workspace that the log still
    /// keeps and nobody withdrew, oldest first.
    pub(crate) fn messages_to(
        &self,
        workspace_id: &str,
        session_id: &str,
    ) -> StoreResult<Vec<Message>> {
        let to = ("$.message.to.session_id", Some(session_id));
        let mut sent = Vec::new();
        find_sent(&self.connection, workspace_id, to, |seq, message| {
            let id = &message.message_id;
            if !retracted_after(&self.connection, seq, workspace_id, id)? {
                sent.push(message);
            }
            Ok(None::<()>)
        })?;
        sent.reverse();
        Ok(sent)
    }

    /// The chain links of the events from `first` to `last`, read as one. An
    /// event a compaction deleted since has none.
    pub(crate) fn links(&self, first: u64, last: u64) -> StoreResult<BTreeMap<u64, Link>> {
        super::chain::links(&*self.connection.unchecked_transaction()?, first, last)
    }

    /// Up to `limit` events after `after`, with their chain links when
    /// `chained`: read as one, since a compaction may be deleting them.
    pub(crate) fn page(
        &self,
        after: u64,
        limit: u32,
        chained: bool,
    ) -> StoreResult<(Vec<Committed>, BTreeMap<u64, Link>)> {
        let as_one = self.connection.unchecked_transaction()?;
        let events = self.after(after, limit)?;
        let links = match (chained, events.first(), events.last()) {
            (true, Some(first), Some(last)) => super::chain::links(&as_one, first.seq, last.seq)?,
            _ => BTreeMap::new(),
        };
        Ok((events, links))
    }

    pub(crate) fn after(&self, after: u64, limit: u32) -> StoreResult<Vec<Committed>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT seq, digest, event_json FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        )?;
        let mut rows = statement.query(params![i64::try_from(after).unwrap_or(i64::MAX), limit])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let stored: String = row.get(2)?;
            let (event, _) = shown_event(serde_json::from_str(&stored)?, stored)?;
            events.push(Committed {
                seq: u64::try_from(row.get::<_, i64>(0)?)?,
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
        for sql in [
            "INSERT INTO events(event_json) VALUES ('{}')",
            "DELETE FROM events",
            "CREATE TABLE rogue (id INTEGER)",
        ] {
            let err = reader.connection.execute(sql, []).unwrap_err();
            assert_eq!(
                err.sqlite_error_code(),
                Some(rusqlite::ErrorCode::ReadOnly),
                "EventReader must enforce SQLITE_OPEN_READ_ONLY for {sql}: {err}"
            );
        }
        #[cfg(unix)]
        {
            let link = dir.join("link.sqlite3");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(EventReader::open(&link).is_err());
        }
        drop((reader, store));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
