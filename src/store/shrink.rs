//! Giving the disk space of deleted rows back to the file system.
//!
//! A new store returns pages in steps. SQLite turns that on for an older one
//! only in a new file, so [`copy`] writes one beside the live store.

use super::{Store, StoreResult, chain, connect};
use rusqlite::{Connection, OpenFlags};
use std::{
    io,
    path::{Path, PathBuf},
};

const INCREMENTAL: i64 = 2;
const ONE_FREE_PAGE_IN: i64 = 5;
const STEP_PAGES: i64 = 16;
const FREE_BYTES_WORTH_A_COPY: i64 = 64 * 1024 * 1024;
const ROWS_LEFT_FOR_THE_OWNER: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Space {
    Enough,
    More,
    Copy,
}

fn copy_path(store: &Path) -> PathBuf {
    store.with_extension("smaller")
}

fn number(connection: &Connection, pragma: &str) -> StoreResult<i64> {
    Ok(connection.pragma_query_value(None, pragma, |row| row.get(0))?)
}

/// No row but the snapshots' may be deleted or changed while it runs.
pub(crate) fn copy<File>(
    path: &Path,
    create: impl FnOnce(&Path) -> io::Result<File>,
) -> StoreResult<PathBuf> {
    let to = copy_path(path);
    match std::fs::remove_file(&to) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => drop(create(&to)?),
    }
    if let Err(error) = fill(path, &to) {
        let _ = std::fs::remove_file(&to);
        return Err(error);
    }
    Ok(to)
}

fn fill(path: &Path, to: &Path) -> StoreResult<()> {
    {
        let live = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        live.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        live.execute(
            "VACUUM INTO ?1",
            [to.to_str().ok_or("the path is not UTF-8")?],
        )?;
    }
    while add_new_rows(to, path)? > ROWS_LEFT_FOR_THE_OWNER {}
    if !chain::verify(to)?.ok {
        return Err("the event chain does not check; the file is left as it is".into());
    }
    Ok(())
}

fn add_new_rows(copy: &Path, store: &Path) -> StoreResult<usize> {
    let connection = Connection::open(copy)?;
    connection.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")?;
    connection.execute(
        "ATTACH ?1 AS live",
        [store.to_str().ok_or("the path is not UTF-8")?],
    )?;
    let transaction = connection.unchecked_transaction()?;
    let events = transaction.execute(
        "INSERT INTO main.events(seq, event_json, recorded_at_ms, digest)
         SELECT seq, event_json, recorded_at_ms, digest FROM live.events
         WHERE seq > (SELECT coalesce(max(seq), 0) FROM main.events)",
        [],
    )?;
    let receipts = transaction.execute(
        "INSERT INTO main.receipts(rowid, request_id, command_json, outcome_json, recorded_at_ms,
                                   prepared_json, before_seq, decided_at_ms, event_count)
         SELECT rowid, request_id, command_json, outcome_json, recorded_at_ms,
                prepared_json, before_seq, decided_at_ms, event_count FROM live.receipts
         WHERE rowid > (SELECT coalesce(max(rowid), 0) FROM main.receipts)",
        [],
    )?;
    transaction.execute_batch(
        "DELETE FROM main.snapshots WHERE seq NOT IN (SELECT seq FROM live.snapshots);
         INSERT OR IGNORE INTO main.snapshots SELECT * FROM live.snapshots;
         DELETE FROM main.git_snapshots AS old WHERE NOT EXISTS (
             SELECT 1 FROM live.git_snapshots AS new WHERE new.workspace_id = old.workspace_id
               AND new.summary_json = old.summary_json AND new.snapshot_json = old.snapshot_json);
         INSERT OR IGNORE INTO main.git_snapshots SELECT * FROM live.git_snapshots;",
    )?;
    transaction.commit()?;
    Ok(events + receipts)
}

impl Store {
    pub(crate) fn give_space_back(&self) -> StoreResult<Space> {
        let free = number(&self.connection, "freelist_count")?;
        let pages = number(&self.connection, "page_count")?;
        if number(&self.connection, "auto_vacuum")? != INCREMENTAL {
            let bytes = free * number(&self.connection, "page_size")?;
            let worth = bytes >= FREE_BYTES_WORTH_A_COPY && free * 2 >= pages;
            return Ok(if worth { Space::Copy } else { Space::Enough });
        }
        if free * ONE_FREE_PAGE_IN <= pages {
            return Ok(Space::Enough);
        }
        self.connection
            .execute_batch(&format!("PRAGMA incremental_vacuum({STEP_PAGES})"))?;
        Ok(Space::More)
    }

    /// `false`, with nothing changed, while another process reads the store:
    /// SQLite leaves WAL mode only when nobody else has it open.
    pub(crate) fn take_copy(
        &mut self,
        path: &Path,
        replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> StoreResult<bool> {
        let copy = copy_path(path);
        add_new_rows(&copy, path)?;
        self.connection.busy_timeout(std::time::Duration::ZERO)?;
        let alone = self
            .connection
            .query_row("PRAGMA journal_mode = DELETE", [], |row| {
                row.get::<_, String>(0)
            })
            .is_ok_and(|mode| mode == "delete");
        if !alone {
            self.connection.busy_timeout(super::BUSY)?;
            return Ok(false);
        }
        self.connection = Connection::open_in_memory()?;
        let moved = replace(&copy, path);
        self.connection = connect(path)?;
        moved?;
        Ok(true)
    }
}
