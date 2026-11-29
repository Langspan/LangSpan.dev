//! Typed parts of an intent (issue #33, ADR 0017): a rename, signature
//! change, removal or move of a named symbol, so a peer can be told that two
//! plans meet on one name before either writes. Pure and advisory.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::validate::error;

/// What a typed part of an intent does to its symbol.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Rename,
    ChangeSignature,
    Remove,
    Move,
}

impl PartKind {
    /// The words used in a briefing line.
    pub fn word(self) -> &'static str {
        match self {
            Self::Rename => "rename",
            Self::ChangeSignature => "change the signature of",
            Self::Remove => "remove",
            Self::Move => "move",
        }
    }
}

/// One typed part of an intent: `kind` applied to `symbol`, for a rename or
/// move to the name `to`. Advisory, like the rest of an intent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct IntentPart {
    pub kind: PartKind,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Typed parts one intent names at most.
pub const MAX_INTENT_PARTS: usize = 8;

/// The longest symbol or target name, in bytes.
const MAX_NAME_BYTES: usize = 128;

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':'))
}

/// The parts of an intent, validated, sorted and without repeats. A rename
/// names its new name; a signature change or removal names none; a move may.
pub(crate) fn clean(parts: &[IntentPart]) -> Result<Vec<IntentPart>, CoreError> {
    let mut clean = BTreeSet::new();
    for part in parts {
        if !valid_name(&part.symbol) || part.to.as_deref().is_some_and(|to| !valid_name(to)) {
            return Err(error(
                "invalid_part",
                "A typed part names a symbol, and a target when it has one, of 1 to 128 letters, digits, underscores, dollars, dots or colons",
            ));
        }
        match (part.kind, &part.to) {
            (PartKind::Rename, None) => {
                return Err(error(
                    "invalid_part",
                    "A rename names the new name with to; add --to NAME",
                ));
            }
            (PartKind::ChangeSignature | PartKind::Remove, Some(_)) => {
                return Err(error(
                    "invalid_part",
                    "Only a rename or a move names a target; drop --to",
                ));
            }
            _ => {}
        }
        clean.insert(part.clone());
    }
    if clean.len() > MAX_INTENT_PARTS {
        return Err(error(
            "too_many_parts",
            "An intent names at most 8 typed parts; name the main ones",
        ));
    }
    Ok(clean.into_iter().collect())
}
