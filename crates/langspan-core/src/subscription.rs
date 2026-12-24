//! What a subscription delivers ([ADR 0043](../../../docs/adr/0043-coordination-protocol.md),
//! "Transport"): the committed events that touch one of its keys, made by
//! another session of its workspace. The transport decides when a frame
//! goes out; this decides which events it carries. Capability
//! `subscriptions`. Tested in `tests/coordinator/subscriptions.rs`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    CoreError, Event, Intent, Region, error, valid_symbol_key, validate_id, validate_relative_path,
};

/// How far through the source index a subscription follows dependents.
pub const MAX_SUBSCRIPTION_DEPTH: u8 = 2;
/// At most this many keys in one subscription.
pub const MAX_KEYS: usize = 64;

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

/// One key a subscription watches: the key itself and every key that
/// encloses it, and with `below` every key it encloses too. A file key
/// with `below` is every key of the file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct KeyPattern {
    pub key: UnitKey,
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub below: bool,
}

/// The keys one session watches in one workspace. `dependents` are the
/// files the source index found depend on them, each watched whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    pub workspace_id: String,
    pub session_id: String,
    pub keys: Vec<KeyPattern>,
    pub dependents: Vec<String>,
}

impl Subscription {
    /// Refuses IDs, keys and a depth that a request could not carry.
    pub fn validate(&self, depth: u8) -> Result<(), CoreError> {
        let invalid = |msg: &str| error("invalid_subscription", msg);
        validate_id(&self.workspace_id, "workspace ID")?;
        validate_id(&self.session_id, "session ID")?;
        if self.keys.is_empty() || self.keys.len() > MAX_KEYS {
            return Err(invalid(&format!(
                "a subscription names 1 to {MAX_KEYS} keys"
            )));
        }
        if depth > MAX_SUBSCRIPTION_DEPTH {
            return Err(invalid(&format!(
                "dependents goes at most {MAX_SUBSCRIPTION_DEPTH} edges deep"
            )));
        }
        for pattern in &self.keys {
            validate_relative_path(pattern.key.path())?;
            if let UnitKey::Symbol { symbol, .. } = &pattern.key
                && !valid_symbol_key(symbol)
            {
                return Err(invalid(
                    "a symbol key has 1 to 8 names of 1 to 128 bytes without control characters",
                ));
            }
        }
        Ok(())
    }

    /// Whether `event` goes to this subscription: a change in its workspace,
    /// by another session or by none, to a key it watches.
    pub fn delivers(&self, event: &Event) -> bool {
        let Some((workspace_id, author, keys)) = touched(event) else {
            return false;
        };
        workspace_id == self.workspace_id
            && author != Some(self.session_id.as_str())
            && keys.iter().any(|key| self.watches(key))
    }

    /// Whether the intent of another session of this workspace, being set
    /// or ended, names a file this subscription watches (ADR 0047,
    /// issue #717). Read-only: it reports planned work and decides nothing.
    pub fn delivers_intent(&self, intent: &Intent) -> bool {
        intent.workspace_id == self.workspace_id
            && intent.session_id != self.session_id
            && intent
                .paths
                .iter()
                .any(|path| self.watches(&UnitKey::File { path: path.clone() }))
    }

    fn watches(&self, changed: &UnitKey) -> bool {
        self.dependents.iter().any(|path| path == changed.path())
            || self.keys.iter().any(|pattern| {
                *changed == pattern.key
                    || changed.encloses(&pattern.key)
                    || pattern.below && pattern.key.encloses(changed)
            })
    }
}

/// The workspace, the session that made it (none for a change seen on
/// disk) and the keys of a change a subscription can watch: an admission
/// and a file observed on disk.
fn touched(event: &Event) -> Option<(&str, Option<&str>, Vec<UnitKey>)> {
    match event {
        Event::LeaseGranted { lease } => {
            let mut keys = Vec::new();
            for path in &lease.paths {
                let symbols: Option<Vec<_>> = lease
                    .regions
                    .iter()
                    .find(|of| of.path == *path)
                    .and_then(|of| {
                        of.regions
                            .iter()
                            .map(|region| match region {
                                Region::Symbol { key, .. } => Some(UnitKey::Symbol {
                                    path: path.clone(),
                                    symbol: key.clone(),
                                }),
                                Region::Lines { .. } => None,
                            })
                            .collect()
                    });
                match symbols {
                    Some(symbols) if !symbols.is_empty() => keys.extend(symbols),
                    _ => keys.push(UnitKey::File { path: path.clone() }),
                }
            }
            Some((&lease.workspace_id, Some(&lease.session_id), keys))
        }
        Event::DiskObserved { observation } => Some((
            &observation.workspace_id,
            None,
            vec![UnitKey::File {
                path: observation.path.clone(),
            }],
        )),
        _ => None,
    }
}
