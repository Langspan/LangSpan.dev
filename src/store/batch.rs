//! One SQLite transaction across a connection's requests (issue #963).
//!
//! A batched connection opens the SQLite transaction lazily on its first
//! write, so a read-only or no-op sequence commits nothing. Each step runs
//! under a savepoint so a failed insert leaves no partial rows; the whole
//! transaction commits once on clean close or rolls back on disconnect,
//! timeout or crash.

use super::{Store, StoreResult, TAP_LIMIT, chain};
use langspan_core::{Command, Event, Outcome, State};
use rusqlite::{Connection, params};

/// Uncommitted state held while one connection's batch is open.
pub(super) struct BatchState {
    saved_state: State,
    /// The chained digest before the batch started, when the log was chained.
    saved_head: Option<String>,
    /// Filtered events staged during the batch; published into `Store::tap`
    /// only after SQLite commits.
    staged_tap: Vec<Event>,
    /// Whether `BEGIN IMMEDIATE` has been issued for this batch.
    in_sqlite_tx: bool,
}

/// Inserts `events`, optional `receipt` and optional `snapshot` on `conn`,
/// advancing `head` for each event. Shared between single-request transactions
/// and batched savepoints so both write identical rows.
pub(super) fn write_rows(
    conn: &Connection,
    events: &[Event],
    receipt: Option<(&str, &Command, &Outcome)>,
    snapshot: Option<(&str, &str, &str)>,
    recorded_at: i64,
    head: &mut Option<String>,
) -> StoreResult<()> {
    for event in events {
        let json = serde_json::to_string(event)?;
        *head = head.take().map(|prev| chain::link(&prev, &json));
        conn.execute(
            "INSERT INTO events(event_json, recorded_at_ms, digest) VALUES (?1, ?2, ?3)",
            params![json, recorded_at, head.as_deref()],
        )?;
        // The last scan was of the old checkout: the next scan of the
        // new root starts a fresh baseline, so files that differ between
        // the two checkouts are not reported as changes.
        if let Event::WorkspaceMoved {
            workspace: langspan_core::Workspace { workspace_id, .. },
            ..
        }
        | Event::WorkspaceRemoved { workspace_id } = event
        {
            conn.execute(
                "DELETE FROM git_snapshots WHERE workspace_id = ?1",
                [workspace_id],
            )?;
        }
    }
    if let Some((request_id, command, outcome)) = receipt {
        conn.execute(
            "INSERT INTO receipts(request_id, command_json, outcome_json, recorded_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                request_id,
                serde_json::to_string(command)?,
                serde_json::to_string(outcome)?,
                recorded_at,
            ],
        )?;
    }
    if let Some((workspace_id, snapshot_json, summary_json)) = snapshot {
        conn.execute(
            "INSERT INTO git_snapshots(workspace_id,snapshot_json,summary_json) VALUES (?1,?2,?3)
             ON CONFLICT(workspace_id) DO UPDATE SET snapshot_json=excluded.snapshot_json,summary_json=excluded.summary_json",
            params![workspace_id, snapshot_json, summary_json],
        )?;
    }
    Ok(())
}

impl Store {
    /// Total SQLite write transactions committed by this store since it opened
    /// (including the boot transaction).
    #[cfg(test)]
    pub(crate) fn commits(&self) -> u64 {
        self.commits
    }

    /// Whether a connection-scoped batch is currently open on this store.
    pub(crate) fn in_batch(&self) -> bool {
        self.batch.is_some()
    }

    /// Starts a connection-scoped batch. No SQLite write transaction begins
    /// until a request in the batch actually writes rows.
    pub(crate) fn begin_batch(&mut self) -> StoreResult<()> {
        if self.batch.is_some() {
            return Err("a store batch is already open".into());
        }
        self.batch = Some(BatchState {
            saved_state: self.state.clone(),
            saved_head: self.head.chained().map(str::to_owned),
            staged_tap: Vec::new(),
            in_sqlite_tx: false,
        });
        Ok(())
    }

    /// Appends one step's rows to the active batch inside a savepoint.
    pub(super) fn write_batch_step(
        &mut self,
        events: &[Event],
        receipt: Option<(&str, &Command, &Outcome)>,
        snapshot: Option<(&str, &str, &str)>,
        recorded_at: i64,
        next_state: State,
    ) -> StoreResult<()> {
        if events.is_empty() && receipt.is_none() && snapshot.is_none() {
            return Ok(());
        }
        let Some(batch) = self.batch.as_mut() else {
            return Err("no store batch is open".into());
        };
        if !batch.in_sqlite_tx {
            self.connection.execute_batch("BEGIN IMMEDIATE")?;
            batch.in_sqlite_tx = true;
        }
        let mut head = self.head.chained().map(str::to_owned);
        self.connection
            .execute_batch("SAVEPOINT langspan_batch_step")?;
        if let Err(error) = write_rows(
            &self.connection,
            events,
            receipt,
            snapshot,
            recorded_at,
            &mut head,
        ) {
            let _ = self.connection.execute_batch(
                "ROLLBACK TO SAVEPOINT langspan_batch_step; RELEASE SAVEPOINT langspan_batch_step",
            );
            return Err(error);
        }
        self.connection
            .execute_batch("RELEASE SAVEPOINT langspan_batch_step")?;
        self.state = next_state;
        if let Some(head) = head {
            self.head = chain::Head::Chained(head);
        }
        if let Some(tap) = &self.tap {
            let keep = tap.keep;
            let room = TAP_LIMIT.saturating_sub(batch.staged_tap.len());
            batch.staged_tap.extend(
                events
                    .iter()
                    .filter(|event| keep(event))
                    .take(room)
                    .cloned(),
            );
        }
        Ok(())
    }

    /// Commits the active batch once if any step wrote to SQLite, returning
    /// the number of SQLite commits performed (`0` or `1`). On a commit error,
    /// rolls back SQLite and restores the pre-batch in-memory state.
    pub(crate) fn commit_batch(&mut self) -> StoreResult<u64> {
        let Some(batch) = self.batch.take() else {
            return Ok(0);
        };
        if !batch.in_sqlite_tx {
            return Ok(0);
        }
        if let Err(error) = self.connection.execute_batch("COMMIT") {
            let _ = self.connection.execute_batch("ROLLBACK");
            self.state = batch.saved_state;
            if let Some(head) = batch.saved_head {
                self.head = chain::Head::Chained(head);
            }
            return Err(error.into());
        }
        self.commits += 1;
        if let Some(tap) = &mut self.tap {
            let room = TAP_LIMIT.saturating_sub(tap.events.len());
            tap.events.extend(batch.staged_tap.into_iter().take(room));
        }
        Ok(1)
    }

    /// Rolls back the active batch and restores the pre-batch in-memory state.
    pub(crate) fn rollback_batch(&mut self) {
        let Some(batch) = self.batch.take() else {
            return;
        };
        if batch.in_sqlite_tx {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
        self.state = batch.saved_state;
        if let Some(head) = batch.saved_head {
            self.head = chain::Head::Chained(head);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::wall_now_ms;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_store() -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!(
            "ls-store-batch-{}-{}-{}",
            std::process::id(),
            wall_now_ms(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("state.sqlite3")).unwrap();
        (dir, store)
    }

    #[test]
    fn a_multi_request_batch_commits_once_and_replays_every_receipt_after_reopen() {
        let (dir, mut store) = temp_store();
        let before = store.commits();
        store.begin_batch().unwrap();
        let ws = Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/work/app".into(),
        };
        let sess = Command::SessionRegister {
            session_id: "claude.s1".into(),
            workspace_id: "app".into(),
            parent: None,
            headless: false,
        };
        let note = Command::Remember {
            workspace_id: "app".into(),
            author: None,
            text: "keep one commit".into(),
            paths: Vec::new(),
            symbol: None,
            tags: Vec::new(),
        };
        let r1 = store.execute("req-ws", &ws, &ws, 1000).unwrap();
        let r2 = store.execute("req-sess", &sess, &sess, 1001).unwrap();
        let r3 = store.execute("req-note", &note, &note, 1002).unwrap();
        // Nothing has committed yet.
        assert_eq!(store.commits(), before);
        assert_eq!(store.commit_batch().unwrap(), 1);
        assert_eq!(store.commits(), before + 1);
        drop(store);

        let mut reopened = Store::open(&dir.join("state.sqlite3")).unwrap();
        let p1 = reopened.execute("req-ws", &ws, &ws, 2000).unwrap();
        let p2 = reopened.execute("req-sess", &sess, &sess, 2001).unwrap();
        let p3 = reopened.execute("req-note", &note, &note, 2002).unwrap();
        assert!(p1.replayed && p2.replayed && p3.replayed);
        assert_eq!(p1.outcome, r1.outcome);
        assert_eq!(p2.outcome, r2.outcome);
        assert_eq!(p3.outcome, r3.outcome);
        drop(reopened);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_read_only_batch_causes_zero_commits() {
        let (dir, mut store) = temp_store();
        let before = store.commits();
        store.begin_batch().unwrap();
        let status = Command::Status;
        let _ = store.execute("read-1", &status, &status, 1000).unwrap();
        let _ = store.execute("read-2", &status, &status, 1001).unwrap();
        assert_eq!(store.commit_batch().unwrap(), 0);
        assert_eq!(store.commits(), before);
        drop(store);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rolling_back_a_batch_leaves_no_events_receipts_or_in_memory_state() {
        let (dir, mut store) = temp_store();
        let before = store.commits();
        store.tap(|_| true);
        store.begin_batch().unwrap();
        let ws = Command::WorkspaceRegister {
            workspace_id: "app".into(),
            root: "/work/app".into(),
        };
        let sess = Command::SessionRegister {
            session_id: "claude.s1".into(),
            workspace_id: "app".into(),
            parent: None,
            headless: false,
        };
        store.execute("req-ws", &ws, &ws, 1000).unwrap();
        store.execute("req-sess", &sess, &sess, 1001).unwrap();
        assert!(store.state().workspaces.contains_key("app"));
        store.rollback_batch();
        assert_eq!(store.commits(), before);
        assert!(!store.state().workspaces.contains_key("app"));
        assert!(!store.state().sessions.contains_key("claude.s1"));
        assert!(store.take_tapped().is_empty());
        assert!(store.replay("req-ws", &ws, 2000).unwrap().is_none());
        assert!(store.replay("req-sess", &sess, 2000).unwrap().is_none());
        drop(store);

        let reopened = Store::open(&dir.join("state.sqlite3")).unwrap();
        assert!(!reopened.state().workspaces.contains_key("app"));
        drop(reopened);
        fs::remove_dir_all(&dir).unwrap();
    }
}
