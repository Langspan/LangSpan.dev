//! Notes anchored to a definition, and their tags (roadmap E1).
//!
//! A note is `current` only while the index reads its file at its present content
//! and finds the definition's bytes unchanged; anything else is `changed`, `gone`,
//! or `unknown`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{CoreError, Note, Session, State, SymbolRef, error, own_paths};

/// Note tag and symbol limits, and candidate listing cap.
pub const MAX_TAGS: usize = 4;
pub const TAG_BYTES: usize = 32;
pub const SYMBOL_BYTES: usize = 200;
pub const ANCHOR_CANDIDATES: usize = 8;

/// The definition a note was written about; before a full scan only `name` is set.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NoteAnchor {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_digest: Option<String>,
}

impl NoteAnchor {
    fn resolved(&self) -> bool {
        self.path.is_some() && self.body_digest.is_some()
    }
}

/// Whether the code a note describes is still the code it was written about.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AnchorState {
    Current,
    Changed,
    Gone,
    Unknown,
}

impl AnchorState {
    /// Wire name of the anchor state.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Changed => "changed",
            Self::Gone => "gone",
            Self::Unknown => "unknown",
        }
    }

    /// Briefing order: what still holds first.
    pub(crate) fn rank(state: Option<Self>) -> u8 {
        match state {
            None | Some(Self::Current) => 0,
            Some(Self::Unknown) => 1,
            Some(Self::Changed | Self::Gone) => 2,
        }
    }
}

/// What the index holds for anchored names, from one snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnchorIndex {
    pub definitions: Vec<SymbolRef>,
    pub fresh: BTreeSet<String>,
    pub absent: BTreeSet<String>,
    pub truncated: BTreeSet<String>,
    pub complete: bool,
}

/// Where the daemon looks one anchored name up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnchorLookup {
    pub paths: BTreeSet<String>,
    pub workspace: bool,
}

/// Unique paths one command names at most (64) plus one so oversized requests still fail.
const LOOKUP_PATHS: usize = 64 + 1;

fn add_lookup(lookups: &mut BTreeMap<String, AnchorLookup>, name: &str, scope: &[&str]) {
    let lookup = lookups.entry(name.to_owned()).or_default();
    lookup.workspace |= scope.is_empty();
    let mut distinct = BTreeSet::new();
    lookup.paths.extend(
        scope
            .iter()
            .copied()
            .filter(|&p| distinct.insert(p))
            .take(LOOKUP_PATHS)
            .map(str::to_owned),
    );
}

/// Lookups for `remember TEXT [PATHS] --symbol NAME`: named files and workspace.
pub fn remember_lookups(name: &str, paths: &[&str]) -> BTreeMap<String, AnchorLookup> {
    let mut lookups = Default::default();
    add_lookup(&mut lookups, name, paths);
    add_lookup(&mut lookups, name, &[]);
    lookups
}

/// Deduplicated, sorted tags: at most `MAX_TAGS`, each valid per `validate_tag`.
pub fn validate_tags(tags: &[String]) -> Result<Vec<String>, CoreError> {
    let mut held = BTreeSet::new();
    for tag in tags {
        if validate_tag(tag).is_err() || (held.insert(tag.clone()) && held.len() > MAX_TAGS) {
            return Err(error(
                "invalid_tag",
                "A note has at most 4 tags, each 1 to 32 bytes of lower-case letters, digits and '-'",
            ));
        }
    }
    Ok(held.into_iter().collect())
}

/// One tag: 1..=`TAG_BYTES` bytes of ASCII lowercase, digits, and `-`.
pub fn validate_tag(tag: &str) -> Result<(), CoreError> {
    if tag.is_empty()
        || tag.len() > TAG_BYTES
        || !tag
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(error(
            "invalid_tag",
            "A tag is 1 to 32 bytes of lower-case letters, digits and '-'",
        ));
    }
    Ok(())
}

pub(crate) fn validate_symbol(name: &str) -> Result<(), CoreError> {
    if name.is_empty()
        || name.len() > SYMBOL_BYTES
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(error(
            "invalid_symbol",
            "A symbol is one name of 1 to 200 bytes, without spaces",
        ));
    }
    Ok(())
}

/// Whether a held note's anchor and tags are as recording leaves them.
pub(crate) fn valid_note_anchor(note: &Note) -> bool {
    let anchor_ok = match (&note.anchor, note.anchor_state) {
        (None, None) => true,
        (Some(anchor), Some(state)) => {
            validate_symbol(&anchor.name).is_ok()
                && anchor.path.as_ref().is_none_or(|p| p.len() <= 4096)
                && (anchor.resolved() || matches!(state, AnchorState::Unknown | AnchorState::Gone))
        }
        _ => false,
    };
    anchor_ok && validate_tags(&note.tags).is_ok_and(|tags| tags == note.tags)
}

fn listed(defs: &[&SymbolRef]) -> String {
    let mut text = defs
        .iter()
        .take(ANCHOR_CANDIDATES)
        .map(|s| format!("{:?} line {}", s.path, s.line))
        .collect::<Vec<_>>()
        .join(", ");
    if defs.len() > ANCHOR_CANDIDATES {
        text.push_str(&format!(" and {} more", defs.len() - ANCHOR_CANDIDATES));
    }
    text
}

/// Resolve `name` within `scope` (whole workspace when empty), or keep it `unknown`.
pub(crate) fn resolve(
    name: &str,
    scope: &[String],
    index: Option<&AnchorIndex>,
) -> Result<(NoteAnchor, AnchorState), CoreError> {
    validate_symbol(name)?;
    let unresolved = || NoteAnchor {
        name: name.into(),
        path: None,
        kind: None,
        line: None,
        body_digest: None,
    };
    let Some(index) = index else {
        return Ok((unresolved(), AnchorState::Unknown));
    };
    let named: Vec<&SymbolRef> = index
        .definitions
        .iter()
        .filter(|s| s.name == name)
        .collect();
    let found: Vec<&SymbolRef> = named
        .iter()
        .copied()
        .filter(|s| scope.is_empty() || scope.contains(&s.path))
        .collect();
    match found.as_slice() {
        [one] if index.fresh.contains(&one.path) && one.body_digest.is_some() => Ok((
            NoteAnchor {
                name: one.name.clone(),
                path: Some(one.path.clone()),
                kind: Some(one.kind.clone()),
                line: Some(one.line),
                body_digest: one.body_digest.clone(),
            },
            AnchorState::Current,
        )),
        [_] => Ok((unresolved(), AnchorState::Unknown)),
        [] => Err(error(
            "symbol_not_found",
            &if named.is_empty() {
                format!(
                    "No indexed definition of {name:?} {}; check the name, or wait for the index to read the file",
                    if scope.is_empty() {
                        "in the workspace".to_owned()
                    } else {
                        format!("in {scope:?}")
                    }
                )
            } else {
                format!(
                    "No indexed definition of {name:?} in {scope:?}; it is defined in {}",
                    listed(&named)
                )
            },
        )),
        several => Err(error(
            "symbol_ambiguous",
            &format!(
                "{name:?} is defined {}{} times: {}; name the file it is in",
                if scope.is_empty() && index.truncated.contains(name) {
                    "at least "
                } else {
                    ""
                },
                several.len(),
                listed(several)
            ),
        )),
    }
}

/// Whether a briefing for a session working on `concerned` carries `note`.
pub(crate) fn note_reaches(
    note: &Note,
    concerned: &BTreeSet<String>,
    written: &BTreeSet<String>,
    mentioned: &BTreeSet<String>,
) -> bool {
    let mut paths = note
        .paths
        .iter()
        .chain(note.anchor.iter().flat_map(|a| &a.path));
    // Tripwire notes (roadmap B12) fire only after the session writes a listed/anchor path.
    if note.tags.iter().any(|t| t == "tripwire") {
        return paths.any(|p| written.contains(p));
    }
    match &note.anchor {
        None => note.paths.is_empty() || paths.any(|p| concerned.contains(p)),
        Some(anchor) => paths.any(|p| concerned.contains(p)) || mentioned.contains(&anchor.name),
    }
}

/// Up to four notes a briefing tells `me`, excluding its own, current first.
pub(crate) fn notes_for(
    state: &State,
    me: &Session,
    concerned: &BTreeSet<String>,
    mentioned: &BTreeSet<String>,
    now_ms: u64,
) -> Vec<Note> {
    let own = own_paths(state, me, now_ms);
    let activity = state
        .activity
        .get(&me.session_id)
        .filter(|a| a.generation == state.generation);
    let mut notes: Vec<&Note> = state
        .notes
        .get(&me.workspace_id)
        .into_iter()
        .flatten()
        .filter(|note| {
            if note.author.as_deref() == Some(me.session_id.as_str())
                || !note_reaches(note, concerned, &own, mentioned)
            {
                return false;
            }
            // A symbol tripwire fires only once the session edits that symbol (or an unplaced edit in its file).
            let Some(NoteAnchor {
                name,
                path: Some(path),
                ..
            }) = note
                .anchor
                .as_ref()
                .filter(|_| note.tags.iter().any(|t| t == "tripwire"))
            else {
                return true;
            };
            activity.is_some_and(|a| {
                a.touched.iter().any(|t| &t.path == path)
                    && a.wrote_symbols.get(path).is_none_or(|n| n.contains(name))
            })
        })
        .collect();
    notes.sort_by_key(|note| AnchorState::rank(note.anchor_state));
    notes.into_iter().take(4).cloned().collect()
}

/// Anchors of a workspace's held notes for the daemon to look up in the index.
pub fn anchored(state: &State, workspace_id: &str) -> BTreeMap<String, AnchorLookup> {
    let mut lookups = Default::default();
    for note in state.notes.get(workspace_id).into_iter().flatten() {
        if let Some(anchor) = &note.anchor {
            let scope: Vec<&str> = match &anchor.path {
                Some(path) if anchor.resolved() => vec![path.as_str()],
                _ => note.paths.iter().map(String::as_str).collect(),
            };
            add_lookup(&mut lookups, &anchor.name, &scope);
        }
    }
    lookups
}

/// Update a held anchor and its state from a complete index snapshot.
pub(crate) fn observe(
    anchor: &NoteAnchor,
    scope: &[String],
    index: &AnchorIndex,
) -> (NoteAnchor, AnchorState) {
    let (Some(path), Some(body)) = (&anchor.path, &anchor.body_digest) else {
        return match resolve(&anchor.name, scope, Some(index)) {
            Ok(resolved) => resolved,
            Err(e) if e.code == "symbol_not_found" && index.complete => {
                (anchor.clone(), AnchorState::Gone)
            }
            Err(_) => (anchor.clone(), AnchorState::Unknown),
        };
    };
    let state = if !index.fresh.contains(path) {
        if index.complete && index.absent.contains(path) {
            AnchorState::Gone
        } else {
            AnchorState::Unknown
        }
    } else {
        let mut same = index.definitions.iter().filter(|s| {
            s.name == anchor.name
                && &s.path == path
                && anchor.kind.as_ref().is_none_or(|k| &s.kind == k)
        });
        if same.clone().any(|s| s.body_digest.as_ref() == Some(body)) {
            AnchorState::Current
        } else if same.next().is_some() {
            AnchorState::Changed
        } else {
            AnchorState::Gone
        }
    };
    (anchor.clone(), state)
}
