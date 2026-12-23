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
    /// Rows after the last that checked that have no digest yet, all of
    /// them: the coordinator chains them in the background after an
    /// upgrade, or after an earlier build wrote them. `head` is the digest
    /// of the rows before them.
    pub unchained: u64,
}

impl Verdict {
    pub fn text(&self) -> String {
        match (&self.head, self.broken_at) {
            (Some(head), _) if self.unchained > 0 => format!(
                "ok: {} events, head {head}; {} newer events are not chained yet (the coordinator chains them in the background; verify again once it has run)",
                self.events, self.unchained
            ),
            (Some(head), _) => format!("ok: {} events, head {head}", self.events),
            (None, Some(seq)) => format!(
                "broken at event {seq}: its digest does not match the events before it ({} events before it checked)",
                self.events
            ),
            (None, None) => "broken".into(),
        }
    }
}

fn verdict(events: u64, head: Option<String>, broken_at: Option<u64>, unchained: u64) -> Verdict {
    Verdict {
        ok: head.is_some(),
        events,
        head,
        broken_at,
        unchained,
    }
}

fn has_digests(connection: &Connection) -> StoreResult<bool> {
    Ok(connection
        .query_row(
            "SELECT 1 FROM pragma_table_info('events') WHERE name = 'digest'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some())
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

/// Rows one [`step`] reads and chains, in one transaction: a request the
/// coordinator answers between steps waits for one batch at most, and an
/// upgrade's memory does not grow with the log.
const BATCH: i64 = 512;

/// How often a progress line is written while rows wait to be chained.
const REPORT_EVERY: Duration = Duration::from_secs(5);

/// Where the chain stands when the store opens, and after each [`step`].
pub(super) enum Head {
    /// Every row is chained: the digest the next event chains from.
    Chained(String),
    /// Rows from before the upgrade, or rows an earlier build wrote, wait to
    /// be chained, a batch at a time, while the coordinator answers (issue
    /// #700). New rows are written without a digest meanwhile and chained
    /// after them, in order.
    Pending(Backfill),
}

impl Head {
    /// The digest the next event chains from, when every row is chained.
    pub(super) fn chained(&self) -> Option<&str> {
        match self {
            Self::Chained(head) => Some(head),
            Self::Pending(_) => None,
        }
    }
}

/// The rows still to chain.
pub(super) struct Backfill {
    at: Position,
    /// Rows chained since the store opened, and its newest sequence then,
    /// for the progress line.
    chained: u64,
    newest: u64,
    reported: Option<Instant>,
    /// The last step failed: the coordinator tries again at its usual pace
    /// instead of at once.
    pub(super) failed: bool,
}

enum Position {
    /// Looking back from `before` for the newest chained row.
    Seeking { before: u64 },
    /// Chaining the rows after `after`, whose digest is `head`.
    Chaining { after: u64, head: String },
}

/// Where the chain stands, from the newest row alone, so opening a store of
/// any size reads and writes no other row.
pub(super) fn start(connection: &Connection) -> StoreResult<Head> {
    let newest: Option<(i64, Option<String>)> = connection
        .query_row(
            "SELECT seq, digest FROM events ORDER BY seq DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (seq, digest) = match newest {
        None => (0, Some(GENESIS.to_string())),
        Some((seq, digest)) => (u64::try_from(seq)?, digest),
    };
    if let Some(digest) = digest {
        return Ok(Head::Chained(tail(&gaps(connection)?, seq, digest)));
    }
    Ok(Head::Pending(Backfill {
        at: Position::Seeking { before: seq },
        chained: 0,
        newest: seq,
        reported: None,
        failed: false,
    }))
}

/// The link of each row from `first` to `last`, each chaining from the row
/// before it, or from a gap a compaction left, by the rule [`step`] chains
/// it with.
pub(crate) fn links(
    connection: &Connection,
    first: u64,
    last: u64,
) -> StoreResult<BTreeMap<u64, Link>> {
    let (first, last) = (
        i64::try_from(first).unwrap_or(i64::MAX),
        i64::try_from(last).unwrap_or(i64::MAX),
    );
    let gaps = gaps(connection)?;
    let before: Option<(i64, Option<String>)> = connection
        .query_row(
            "SELECT seq, digest FROM events WHERE seq < ?1 ORDER BY seq DESC LIMIT 1",
            [first],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (mut after, mut head) = match before {
        Some((seq, digest)) => (u64::try_from(seq)?, digest),
        None => (0, Some(GENESIS.to_string())),
    };
    let mut statement = connection.prepare_cached(
        "SELECT seq, event_json, digest FROM events WHERE seq >= ?1 AND seq <= ?2 ORDER BY seq",
    )?;
    let mut rows = statement.query(params![first, last])?;
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let seq = u64::try_from(row.get::<_, i64>(0)?)?;
        let stored: String = row.get(1)?;
        let digest: Option<String> = row.get(2)?;
        let from = head.as_deref().map(|head| {
            gap(&gaps, after, seq)
                .map_or(head, |(_, gap)| gap.digest.as_str())
                .to_owned()
        });
        let (_, shown) = super::shown_event(serde_json::from_str(&stored)?, stored.clone())?;
        out.insert(
            seq,
            Link {
                prev_digest: digest.as_ref().and(from),
                digest: digest.clone(),
                stored: (shown == stored).then_some(stored),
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

fn batch<T: rusqlite::types::FromSql>(
    connection: &Connection,
    sql: &str,
    cursor: u64,
) -> StoreResult<Vec<(i64, T)>> {
    Ok(connection
        .prepare_cached(sql)?
        .query_map(params![i64::try_from(cursor)?, BATCH], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_, _>>()?)
}

/// Chain one batch of the rows after the newest chained row, and return the
/// head once none waits. Each batch commits on its own, so a coordinator
/// stopped part way resumes after the last batch it committed. A row
/// without a digest before a chained one stays as it is, for `verify`.
pub(super) fn step(
    connection: &Connection,
    backfill: &mut Backfill,
) -> StoreResult<Option<String>> {
    let done = match &mut backfill.at {
        Position::Seeking { before } => {
            let rows: Vec<(i64, Option<String>)> = batch(
                connection,
                "SELECT seq, digest FROM events WHERE seq < ?1 ORDER BY seq DESC LIMIT ?2",
                *before,
            )?;
            let found = rows.iter().find_map(|(s, d)| Some((*s, d.clone()?)));
            let more = i64::try_from(rows.len())? == BATCH;
            match (found, rows.last()) {
                (Some((seq, head)), _) => {
                    backfill.at = Position::Chaining {
                        after: u64::try_from(seq)?,
                        head,
                    };
                }
                (None, Some((seq, _))) if more => *before = u64::try_from(*seq)?,
                (None, _) => {
                    backfill.at = Position::Chaining {
                        after: 0,
                        head: GENESIS.to_string(),
                    };
                }
            }
            None
        }
        Position::Chaining { after, head } => {
            let transaction = connection.unchecked_transaction()?;
            let gaps = gaps(&transaction)?;
            let rows: Vec<(i64, String)> = batch(
                &transaction,
                "SELECT seq, event_json FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2",
                *after,
            )?;
            for (seq, json) in &rows {
                let seq_u = u64::try_from(*seq)?;
                let from = gap(&gaps, *after, seq_u).map_or(head.as_str(), |(_, gap)| &gap.digest);
                let digest = link(from, json);
                transaction.execute(
                    "UPDATE events SET digest = ?1 WHERE seq = ?2",
                    params![digest, seq],
                )?;
                (*after, *head) = (seq_u, digest);
            }
            transaction.commit()?;
            backfill.chained += u64::try_from(rows.len())?;
            (i64::try_from(rows.len())? < BATCH).then(|| tail(&gaps, *after, head.clone()))
        }
    };
    report(backfill, done.is_some());
    Ok(done)
}

/// A structured line on stderr when chaining starts, every
/// [`REPORT_EVERY`] while it runs, and when it is done.
fn report(backfill: &mut Backfill, done: bool) {
    if !done
        && backfill
            .reported
            .is_some_and(|at| at.elapsed() < REPORT_EVERY)
    {
        return;
    }
    backfill.reported = Some(Instant::now());
    let line = if done {
        serde_json::json!({"level":"info","event":"event_log_chained","chained":backfill.chained})
    } else {
        serde_json::json!({
            "level": "info",
            "event": "event_log_chaining",
            "chained": backfill.chained,
            "newest": backfill.newest,
            "detail": "chaining the events written before this build, in the background; the coordinator answers meanwhile",
        })
    };
    crate::text::log_line::log_json(&line);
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
    let mut kept: Option<String> = transaction
        .query_row(
            "SELECT digest FROM events WHERE seq <= ?1 ORDER BY seq DESC LIMIT 1",
            [after],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_else(|| Some(GENESIS.to_string()));
    let mut statement = transaction.prepare(&format!(
        "SELECT seq, digest, ({removed}) FROM events WHERE seq > {after} AND seq <= ?1 ORDER BY seq"
    ))?;
    let mut rows = statement.query(arguments)?;
    let mut run: Option<(i64, Option<String>)> = None;
    let end_run = |kept: &Option<String>, run: &mut Option<(i64, Option<String>)>, next: u64| {
        if let (Some(from), Some((seq, Some(digest)))) = (kept, run.take()) {
            let (seq, digest) = match gap(&existing, u64::try_from(seq)?, next) {
                Some((later, old)) if old.from == digest => {
                    (i64::try_from(later)?, old.digest.clone())
                }
                _ => (seq, digest),
            };
            transaction.execute(
                "INSERT OR REPLACE INTO chain_gaps(seq, from_digest, digest) VALUES (?1, ?2, ?3)",
                params![seq, from, digest],
            )?;
        }
        StoreResult::Ok(())
    };
    let mut last = after;
    while let Some(row) = rows.next()? {
        let (seq, digest): (i64, Option<String>) = (row.get(0)?, row.get(1)?);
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
    read_only(path, |connection| check(connection))
}

pub(crate) fn verify_until(path: &Path, deadline: Instant) -> StoreResult<Option<Verdict>> {
    read_only(path, |connection| {
        connection.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
        match check(connection) {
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

#[cfg(unix)]
fn file_identity(meta: &std::fs::Metadata) -> [i64; 4] {
    use std::os::unix::fs::MetadataExt;
    [
        i64::from_ne_bytes(meta.dev().to_ne_bytes()),
        i64::from_ne_bytes(meta.ino().to_ne_bytes()),
        meta.ctime(),
        meta.ctime_nsec(),
    ]
}

#[cfg(not(unix))]
fn file_identity(_: &std::fs::Metadata) -> [i64; 4] {
    [0; 4]
}

fn immutable_uri(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    #[cfg(windows)]
    let text = &text.replace('\\', "/");
    if text.starts_with("//") {
        return None;
    }
    let mut uri = String::from("file:");
    if path.is_absolute() && !text.starts_with('/') {
        uri.push('/');
    }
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

fn check(connection: &Connection) -> StoreResult<Verdict> {
    if !has_digests(connection)? {
        return Err("this store's events carry no digests; it was written before LangSpan 0.12.0 and LangSpan >= 0.53.0 can no longer upgrade it".into());
    }
    let read = connection.unchecked_transaction()?;
    let gaps = gaps(&read)?;
    let mut statement = read.prepare("SELECT seq, event_json, digest FROM events ORDER BY seq")?;
    let mut rows = statement.query([])?;
    let (mut after, mut head, mut events) = (0u64, GENESIS.to_string(), 0u64);
    while let Some(row) = rows.next()? {
        let seq = u64::try_from(row.get::<_, i64>(0)?)?;
        let (json, stored): (String, Option<String>) = (row.get(1)?, row.get(2)?);
        let expected = previous(&gaps, after, seq, &head).map(|from| link(from, &json));
        match expected {
            Some(expected) if stored.as_deref() == Some(expected.as_str()) => {
                (after, head, events) = (seq, expected, events + 1);
            }
            _ if stored.is_none() => {
                let (rows, chained): (i64, i64) = read.query_row(
                    "SELECT count(*), count(digest) FROM events WHERE seq >= ?1",
                    [i64::try_from(seq)?],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                return Ok(if chained > 0 {
                    verdict(events, None, Some(seq), 0)
                } else {
                    verdict(events, Some(head), None, u64::try_from(rows)?)
                });
            }
            _ => return Ok(verdict(events, None, Some(seq), 0)),
        }
    }
    let Some(head) = previous(&gaps, after, u64::MAX, &head) else {
        let seq = gap(&gaps, after, u64::MAX).map_or(after, |(seq, _)| seq);
        return Ok(verdict(events, None, Some(seq), 0));
    };
    Ok(verdict(events, Some(head.to_string()), None, 0))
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
                "CREATE TABLE events (seq INTEGER PRIMARY KEY AUTOINCREMENT, event_json TEXT NOT NULL, digest TEXT);
                 CREATE TABLE chain_gaps (seq INTEGER PRIMARY KEY NOT NULL, from_digest TEXT NOT NULL, digest TEXT NOT NULL);",
            )
            .unwrap();
        for n in 1..=5 {
            connection
                .execute(
                    "INSERT INTO events(event_json) VALUES (?1)",
                    [format!("{{\"n\":{n}}}")],
                )
                .unwrap();
        }
        extend(&connection);
        connection
    }

    /// Chain every row that waits, as the coordinator does a step at a time.
    fn extend(connection: &Connection) {
        if let Head::Pending(mut backfill) = start(connection).unwrap() {
            while step(connection, &mut backfill).unwrap().is_none() {}
        }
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
        let head = check(&connection).unwrap().head;
        compact(&mut connection, "seq = 3 AND ?1 > 0");
        assert!(check(&connection).unwrap().ok);
        compact(&mut connection, "seq <= 2 AND ?1 > 0");
        let verdict = check(&connection).unwrap();
        assert_eq!((verdict.ok, verdict.events), (true, 2), "{verdict:?}");
        compact(&mut connection, "seq >= 4 AND ?1 > 0");
        assert_eq!(check(&connection).unwrap().head, head);
        connection
            .execute("INSERT INTO events(event_json) VALUES ('{\"n\":6}')", [])
            .unwrap();
        extend(&connection);
        assert!(check(&connection).unwrap().ok);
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
        assert_eq!(check(&connection).unwrap().broken_at, Some(4));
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
        #[cfg(unix)]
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

#[cfg(test)]
#[path = "../../tests/properties/core_chain.rs"]
mod core_properties;
