//! The conflict table of [ADR 0043](../../../docs/adr/0043-coordination-protocol.md)
//! ("The conflict table"): what a stale write meets in each change recorded
//! after its base. The rules are data, in `conflict-table.txt`. `load`
//! refuses a table with a gap or a contradiction and names the cell, so the
//! coordinator never decides from an unchecked rule.

use std::collections::{BTreeMap, BTreeSet};

use crate::{ChangeKind, CoreError, ErrorCode, error, is_hex_digest};

/// The table the coordinator ships, loaded at start. Its SHA-256 is recorded
/// with the `booted` event of each generation.
pub const CONFLICT_TABLE: &str = include_str!("../conflict-table.txt");

/// `conflict_table_loaded` is a record for replay: the decisions read the
/// table itself, so applying it changes no state once the digest is valid.
pub(crate) fn apply_loaded(sha256: &str) -> Result<(), CoreError> {
    if is_hex_digest(sha256, 64) {
        return Ok(());
    }
    Err(error(
        "invalid_event",
        "A conflict table's SHA-256 is 64 hexadecimal characters",
    ))
}

/// How the changed key stands to the written one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    Same,
    /// The changed key encloses the written one.
    Encloses,
    /// The written key encloses the changed one.
    Enclosed,
    Disjoint,
}

/// A cell of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Composition {
    /// The write is admitted, and told what it was rebased over.
    Commute,
    /// A rename moved the key; the write follows it to the new key.
    Rekey,
    /// The write is refused with `stale_base`.
    Conflict,
}

const RELATIONS: [(&str, Relation); 4] = [
    ("same", Relation::Same),
    ("encloses", Relation::Encloses),
    ("enclosed", Relation::Enclosed),
    ("disjoint", Relation::Disjoint),
];

const KINDS: [(&str, ChangeKind); 6] = [
    ("body_edit", ChangeKind::BodyEdit),
    ("signature_change", ChangeKind::SignatureChange),
    ("rename", ChangeKind::Rename),
    ("add", ChangeKind::Add),
    ("remove", ChangeKind::Remove),
    ("replace", ChangeKind::Replace),
];

const COMPOSITIONS: [(&str, Composition); 3] = [
    ("commute", Composition::Commute),
    ("rekey", Composition::Rekey),
    ("conflict", Composition::Conflict),
];

type Cell = (Relation, ChangeKind, ChangeKind);

/// Every cell, checked: one per relation, recorded kind and stale write kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictTable {
    cells: BTreeMap<Cell, Composition>,
}

fn invalid(line: Option<usize>, message: &str) -> CoreError {
    let at = line.map_or(String::new(), |line| format!(" line {line}:"));
    error(
        ErrorCode::InvalidConflictTable.as_str(),
        &format!("The conflict table is refused:{at} {message}"),
    )
}

fn parse<T: Copy>(names: &[(&str, T)], token: &str) -> Option<T> {
    names
        .iter()
        .find(|(name, _)| *name == token)
        .map(|(_, value)| *value)
}

fn name<T: Copy + PartialEq>(names: &[(&'static str, T)], value: T) -> &'static str {
    names
        .iter()
        .find(|(_, known)| *known == value)
        .map_or("?", |(name, _)| name)
}

fn describe((relation, recorded, write): Cell) -> String {
    format!(
        "the cell {}, recorded {}, stale write {}",
        name(&RELATIONS, relation),
        name(&KINDS, recorded),
        name(&KINDS, write)
    )
}

impl ConflictTable {
    /// The shipped table. A gap or contradiction in it is an error, never a
    /// fallback: the coordinator refuses a stale write it cannot decide.
    pub fn shipped() -> Result<Self, CoreError> {
        Self::load(CONFLICT_TABLE)
    }

    /// Parse and check a table: a header line `relation recorded` and the
    /// six stale write kinds, then a row per relation and recorded kind. Text
    /// after `#` is a comment.
    pub fn load(text: &str) -> Result<Self, CoreError> {
        let mut rows = text
            .lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line.split('#').next().unwrap_or_default()))
            .map(|(number, line)| (number, line.split_whitespace().collect::<Vec<_>>()))
            .filter(|(_, tokens)| !tokens.is_empty());
        let Some((header_line, header)) = rows.next() else {
            return Err(invalid(None, "it has no rows; ship the table of ADR 0043"));
        };
        let columns = Self::columns(header_line, &header)?;
        let mut cells: BTreeMap<Cell, (Composition, usize)> = BTreeMap::new();
        for (number, tokens) in rows {
            let [relation, recorded, results @ ..] = tokens.as_slice() else {
                return Err(invalid(
                    Some(number),
                    "a row starts with a relation and a recorded change kind",
                ));
            };
            let relation = parse(&RELATIONS, relation).ok_or_else(|| {
                invalid(
                    Some(number),
                    &format!("{relation:?} is not same, encloses, enclosed or disjoint"),
                )
            })?;
            let recorded = parse(&KINDS, recorded).ok_or_else(|| {
                invalid(Some(number), &format!("{recorded:?} is not a change kind"))
            })?;
            if results.len() != columns.len() {
                return Err(invalid(
                    Some(number),
                    &format!("{} results for {} columns", results.len(), columns.len()),
                ));
            }
            for (write, result) in columns.iter().zip(results) {
                let cell = (relation, recorded, *write);
                let composition = parse(&COMPOSITIONS, result).ok_or_else(|| {
                    invalid(
                        Some(number),
                        &format!("{result:?} is not commute, rekey or conflict"),
                    )
                })?;
                if composition == Composition::Rekey && recorded != ChangeKind::Rename {
                    return Err(invalid(
                        Some(number),
                        &format!(
                            "{} is rekey, but only a recorded rename can rekey",
                            describe(cell)
                        ),
                    ));
                }
                if let Some((_, first)) = cells.insert(cell, (composition, number)) {
                    return Err(invalid(
                        Some(number),
                        &format!("{} is given twice, first on line {first}", describe(cell)),
                    ));
                }
            }
        }
        for (_, relation) in RELATIONS {
            for (_, recorded) in KINDS {
                for (_, write) in KINDS {
                    let cell = (relation, recorded, write);
                    if !cells.contains_key(&cell) {
                        return Err(invalid(
                            None,
                            &format!("{} is missing; add it", describe(cell)),
                        ));
                    }
                }
            }
        }
        Ok(Self {
            cells: cells
                .into_iter()
                .map(|(cell, (composition, _))| (cell, composition))
                .collect(),
        })
    }

    /// The header's stale write kinds, each once.
    fn columns(number: usize, header: &[&str]) -> Result<Vec<ChangeKind>, CoreError> {
        let ["relation", "recorded", kinds @ ..] = header else {
            return Err(invalid(
                Some(number),
                "the first row names the columns: relation, recorded, then each stale write kind",
            ));
        };
        let mut seen = BTreeSet::new();
        kinds
            .iter()
            .map(|kind| {
                let parsed = parse(&KINDS, kind).ok_or_else(|| {
                    invalid(
                        Some(number),
                        &format!("column {kind:?} is not a change kind"),
                    )
                })?;
                if !seen.insert(parsed) {
                    return Err(invalid(
                        Some(number),
                        &format!("column {kind} is given twice"),
                    ));
                }
                Ok(parsed)
            })
            .collect()
    }

    /// The cell for a recorded change of `recorded` kind, standing to the
    /// written key as `relation`, under a stale write of `write` kind.
    pub fn cell(&self, relation: Relation, recorded: ChangeKind, write: ChangeKind) -> Composition {
        // Every cell exists once `load` returns; a missing one conflicts.
        self.cells
            .get(&(relation, recorded, write))
            .copied()
            .unwrap_or(Composition::Conflict)
    }
}
