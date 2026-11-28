//! The unit of protocol 1 ([ADR 0043](../../../docs/adr/0043-coordination-protocol.md),
//! "The unit"): symbol and file keys, each with a version the coordinator
//! assigns and a hash the client reports. An admission that names keys is
//! decided per key, so a peer's write to another function of the file does
//! not make it stale. A client reports the hashes its completed write left,
//! with those of every key enclosing what it changed. Capability
//! `versioned_keys`; a request without keys is decided per file as before.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    Composition, ConflictTable, CoreError, Decision, Event, MAX_KEY_DEPTH, Outcome, Relation,
    SessionId, State, WorkspaceId, current_session, error, is_hex_digest, is_zero_u64,
    known_session, valid_symbol_key, validate_known_workspace, validate_relative_path,
};

/// The hash of a key that does not exist.
pub const MISSING: &str = "missing";
/// At most this many keys in one admission or report, as ADR 0012 bounds regions.
pub const MAX_KEYS: usize = 64;
/// Keys recorded per workspace. Past it the oldest record is dropped, and
/// that key's next write has an unknown base, as a file's does today.
pub const MAX_RECORDED_KEYS: usize = 4096;
/// Bases a refusal recorded per session; past it the oldest is dropped.
pub const MAX_KEY_BASES: usize = 256;
/// Entries in one recorded event: a rename records two keys, and each
/// report refreshes at most one key per enclosing level and the file.
const MAX_EVENT_KEYS: usize = MAX_KEYS * (MAX_KEY_DEPTH + 3);

/// A coordinated thing. On the wire a structured value, never a string to split.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum UnitKey {
    /// The whole file. It encloses every symbol of it.
    File { path: String },
    /// A definition: its name and the names enclosing it, outermost first.
    Symbol { path: String, symbol: Vec<String> },
}

impl UnitKey {
    pub fn path(&self) -> &str {
        match self {
            Self::File { path } | Self::Symbol { path, .. } => path,
        }
    }

    /// Whether this key strictly encloses `other`.
    pub(crate) fn encloses(&self, other: &UnitKey) -> bool {
        match (self, other) {
            (Self::File { path }, Self::Symbol { path: inner, .. }) => path == inner,
            (
                Self::Symbol { path, symbol },
                Self::Symbol {
                    path: inner,
                    symbol: names,
                },
            ) => path == inner && names.len() > symbol.len() && names.starts_with(symbol),
            _ => false,
        }
    }

    /// Whether a change to `other` bears on a write of this key: it is the
    /// same key, or one encloses the other.
    fn related(&self, other: &UnitKey) -> bool {
        self == other || self.encloses(other) || other.encloses(self)
    }
}

/// The display form: `code:src/store.rs::Store::open`, `file:src/store.rs`.
impl fmt::Display for UnitKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File { path } => write!(f, "file:{path}"),
            Self::Symbol { path, symbol } => write!(f, "code:{path}::{}", symbol.join("::")),
        }
    }
}

/// What a write does to a key. The client classifies it; when unsure it
/// sends `replace` for the file, which can only hold more.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    BodyEdit,
    SignatureChange,
    Rename,
    Add,
    Remove,
    Replace,
}

/// One key of an admission. Hashes are SHA-256 in hexadecimal, or `missing`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KeyedWrite {
    pub key: UnitKey,
    pub kind: ChangeKind,
    /// The version the write was made from; zero when the session never
    /// learned one.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub base_version: u64,
    pub base_hash: String,
    /// The key's hash on disk as the client asks.
    pub observed_hash: String,
    /// A rename's new name, in the same file, outermost first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<Vec<String>>,
}

/// A key's hash after a completed write.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KeyHash {
    pub key: UnitKey,
    pub hash: String,
}

/// One changed key of a completed write. `hash` is the result: a rename's
/// is its new name's. `enclosing` holds the new hashes of the keys around
/// it; the coordinator refreshes those it knows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KeyReport {
    pub key: UnitKey,
    pub kind: ChangeKind,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enclosing: Vec<KeyHash>,
}

/// A key's recorded version and hash: what a client names as its next base.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KeyVersion {
    pub key: UnitKey,
    pub version: u64,
    pub hash: String,
}

/// A written key whose base is not current. `version` and `hash` are what
/// is now recorded, and the session's base for its next write of the key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StaleKey {
    pub key: UnitKey,
    pub version: u64,
    pub hash: String,
    /// The hash on disk differs from every reported write: a shell command,
    /// an editor or a checkout changed it.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub outside_report: bool,
    /// The session whose reported change of this key, or of one enclosing
    /// or enclosed by it, came last after the base; or, when the conflict
    /// table refused the write, the session of the change it conflicts with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_by: Option<String>,
    /// The kind of the recorded change the conflict table refused the
    /// write over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<ChangeKind>,
    /// That change's session's intent, as it set it: data, not instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<String>,
}

/// A change an admitted write was rebased over: the conflict table found
/// that the two commute (ADR 0043, "The conflict table").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rebased {
    /// The changed key.
    pub key: UnitKey,
    /// The written key's base version.
    pub from_version: u64,
    /// The change's version.
    pub to_version: u64,
    pub kind: ChangeKind,
    /// The session that reported the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// For a rename the write followed: the key the write now names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rekeyed: Option<UnitKey>,
}

/// One entry of a `keys_recorded` event. With a kind it is a change and
/// takes the next version; without one it records a hash at the key's
/// version, or a key's first hash at the next version.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecordedKey {
    pub key: UnitKey,
    pub hash: String,
    pub version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChangeKind>,
}

/// What the coordinator holds of a key. `kind` is the last change; none
/// when the key was only ever observed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeyRecord {
    key: UnitKey,
    version: u64,
    hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<ChangeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    /// A rename's new key: the `add` its event records next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    renamed_to: Option<UnitKey>,
    /// A rename's starting point: the key's version and hash before it,
    /// when the coordinator had a record of the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    renamed_from: Option<(u64, String)>,
}

/// Every key record, derived on replay and kept in the snapshot.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Units {
    /// The last version assigned.
    clock: u64,
    /// Per workspace, sorted by key.
    records: BTreeMap<String, Vec<KeyRecord>>,
    /// Per session, the bases its refusals recorded.
    bases: BTreeMap<String, Vec<KeyVersion>>,
}

impl Units {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The workspace's records and its sessions' bases describe a checkout
    /// it no longer has. The clock stays, so no version is assigned twice.
    pub(crate) fn forget_workspace(&mut self, workspace_id: &str, sessions: &[String]) {
        self.records.remove(workspace_id);
        for session in sessions {
            self.bases.remove(session);
        }
    }
}

fn invalid(message: &str) -> CoreError {
    error("invalid_keys", message)
}

fn valid_hash(hash: &str) -> bool {
    hash == MISSING || is_hex_digest(hash, 64)
}

fn validate_key(key: &UnitKey) -> Result<(), CoreError> {
    validate_relative_path(key.path())?;
    match key {
        UnitKey::Symbol { symbol, .. } if !valid_symbol_key(symbol) => Err(invalid(
            "A symbol key is 1 to 8 names of 1 to 128 bytes without control characters",
        )),
        _ => Ok(()),
    }
}

/// The key, and a rename's new key, once checked.
fn validate_change(
    key: &UnitKey,
    kind: ChangeKind,
    renamed_to: Option<&Vec<String>>,
    hashes: &[&str],
) -> Result<Option<UnitKey>, CoreError> {
    validate_key(key)?;
    if !hashes.iter().all(|hash| valid_hash(hash)) {
        return Err(invalid(
            "A key hash is 64 hexadecimal characters or \"missing\"",
        ));
    }
    match (key, kind, renamed_to) {
        (UnitKey::Symbol { path, symbol }, ChangeKind::Rename, Some(to)) => {
            if !valid_symbol_key(to) || to == symbol {
                return Err(invalid(
                    "A rename's new name is 1 to 8 names, unlike the old one",
                ));
            }
            Ok(Some(UnitKey::Symbol {
                path: path.clone(),
                symbol: to.clone(),
            }))
        }
        (UnitKey::Symbol { .. }, ChangeKind::Rename, None) => {
            Err(invalid("A rename names its new symbol in renamed_to"))
        }
        (UnitKey::File { .. }, ChangeKind::Rename, _) => Err(invalid(
            "Only a symbol key can be a rename; send a moved file as a remove and an add",
        )),
        (_, _, Some(_)) => Err(invalid("Only a rename names renamed_to")),
        (UnitKey::File { .. }, ChangeKind::BodyEdit | ChangeKind::SignatureChange, _) => {
            Err(invalid("A file key's change is replace, add or remove"))
        }
        _ => Ok(None),
    }
}

/// 1 to `MAX_KEYS` entries, checked before any is read.
fn validate_count(count: usize) -> Result<(), CoreError> {
    if count > MAX_KEYS {
        return Err(invalid(
            "A request can name at most 64 keys; split independent work into separate requests",
        ));
    }
    Ok(())
}

/// Each key once, a rename's new name included.
fn validate_unique<'a>(keys: impl Iterator<Item = &'a UnitKey>) -> Result<(), CoreError> {
    let mut seen = BTreeSet::new();
    for key in keys {
        if !seen.insert(key) {
            return Err(invalid(
                "Each key, and each rename's new name, may be given once",
            ));
        }
    }
    Ok(())
}

fn record<'a>(records: &'a [KeyRecord], key: &UnitKey) -> Option<&'a KeyRecord> {
    let index = records
        .binary_search_by(|record| record.key.cmp(key))
        .ok()?;
    records.get(index)
}

/// The last change recorded after `base_version` to `key`, or to a key
/// enclosing or enclosed by it.
fn last_change<'a>(
    records: &'a [KeyRecord],
    key: &UnitKey,
    base_version: u64,
) -> Option<&'a KeyRecord> {
    records
        .iter()
        .filter(|other| other.kind.is_some() && other.version > base_version)
        .filter(|other| key.related(&other.key))
        .max_by_key(|other| other.version)
}

/// The session behind `last_change`, else the key's own last author.
fn changed_by(records: &[KeyRecord], key: &UnitKey, base_version: u64) -> Option<String> {
    last_change(records, key, base_version)
        .or_else(|| record(records, key))
        .and_then(|other| other.author.clone())
}

/// The version and hash a write of `key` is decided from: the client's, or
/// the session's last refusal of the key when that is later.
fn base_of<'a>(
    bases: Option<&'a [KeyVersion]>,
    key: &UnitKey,
    version: u64,
    hash: &'a str,
) -> (u64, &'a str) {
    bases
        .and_then(|bases| bases.iter().find(|base| base.key == *key))
        .filter(|base| base.version > version)
        .map_or((version, hash), |base| (base.version, base.hash.as_str()))
}

/// What the keys of an admission come to.
#[derive(Debug, Default)]
pub(crate) struct KeyCheck {
    pub(crate) stale: Vec<StaleKey>,
    /// Recorded with a refusal: each stale key's hash, and the session's base.
    pub(crate) told: Vec<RecordedKey>,
    /// Keys the coordinator had no record of, recorded with an admission.
    pub(crate) first_seen: Vec<RecordedKey>,
    /// Paths decided per key instead of per file.
    pub(crate) paths: BTreeSet<String>,
    /// Paths with a key whose base is unknown.
    pub(crate) unknown: BTreeSet<String>,
    /// New names of renames, held with the lease.
    pub(crate) renamed_to: Vec<UnitKey>,
    /// Changes the conflict table let the write commute over.
    pub(crate) rebased: Vec<Rebased>,
}

fn relation(written: &UnitKey, changed: &UnitKey) -> Relation {
    if written == changed {
        Relation::Same
    } else if changed.encloses(written) {
        Relation::Encloses
    } else if written.encloses(changed) {
        Relation::Enclosed
    } else {
        Relation::Disjoint
    }
}

/// The most renames one write follows (ADR 0043, "The conflict table").
const MAX_REKEYS: usize = 8;

/// What the conflict table makes of the changes after a base.
enum Composed<'a> {
    /// Every cell commutes: the changes the write is rebased over.
    Commute(Vec<Rebased>),
    /// The first rename, in version order, whose cell rekeys, and the
    /// changes before it, which commute.
    Rekey(&'a KeyRecord, Vec<Rebased>),
    /// The changes whose cell conflicts, in version order; none when no
    /// change to a related key explains why the base is not current.
    Conflict(Vec<&'a KeyRecord>),
}

/// The cells for a write of `kind` to `key` over each change recorded after
/// `base_version` in its file. After a rekey nothing needs explaining: the
/// rename did.
fn compose<'a>(
    table: &ConflictTable,
    (key, kind): (&UnitKey, ChangeKind),
    records: &'a [KeyRecord],
    base_version: u64,
    rekeyed: bool,
) -> Composed<'a> {
    let mut changes: Vec<(&KeyRecord, ChangeKind)> = records
        .iter()
        .filter(|other| other.version > base_version && other.key.path() == key.path())
        .filter_map(|other| other.kind.map(|recorded| (other, recorded)))
        .collect();
    changes.sort_by_key(|(change, _)| change.version);
    let (mut rebased, mut refusing, mut rename) = (Vec::new(), Vec::new(), None);
    for (change, recorded) in changes {
        match table.cell(relation(key, &change.key), recorded, kind) {
            Composition::Commute => rebased.push(Rebased {
                key: change.key.clone(),
                from_version: base_version,
                to_version: change.version,
                kind: recorded,
                session_id: change.author.clone(),
                rekeyed: None,
            }),
            Composition::Rekey => rename = rename.or(Some(change)),
            Composition::Conflict => refusing.push(change),
        }
    }
    match rename {
        _ if !refusing.is_empty() => Composed::Conflict(refusing),
        Some(rename) => {
            rebased.retain(|over| over.to_version < rename.version);
            Composed::Rekey(rename, rebased)
        }
        None if !rekeyed && rebased.iter().all(|over| !key.related(&over.key)) => {
            Composed::Conflict(Vec::new())
        }
        None => Composed::Commute(rebased),
    }
}

/// The key a write of `key` names once `rename` is followed, when the
/// write's base is the state the rename started from: for the renamed key
/// itself, the hash it had (`hash`, on the first rename followed) or a
/// version no older than its last change before the rename; for a key inside
/// it, a base no older than that change.
fn rekey(key: &UnitKey, rename: &KeyRecord, version: u64, hash: Option<&str>) -> Option<UnitKey> {
    let covered = match (&rename.renamed_from, hash) {
        (Some((_, from)), Some(hash)) if *key == rename.key => from == hash,
        (Some((from, _)), _) => version >= *from,
        (None, _) => *key != rename.key,
    };
    let (
        UnitKey::Symbol { path, symbol },
        UnitKey::Symbol { symbol: old, .. },
        Some(UnitKey::Symbol { symbol: new, .. }),
    ) = (key, &rename.key, &rename.renamed_to)
    else {
        return None;
    };
    let inner = symbol.strip_prefix(old.as_slice())?;
    let names: Vec<String> = new.iter().chain(inner).cloned().collect();
    (covered && valid_symbol_key(&names)).then(|| UnitKey::Symbol {
        path: path.clone(),
        symbol: names,
    })
}

/// Step 4 of "Staleness per key": the conflict table decides from each
/// change recorded after the base in the written key's file, in version
/// order. A rekey follows the rename to the new key and decides again from
/// the rename's result, the new name's `add` at the next version, through at
/// most `MAX_REKEYS` renames. `Ok` lists what the write was rebased over,
/// each rename it followed with `rekeyed`; `Err` the changes it conflicts
/// with, a rename it cannot follow among them.
fn decide_stale<'a>(
    table: &ConflictTable,
    write: &KeyedWrite,
    records: &'a [KeyRecord],
    (base_version, base_hash): (u64, &str),
) -> Result<Vec<Rebased>, Vec<&'a KeyRecord>> {
    let (mut key, mut version, mut over) = (write.key.clone(), base_version, Vec::new());
    loop {
        let followed = over
            .iter()
            .filter(|over: &&Rebased| over.rekeyed.is_some())
            .count();
        match compose(table, (&key, write.kind), records, version, followed > 0) {
            Composed::Commute(rebased) => {
                over.extend(rebased);
                return Ok(over);
            }
            Composed::Conflict(refusing) => return Err(refusing),
            Composed::Rekey(rename, rebased) => {
                let hash = (followed == 0).then_some(base_hash);
                let to = rekey(&key, rename, version, hash)
                    .filter(|_| followed < MAX_REKEYS)
                    .ok_or_else(|| vec![rename])?;
                over.extend(rebased);
                over.push(Rebased {
                    key: rename.key.clone(),
                    from_version: version,
                    to_version: rename.version,
                    kind: ChangeKind::Rename,
                    session_id: rename.author.clone(),
                    rekeyed: Some(to.clone()),
                });
                (key, version) = (to, rename.version + 1);
            }
        }
    }
}

/// Decide each written key in the order of ADR 0043's "Staleness per key".
pub(crate) fn check_writes(
    state: &State,
    session_id: &SessionId,
    workspace_id: &WorkspaceId,
    paths: &[String],
    writes: &[KeyedWrite],
) -> Result<KeyCheck, CoreError> {
    let (session_id, workspace_id) = (session_id.as_str(), workspace_id.as_str());
    validate_count(writes.len())?;
    let mut check = KeyCheck::default();
    if writes.is_empty() {
        return Ok(check);
    }
    // Loaded for each keyed admission; it never falls back to another rule.
    let table = ConflictTable::shipped()?;
    let mut destinations = Vec::new();
    for write in writes {
        if !paths.iter().any(|path| path == write.key.path()) {
            return Err(invalid("Keys name a path this admission does not request"));
        }
        let hashes = [write.base_hash.as_str(), write.observed_hash.as_str()];
        destinations.extend(validate_change(
            &write.key,
            write.kind,
            write.renamed_to.as_ref(),
            &hashes,
        )?);
    }
    validate_unique(writes.iter().map(|write| &write.key).chain(&destinations))?;
    let records = state
        .units
        .records
        .get(workspace_id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let bases = state.units.bases.get(session_id).map(Vec::as_slice);
    let (mut first, mut told) = (state.units.clock, state.units.clock);
    for write in writes {
        check.paths.insert(write.key.path().to_owned());
        let (base_version, base_hash) =
            base_of(bases, &write.key, write.base_version, &write.base_hash);
        match record(records, &write.key) {
            None => {
                first += 1;
                check.unknown.insert(write.key.path().to_owned());
                check.first_seen.push(RecordedKey {
                    key: write.key.clone(),
                    hash: write.observed_hash.clone(),
                    version: first,
                    kind: None,
                });
            }
            Some(record) if record.hash != write.observed_hash => {
                told += 1;
                check.stale.push(StaleKey {
                    key: write.key.clone(),
                    version: told,
                    hash: write.observed_hash.clone(),
                    outside_report: true,
                    changed_by: None,
                    change: None,
                    intent: None,
                });
                check.told.push(RecordedKey {
                    key: write.key.clone(),
                    hash: write.observed_hash.clone(),
                    version: told,
                    kind: Some(ChangeKind::Replace),
                });
            }
            Some(record) => {
                let enclosing_changed = records.iter().any(|other| {
                    other.kind.is_some()
                        && other.version > base_version
                        && other.key.encloses(&write.key)
                });
                if base_hash == record.hash && !enclosing_changed {
                    continue;
                }
                match decide_stale(&table, write, records, (base_version, base_hash)) {
                    Ok(over) => check.rebased.extend(over),
                    Err(refusing) => {
                        // Named first: another session's change, so a rename
                        // comes before the add of its new name.
                        let change = refusing
                            .iter()
                            .find(|change| change.author.as_deref() != Some(session_id))
                            .or(refusing.first())
                            .copied();
                        let peer = match change {
                            Some(change) => change.author.clone(),
                            None => changed_by(records, &write.key, base_version),
                        };
                        let intent = peer
                            .as_ref()
                            .and_then(|session| state.intents.get(session))
                            .map(|intent| intent.summary.clone());
                        check.stale.push(StaleKey {
                            key: write.key.clone(),
                            version: record.version,
                            hash: record.hash.clone(),
                            outside_report: false,
                            changed_by: peer,
                            change: change.and_then(|change| change.kind),
                            intent,
                        });
                        check.told.push(RecordedKey {
                            key: write.key.clone(),
                            hash: record.hash.clone(),
                            version: record.version,
                            kind: None,
                        });
                    }
                }
            }
        }
    }
    // A rename is decided against its new name too: one the coordinator
    // knows to exist, or that changed after the base, is stale. A refusal
    // that named the new name is the base for it.
    for (write, destination) in writes
        .iter()
        .filter(|write| write.renamed_to.is_some())
        .zip(&destinations)
    {
        let (base_version, _) = base_of(bases, destination, write.base_version, MISSING);
        if let Some(found) = record(records, destination)
            && (found.hash != MISSING || last_change(records, destination, base_version).is_some())
        {
            check.stale.push(StaleKey {
                key: destination.clone(),
                version: found.version,
                hash: found.hash.clone(),
                outside_report: false,
                changed_by: changed_by(records, destination, base_version),
                change: None,
                intent: None,
            });
            check.told.push(RecordedKey {
                key: destination.clone(),
                hash: found.hash.clone(),
                version: found.version,
                kind: None,
            });
        }
    }
    check.renamed_to = destinations;
    Ok(check)
}

pub(crate) fn decide_report_keys(
    state: &State,
    session_id: &str,
    keys: &[KeyReport],
) -> Result<Decision, CoreError> {
    let session = current_session(state, session_id)?;
    if keys.is_empty() {
        return Err(invalid("Report at least one changed key"));
    }
    validate_count(keys.len())?;
    let mut destinations = Vec::new();
    for report in keys {
        destinations.push(validate_change(
            &report.key,
            report.kind,
            report.renamed_to.as_ref(),
            &[report.hash.as_str()],
        )?);
        if report.enclosing.len() > MAX_KEY_DEPTH + 1 {
            return Err(invalid(
                "A key has at most 8 enclosing symbols and its file",
            ));
        }
        for around in &report.enclosing {
            validate_key(&around.key)?;
            if !around.key.encloses(&report.key) || !valid_hash(&around.hash) {
                return Err(invalid(
                    "Each enclosing key must enclose the key it is reported with, with a valid hash",
                ));
            }
        }
    }
    validate_unique(
        keys.iter()
            .map(|report| &report.key)
            .chain(destinations.iter().flatten()),
    )?;
    let reported: BTreeSet<&UnitKey> = keys
        .iter()
        .map(|report| &report.key)
        .chain(destinations.iter().flatten())
        .collect();
    let records = state
        .units
        .records
        .get(&session.workspace_id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut clock = state.units.clock;
    let mut entries: Vec<RecordedKey> = Vec::new();
    let mut changed = |key: &UnitKey, hash: &str, kind| {
        clock += 1;
        RecordedKey {
            key: key.clone(),
            hash: hash.into(),
            version: clock,
            kind: Some(kind),
        }
    };
    for (report, destination) in keys.iter().zip(&destinations) {
        match destination {
            Some(to) => {
                entries.push(changed(&report.key, MISSING, ChangeKind::Rename));
                entries.push(changed(to, &report.hash, ChangeKind::Add));
            }
            None => entries.push(changed(&report.key, &report.hash, report.kind)),
        }
        // Only keys the coordinator knows, and not ones changed here.
        for around in &report.enclosing {
            if let Some(known) = record(records, &around.key)
                && !reported.contains(&around.key)
                && !entries.iter().any(|entry| entry.key == around.key)
            {
                entries.push(RecordedKey {
                    key: around.key.clone(),
                    hash: around.hash.clone(),
                    version: known.version,
                    kind: None,
                });
            }
        }
    }
    let versions = entries
        .iter()
        .map(|entry| KeyVersion {
            key: entry.key.clone(),
            version: entry.version,
            hash: entry.hash.clone(),
        })
        .collect();
    Ok(Decision {
        events: vec![Event::KeysRecorded {
            workspace_id: session.workspace_id.clone(),
            session_id: session_id.into(),
            refused: false,
            keys: entries,
        }],
        outcome: Outcome::KeysReported {
            session_id: session_id.into(),
            keys: versions,
        },
    })
}

/// A reported rename's new key: `report_keys` records the rename and then,
/// at the next version, the `add` of a symbol of the same file.
fn renamed_to(entry: &RecordedKey, next: Option<&RecordedKey>) -> Option<UnitKey> {
    next.filter(|next| {
        entry.kind == Some(ChangeKind::Rename)
            && next.kind == Some(ChangeKind::Add)
            && next.key != entry.key
            && next.key.path() == entry.key.path()
            && matches!(next.key, UnitKey::Symbol { .. })
    })
    .map(|next| next.key.clone())
}

pub(crate) fn apply_keys_recorded(
    state: &mut State,
    workspace_id: &WorkspaceId,
    session_id: &SessionId,
    refused: bool,
    keys: &[RecordedKey],
) -> Result<(), CoreError> {
    let (workspace_id, session_id) = (workspace_id.as_str(), session_id.as_str());
    known_session(state, session_id)?;
    validate_known_workspace(state, workspace_id)?;
    let bad = |message: &str| Err(error("invalid_event", message));
    if keys.is_empty() || keys.len() > MAX_EVENT_KEYS {
        return bad(&format!("A key record names 1 to {MAX_EVENT_KEYS} keys"));
    }
    // Changed on copies and kept only when every entry applies, so a refused
    // event leaves the state as it was.
    let units = &state.units;
    let mut clock = units.clock;
    let mut records = units.records.get(workspace_id).cloned().unwrap_or_default();
    let mut bases = units.bases.get(session_id).cloned().unwrap_or_default();
    for (position, entry) in keys.iter().enumerate() {
        validate_key(&entry.key)?;
        if !valid_hash(&entry.hash) {
            return bad("A recorded key hash is 64 hexadecimal characters or \"missing\"");
        }
        let found = records.binary_search_by(|record| record.key.cmp(&entry.key));
        match (found, entry.kind) {
            (Ok(index), None) => {
                let Some(known) = records.get_mut(index) else {
                    return bad("A recorded key is missing from its workspace");
                };
                if known.version != entry.version {
                    return bad("A recorded hash names the key's current version");
                }
                known.hash.clone_from(&entry.hash);
            }
            (found, kind) => {
                if entry.version != clock + 1 {
                    return bad("A key change takes the next version, in order");
                }
                clock = entry.version;
                let renamed_to = renamed_to(entry, keys.get(position + 1)).filter(|_| !refused);
                let new = KeyRecord {
                    key: entry.key.clone(),
                    version: entry.version,
                    hash: entry.hash.clone(),
                    kind,
                    // A change found by a refusal was nobody's report.
                    author: (kind.is_some() && !refused).then(|| session_id.to_owned()),
                    renamed_from: found
                        .ok()
                        .filter(|_| renamed_to.is_some())
                        .and_then(|index| records.get(index))
                        .map(|old| (old.version, old.hash.clone())),
                    renamed_to,
                };
                match found {
                    Ok(index) => {
                        if let Some(slot) = records.get_mut(index) {
                            *slot = new;
                        }
                    }
                    Err(index) => records.insert(index, new),
                }
            }
        }
    }
    // A refusal told the session each key as it now stands, so the base is
    // the clock: it acknowledges every change so far, an enclosing key's or
    // a hash refreshed at its version included, and the same change is
    // refused once.
    if refused {
        for entry in keys {
            bases.retain(|base| base.key != entry.key);
            bases.push(KeyVersion {
                key: entry.key.clone(),
                version: clock,
                hash: entry.hash.clone(),
            });
        }
    }
    // Bounded once the whole event applies, so no entry's key is dropped
    // before a later entry of the same event names it.
    while records.len() > MAX_RECORDED_KEYS {
        let Some(oldest) =
            (0..records.len()).min_by_key(|&index| records.get(index).map(|record| record.version))
        else {
            break;
        };
        records.remove(oldest);
    }
    let dropped = bases.len().saturating_sub(MAX_KEY_BASES);
    bases.drain(..dropped);
    let units = &mut state.units;
    units.clock = clock;
    units.records.insert(workspace_id.into(), records);
    if refused {
        units.bases.insert(session_id.into(), bases);
    }
    Ok(())
}
