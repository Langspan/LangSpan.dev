//! The event log's hash chain (roadmap J9, issue #91).
//!
//! Each event row's `digest` is the SHA-256, in lowercase hex, of the
//! previous row's digest in hex followed by this row's `event_json`, so
//! `printf '%s%s' PREV JSON | shasum -a 256` recomputes it. The first row
//! chains from [`GENESIS`]. A compaction that deletes rows records, in
//! `chain_gaps`, the digest of the last row of each run it deleted, keyed by
//! that row's sequence, so the rows it keeps still check, and the digest of
//! the row the run followed (`from`), so a kept row deleted later before the
//! gap still breaks the chain. The chain shows that the log changed after a
//! person wrote its head down; it does not stop the owner's account from
//! changing it, and `chain_gaps` itself is outside it.

use super::StoreResult;
use crate::{ids::sha256, protocol::Link};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

/// The digest the first chained row chains from.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// The digest of a row holding `event_json` after a row whose digest is `previous`.
pub fn link(previous: &str, event_json: &str) -> String {
    sha256::hex(&sha256::digest(
        &[previous.as_bytes(), event_json.as_bytes()].concat(),
    ))
}

/// What `events verify` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Verdict {
    pub ok: bool,
    /// Rows that checked, before the first that did not.
    pub events: u64,
    /// The digest the next event chains from; `None` when the chain broke.
    pub head: Option<String>,
    /// The first sequence whose digest is missing or wrong.
    pub broken_at: Option<u64>,
    /// Receipts this build cannot read: a repeat of their request is refused.
    pub unread_receipts: u64,
}

impl Verdict {
    pub fn text(&self) -> String {
        let said = match (&self.head, self.broken_at) {
            (Some(head), _) => format!("ok: {} events, head {head}", self.events),
            (None, Some(seq)) => format!(
                "broken at event {seq}: its digest does not match the events before it ({} events before it checked)",
                self.events
            ),
            (None, None) => "broken".into(),
        };
        match self.unread_receipts {
            0 => said,
            some => format!("{said}; {some} receipts this build cannot read"),
        }
    }
}

fn verdict(events: u64, head: Option<String>, broken_at: Option<u64>) -> Verdict {
    Verdict {
        ok: head.is_some(),
        events,
        head,
        broken_at,
        unread_receipts: 0,
    }
}

/// The rows a compaction deleted, ending at the row whose sequence keys it.
struct Gap {
    /// The digest of the kept row the run followed, or [`GENESIS`].
    from: String,
    /// The digest of the run's last row: the next kept row chains from it.
    digest: String,
}

/// The greatest gap recorded after `after` and before `before`: the run of
/// rows deleted, possibly over several compactions, between two kept rows.
fn gap(gaps: &BTreeMap<u64, Gap>, after: u64, before: u64) -> Option<(u64, &Gap)> {
    gaps.range(after.saturating_add(1)..before)
        .next_back()
        .map(|(seq, gap)| (*seq, gap))
}

/// What the row after `after` chains from, given `head`, the digest of the
/// row at `after`; `None` when a gap between them did not follow that row,
/// which is a kept row deleted after the compaction.
fn previous<'a>(
    gaps: &'a BTreeMap<u64, Gap>,
    after: u64,
    before: u64,
    head: &'a str,
) -> Option<&'a str> {
    match gap(gaps, after, before) {
        Some((_, gap)) if gap.from == head => Some(&gap.digest),
        Some(_) => None,
        None => Some(head),
    }
}

fn gaps(connection: &Connection) -> StoreResult<BTreeMap<u64, Gap>> {
    let mut statement = connection.prepare("SELECT seq, from_digest, digest FROM chain_gaps")?;
    let mut out = BTreeMap::new();
    for row in statement.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?))
    })? {
        let (seq, from, digest) = row?;
        out.insert(u64::try_from(seq)?, Gap { from, digest });
    }
    Ok(out)
}

/// The digest the next event chains from, read from the newest row alone, so
/// opening a store of any size reads no other row.
pub(super) fn start(connection: &Connection) -> StoreResult<String> {
    let newest: Option<(i64, String)> = connection
        .query_row(
            "SELECT seq, digest FROM events ORDER BY seq DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (seq, digest) = newest.unwrap_or_else(|| (0, GENESIS.to_string()));
    Ok(tail(&gaps(connection)?, u64::try_from(seq)?, digest))
}

pub(crate) fn read_links(path: &Path, first: u64, last: u64) -> StoreResult<BTreeMap<u64, Link>> {
    read_only(path, |store| {
        links(&*store.unchecked_transaction()?, first, last)
    })
}

/// The link of each row from `first` to `last`, each chaining from the row
/// before it, or from a gap a compaction left.
fn links(connection: &Connection, first: u64, last: u64) -> StoreResult<BTreeMap<u64, Link>> {
    let (first, last) = (
        i64::try_from(first).unwrap_or(i64::MAX),
        i64::try_from(last).unwrap_or(i64::MAX),
    );
    let gaps = gaps(connection)?;
    let before: Option<(i64, String)> = connection
        .query_row(
            "SELECT seq, digest FROM events WHERE seq < ?1 ORDER BY seq DESC LIMIT 1",
            [first],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (mut after, mut head) = match before {
        Some((seq, digest)) => (u64::try_from(seq)?, digest),
        None => (0, GENESIS.to_string()),
    };
    let mut statement = connection.prepare_cached(
        "SELECT seq, event_json, digest FROM events WHERE seq >= ?1 AND seq <= ?2 ORDER BY seq",
    )?;
    let mut rows = statement.query(params![first, last])?;
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let seq = u64::try_from(row.get::<_, i64>(0)?)?;
        let stored: String = row.get(1)?;
        let digest: String = row.get(2)?;
        let prev_digest = match gap(&gaps, after, seq) {
            Some((_, gap)) => gap.digest.clone(),
            None => head,
        };
        out.insert(
            seq,
            Link {
                prev_digest,
                digest: digest.clone(),
                stored,
            },
        );
        (after, head) = (seq, digest);
    }
    Ok(out)
}

/// The head after the row at `after` whose digest is `head`: a compaction
/// that deleted the rows after it leaves the digest of the run's last row.
fn tail(gaps: &BTreeMap<u64, Gap>, after: u64, head: String) -> String {
    gap(gaps, after, u64::MAX).map_or(head, |(_, gap)| gap.digest.clone())
}

/// Before a compaction deletes the rows `removed` selects, record each run
/// of them: the digest of its last row and of the kept row before it. A
/// gap an earlier compaction left between the run and the next kept row,
/// which followed the run's last row, now follows the run's kept row
/// instead, so the two become one gap. `removed` selects no row above its
/// `?1`, the snapshot's sequence, so only rows up to it are read, one at a
/// time, and only those above `after`, up to which nothing is left to remove.
pub(super) fn record_gaps(
    transaction: &Transaction<'_>,
    after: i64,
    removed: &str,
    arguments: impl rusqlite::Params,
) -> StoreResult<()> {
    let existing = gaps(transaction)?;
    let mut kept: String = transaction
        .query_row(
            "SELECT digest FROM events WHERE seq <= ?1 ORDER BY seq DESC LIMIT 1",
            [after],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_else(|| GENESIS.to_string());
    let mut statement = transaction.prepare(&format!(
        "SELECT seq, digest, ({removed}) FROM events WHERE seq > {after} AND seq <= ?1 ORDER BY seq"
    ))?;
    let mut rows = statement.query(arguments)?;
    let mut run: Option<(i64, String)> = None;
    let end_run = |kept: &str, run: &mut Option<(i64, String)>, next: u64| {
        if let Some((seq, digest)) = run.take() {
            let (seq, digest) = match gap(&existing, u64::try_from(seq)?, next) {
                Some((later, old)) if old.from == digest => {
                    (i64::try_from(later)?, old.digest.clone())
                }
                _ => (seq, digest),
            };
            transaction.execute(
                "INSERT OR REPLACE INTO chain_gaps(seq, from_digest, digest) VALUES (?1, ?2, ?3)",
                params![seq, kept, digest],
            )?;
        }
        StoreResult::Ok(())
    };
    let mut last = after;
    while let Some(row) = rows.next()? {
        let (seq, digest): (i64, String) = (row.get(0)?, row.get(1)?);
        last = seq;
        // A NULL condition deletes nothing, as in the DELETE itself.
        if row.get::<_, Option<bool>>(2)? == Some(true) {
            run = Some((seq, digest));
        } else {
            end_run(&kept, &mut run, u64::try_from(seq)?)?;
            kept = digest;
        }
    }
    let next: Option<i64> = transaction.query_row(
        "SELECT MIN(seq) FROM events WHERE seq > ?1",
        [last],
        |row| row.get(0),
    )?;
    end_run(&kept, &mut run, next.map_or(Ok(u64::MAX), u64::try_from)?)
}

/// Forget each gap from `from` on that a later one, up to `last`, follows with
/// no row left between them: only the later one is ever read.
pub(super) fn merge_gaps(transaction: &Transaction<'_>, from: i64, last: i64) -> StoreResult<()> {
    transaction.execute(
        "DELETE FROM chain_gaps WHERE seq >= ?1 AND seq < ?2
           AND EXISTS (SELECT 1 FROM chain_gaps AS later
             WHERE later.seq > chain_gaps.seq AND later.seq <= ?2
               AND NOT EXISTS (SELECT 1 FROM events
                 WHERE events.seq > chain_gaps.seq AND events.seq < later.seq))",
        [from, last],
    )?;
    Ok(())
}

/// Recompute the chain of the store at `path`, read-only, and report the
/// first row whose digest is missing or wrong.
pub fn verify(path: &Path) -> StoreResult<Verdict> {
    read_only(path, |connection| {
        super::check_existing_store(connection, path)?;
        Ok(Verdict {
            unread_receipts: super::retention::unread(connection)?,
            ..check(&*connection.unchecked_transaction()?, |_, _| Ok(()))?
        })
    })
}

pub(crate) fn verify_until(path: &Path, deadline: Instant) -> StoreResult<Option<Verdict>> {
    read_only(path, |connection| {
        connection.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
        match check(&*connection.unchecked_transaction()?, |_, _| Ok(())) {
            Err(error)
                if error
                    .downcast_ref::<rusqlite::Error>()
                    .and_then(rusqlite::Error::sqlite_error_code)
                    == Some(rusqlite::ErrorCode::OperationInterrupted) =>
            {
                Ok(None)
            }
            result => result.map(Some),
        }
    })
}

/// `read` on the store at `path`, opened without write access, for a reader
/// that runs beside the coordinator or without it.
pub(super) fn read_only<T>(
    path: &Path,
    read: impl Fn(&mut Connection) -> StoreResult<T>,
) -> StoreResult<T> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "refusing to open symbolic link {} as the coordination store",
                path.display()
            )
            .into());
        }
        Ok(meta) if meta.is_file() => {}
        _ => {
            return Err(format!(
                "no coordination store at {}: the coordinator has not run with this state directory",
                path.display()
            )
            .into());
        }
    }
    read_untouched(path, read)
}

pub(super) fn read_untouched<T>(
    path: &Path,
    read: impl Fn(&mut Connection) -> StoreResult<T>,
) -> StoreResult<T> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    if let Some(before) = unshared_main_file(path)
        && let Some(uri) = immutable_uri(path)
        && let Ok(mut connection) = Connection::open_with_flags(uri, flags)
    {
        #[cfg(test)]
        super::work::count(&mut connection, path);
        let result = read(&mut connection);
        drop(connection);
        if unshared_main_file(path) == Some(before) {
            return result;
        }
    }
    let mut connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    #[cfg(test)]
    super::work::count(&mut connection, path);
    connection.busy_timeout(Duration::from_millis(250))?;
    read(&mut connection)
}

#[derive(PartialEq)]
struct MainFile {
    len: u64,
    modified: std::time::SystemTime,
    identity: [i64; 4],
}

fn unshared_main_file(path: &Path) -> Option<MainFile> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        if std::fs::symlink_metadata(sidecar).is_ok() {
            return None;
        }
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(MainFile {
        len: meta.len(),
        modified: meta.modified().ok()?,
        identity: file_identity(&meta),
    })
}

fn file_identity(meta: &std::fs::Metadata) -> [i64; 4] {
    use std::os::unix::fs::MetadataExt;
    [
        i64::from_ne_bytes(meta.dev().to_ne_bytes()),
        i64::from_ne_bytes(meta.ino().to_ne_bytes()),
        meta.ctime(),
        meta.ctime_nsec(),
    ]
}

fn immutable_uri(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if text.starts_with("//") {
        return None;
    }
    let mut uri = String::from("file:");
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push_str("?immutable=1");
    Some(uri)
}

pub(super) fn check(
    read: &Connection,
    mut sound: impl FnMut(u64, &str) -> StoreResult<()>,
) -> StoreResult<Verdict> {
    let gaps = gaps(read)?;
    let mut statement = read.prepare("SELECT seq, event_json, digest FROM events ORDER BY seq")?;
    let mut rows = statement.query([])?;
    let (mut after, mut head, mut events) = (0u64, GENESIS.to_string(), 0u64);
    let mut expected = String::new();
    while let Some(row) = rows.next()? {
        let seq = u64::try_from(row.get::<_, i64>(0)?)?;
        let (json, stored) = (row.get_ref(1)?.as_str()?, row.get_ref(2)?.as_str()?);
        let from = previous(&gaps, after, seq, &head);
        if let Some(from) = from {
            sha256::write_hex_of([from.as_bytes(), json.as_bytes()], &mut expected);
        }
        if from.is_none() || stored != expected {
            return Ok(verdict(events, None, Some(seq)));
        }
        sound(seq, json)?;
        std::mem::swap(&mut head, &mut expected);
        (after, events) = (seq, events + 1);
    }
    let Some(head) = previous(&gaps, after, u64::MAX, &head) else {
        let seq = gap(&gaps, after, u64::MAX).map_or(after, |(seq, _)| seq);
        return Ok(verdict(events, None, Some(seq)));
    };
    Ok(verdict(events, Some(head.to_string()), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The digest is reproducible outside LangSpan: SHA-256 (checked against
    /// the FIPS vectors in `ids/sha256.rs`) of the previous digest's hex
    /// followed by the JSON, with no separator.
    #[test]
    fn a_link_is_the_sha256_of_the_previous_hex_and_the_json() {
        let json = r#"{"type":"booted","generation":1}"#;
        let input = format!("{}{json}", "0".repeat(64));
        let first = link(GENESIS, json);
        assert_eq!(first, sha256::hex(&sha256::digest(input.as_bytes())));
        assert_eq!(first.len(), 64);
        assert_ne!(link(&first, json), first, "each link depends on the last");
    }

    /// Five chained rows in an in-memory store: the gap logic is pure SQL
    /// over one connection, so no file, daemon or retention policy is needed.
    fn chained() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE events (seq INTEGER PRIMARY KEY AUTOINCREMENT, event_json TEXT NOT NULL, digest TEXT NOT NULL);
                 CREATE TABLE chain_gaps (seq INTEGER PRIMARY KEY NOT NULL, from_digest TEXT NOT NULL, digest TEXT NOT NULL);",
            )
            .unwrap();
        for n in 1..=5 {
            append(&connection, n);
        }
        connection
    }

    /// Append a row as the store does.
    fn append(connection: &Connection, n: u32) {
        let json = format!("{{\"n\":{n}}}");
        let digest = link(&start(connection).unwrap(), &json);
        connection
            .execute(
                "INSERT INTO events(event_json, digest) VALUES (?1, ?2)",
                [json, digest],
            )
            .unwrap();
    }

    /// Delete the rows up to the snapshot at 5 that `removed` selects, as
    /// retention does.
    fn compact(connection: &mut Connection, removed: &str) {
        let transaction = connection.transaction().unwrap();
        record_gaps(&transaction, 0, removed, params![5]).unwrap();
        transaction
            .execute(&format!("DELETE FROM events WHERE {removed}"), params![5])
            .unwrap();
        transaction.commit().unwrap();
    }

    /// A later compaction deleting the kept row an earlier gap followed
    /// joins the two runs: rows 4 and 5 still check, and once row 5 goes
    /// too the store still checks to its head.
    #[test]
    fn a_compaction_deleting_an_earlier_gaps_predecessor_joins_the_gaps() {
        let mut connection = chained();
        let head = check(&connection, |_, _| Ok(())).unwrap().head;
        compact(&mut connection, "seq = 3 AND ?1 > 0");
        assert!(check(&connection, |_, _| Ok(())).unwrap().ok);
        compact(&mut connection, "seq <= 2 AND ?1 > 0");
        let verdict = check(&connection, |_, _| Ok(())).unwrap();
        assert_eq!((verdict.ok, verdict.events), (true, 2), "{verdict:?}");
        compact(&mut connection, "seq >= 4 AND ?1 > 0");
        assert_eq!(check(&connection, |_, _| Ok(())).unwrap().head, head);
        append(&connection, 6);
        assert!(check(&connection, |_, _| Ok(())).unwrap().ok);
    }

    /// A gap that did not follow the row the new run ended at is not
    /// joined, so the break it records is still reported.
    #[test]
    fn a_compaction_does_not_join_a_gap_that_did_not_follow_the_run() {
        let mut connection = chained();
        compact(&mut connection, "seq = 3 AND ?1 > 0");
        connection
            .execute(
                "UPDATE chain_gaps SET from_digest = ?1",
                [link(GENESIS, "x")],
            )
            .unwrap();
        compact(&mut connection, "seq <= 2 AND ?1 > 0");
        assert_eq!(
            check(&connection, |_, _| Ok(())).unwrap().broken_at,
            Some(4)
        );
    }

    #[test]
    fn verify_of_a_closed_store_creates_no_sidecar_even_on_an_odd_path() {
        let dir = std::env::temp_dir().join(format!("ls chain %3F#&{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.sqlite3");
        drop(super::super::Store::open(&path).unwrap());
        let sidecars =
            || ["-wal", "-shm"].map(|suffix| dir.join(format!("state.sqlite3{suffix}")).exists());
        assert_eq!(sidecars(), [false, false]);
        assert!(verify(&path).unwrap().ok);
        assert_eq!(sidecars(), [false, false]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_only_connection_rejects_writes_and_symlinks() {
        let dir = std::env::temp_dir().join(format!("ls-chain-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.sqlite3");
        let store = super::super::Store::open(&path).unwrap();
        let check_writes = |conn: &mut Connection| {
            for sql in [
                "INSERT INTO events(event_json) VALUES ('{\"type\":\"booted\",\"generation\":99}')",
                "UPDATE events SET event_json = '{}'",
                "DELETE FROM events",
                "CREATE TABLE rogue (id INTEGER)",
            ] {
                let err = conn.execute(sql, []).unwrap_err();
                assert_eq!(
                    err.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::ReadOnly),
                    "expected SQLITE_READONLY for {sql}: {err}"
                );
            }
            Ok(())
        };
        read_only(&path, check_writes).unwrap();
        {
            let link_path = dir.join("link.sqlite3");
            std::os::unix::fs::symlink(&path, &link_path).unwrap();
            assert!(read_only(&link_path, |_| Ok(())).is_err());
            assert!(unshared_main_file(&link_path).is_none());
            assert!(verify(&link_path).is_err());
        }
        drop(store);
        assert!(unshared_main_file(&path).is_some());
        read_only(&path, check_writes).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
