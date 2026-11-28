//! What a subscription delivers ([ADR 0043](../../../docs/adr/0043-coordination-protocol.md),
//! "Transport"): the committed events that touch one of its keys, made by
//! another session of its workspace. The transport decides when a frame
//! goes out; this decides which events it carries. Capability
//! `subscriptions`.

use serde::{Deserialize, Serialize};

use crate::{
    CoreError, Event, MAX_KEYS, Region, UnitKey, error, valid_symbol_key, validate_id,
    validate_relative_path,
};

/// How far through the source index a subscription follows dependents.
pub const MAX_SUBSCRIPTION_DEPTH: u8 = 2;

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
        validate_id(&self.workspace_id, "workspace ID")?;
        validate_id(&self.session_id, "session ID")?;
        if self.keys.is_empty() || self.keys.len() > MAX_KEYS {
            return Err(error(
                "invalid_subscription",
                &format!("a subscription names 1 to {MAX_KEYS} keys"),
            ));
        }
        if depth > MAX_SUBSCRIPTION_DEPTH {
            return Err(error(
                "invalid_subscription",
                &format!("dependents goes at most {MAX_SUBSCRIPTION_DEPTH} edges deep"),
            ));
        }
        for pattern in &self.keys {
            validate_relative_path(pattern.key.path())?;
            if let UnitKey::Symbol { symbol, .. } = &pattern.key
                && !valid_symbol_key(symbol)
            {
                return Err(error(
                    "invalid_subscription",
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
/// disk) and the keys of a change a subscription can watch: an admission,
/// a reported write, keys first seen and a file observed on disk.
fn touched(event: &Event) -> Option<(&str, Option<&str>, Vec<UnitKey>)> {
    match event {
        Event::LeaseGranted { lease } => {
            let mut keys = Vec::new();
            for path in &lease.paths {
                let symbols: Option<Vec<UnitKey>> = lease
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
                    // Held whole, or in lines: a change to the file.
                    _ => keys.push(UnitKey::File { path: path.clone() }),
                }
            }
            keys.extend(lease.renamed_to.iter().cloned());
            Some((&lease.workspace_id, Some(&lease.session_id), keys))
        }
        // With `refused` it records what a refusal told the session, which
        // changed nothing.
        Event::KeysRecorded {
            workspace_id,
            session_id,
            keys,
            refused: false,
        } => Some((
            workspace_id,
            Some(session_id),
            keys.iter().map(|recorded| recorded.key.clone()).collect(),
        )),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lease, PathRegions, RecordedKey};

    fn file(path: &str) -> UnitKey {
        UnitKey::File { path: path.into() }
    }

    fn symbol(path: &str, names: &[&str]) -> UnitKey {
        UnitKey::Symbol {
            path: path.into(),
            symbol: names.iter().map(|name| (*name).into()).collect(),
        }
    }

    fn watching(keys: Vec<KeyPattern>) -> Subscription {
        Subscription {
            workspace_id: "app".into(),
            session_id: "bob".into(),
            keys,
            dependents: Vec::new(),
        }
    }

    /// From JSON, so a field added to `Lease` with a default needs no edit.
    fn lease(session: &str, paths: &[&str], regions: Vec<PathRegions>) -> Event {
        let lease: Lease = serde_json::from_value(serde_json::json!({
            "lease_id": "l1",
            "session_id": session,
            "workspace_id": "app",
            "paths": paths,
            "generation": 1,
            "expires_at_ms": 10,
            "status": "active",
            "regions": regions,
        }))
        .unwrap();
        Event::LeaseGranted { lease }
    }

    fn reported(session: &str, key: UnitKey) -> Event {
        Event::KeysRecorded {
            workspace_id: "app".into(),
            session_id: session.into(),
            refused: false,
            keys: vec![RecordedKey {
                key,
                hash: crate::MISSING.into(),
                version: 1,
                kind: None,
            }],
        }
    }

    fn exact(key: UnitKey) -> KeyPattern {
        KeyPattern { key, below: false }
    }

    fn below(key: UnitKey) -> KeyPattern {
        KeyPattern { key, below: true }
    }

    #[test]
    fn a_peers_change_to_the_key_or_one_enclosing_it_is_delivered() {
        let open = watching(vec![exact(symbol("src/store.rs", &["Store", "open"]))]);
        for changed in [
            symbol("src/store.rs", &["Store", "open"]),
            symbol("src/store.rs", &["Store"]),
            file("src/store.rs"),
        ] {
            assert!(
                open.delivers(&reported("alice", changed.clone())),
                "{changed}"
            );
        }
        for unrelated in [
            symbol("src/store.rs", &["Store", "close"]),
            symbol("src/store.rs", &["Store", "open", "inner"]),
            file("src/other.rs"),
        ] {
            assert!(
                !open.delivers(&reported("alice", unrelated.clone())),
                "{unrelated}"
            );
        }
    }

    #[test]
    fn below_adds_every_key_the_pattern_encloses() {
        let store = watching(vec![below(symbol("src/store.rs", &["Store"]))]);
        assert!(store.delivers(&reported(
            "alice",
            symbol("src/store.rs", &["Store", "open"])
        )));
        assert!(!store.delivers(&reported("alice", symbol("src/store.rs", &["Other"]))));
        let whole = watching(vec![below(file("src/store.rs"))]);
        assert!(whole.delivers(&reported("alice", symbol("src/store.rs", &["Other"]))));
        let file_only = watching(vec![exact(file("src/store.rs"))]);
        assert!(!file_only.delivers(&reported("alice", symbol("src/store.rs", &["Other"]))));
    }

    #[test]
    fn the_subscribers_own_change_and_another_workspaces_are_not_delivered() {
        let whole = watching(vec![below(file("src/a.rs"))]);
        assert!(!whole.delivers(&reported("bob", file("src/a.rs"))));
        let Event::KeysRecorded {
            workspace_id,
            session_id,
            keys,
            refused,
        } = reported("alice", file("src/a.rs"))
        else {
            unreachable!()
        };
        let elsewhere = Event::KeysRecorded {
            workspace_id: format!("{workspace_id}-2"),
            session_id: session_id.clone(),
            keys: keys.clone(),
            refused,
        };
        assert!(!whole.delivers(&elsewhere));
        // What a refusal told alice changed nothing.
        let told = Event::KeysRecorded {
            workspace_id,
            session_id,
            keys,
            refused: true,
        };
        assert!(!whole.delivers(&told));
    }

    #[test]
    fn an_admission_touches_its_symbols_or_else_the_whole_file() {
        let close = watching(vec![exact(symbol("src/a.rs", &["close"]))]);
        let held = |regions: Vec<Region>| {
            lease(
                "alice",
                &["src/a.rs"],
                vec![PathRegions {
                    path: "src/a.rs".into(),
                    digest: "d".into(),
                    regions,
                }],
            )
        };
        let open = Region::Symbol {
            key: vec!["open".into()],
            digest: "d".into(),
            start_line: 1,
            end_line: 2,
        };
        let lines = Region::Lines {
            start_line: 4,
            end_line: 5,
        };
        assert!(!close.delivers(&held(vec![open.clone()])));
        assert!(close.delivers(&held(vec![open, lines.clone()])));
        assert!(close.delivers(&held(vec![lines])));
        assert!(close.delivers(&lease("alice", &["src/a.rs"], Vec::new())));
        assert!(!close.delivers(&lease("alice", &["src/b.rs"], Vec::new())));
    }

    #[test]
    fn a_dependent_file_counts_whole_and_an_event_without_keys_never() {
        let mut subscription = watching(vec![exact(symbol("src/a.rs", &["open"]))]);
        subscription.dependents.push("src/caller.rs".into());
        assert!(subscription.delivers(&reported("alice", symbol("src/caller.rs", &["run"]))));
        assert!(!subscription.delivers(&Event::Booted { generation: 1 }));
    }

    #[test]
    fn validation_bounds_the_keys_and_the_depth() {
        let many = watching((0..=MAX_KEYS).map(|_| exact(file("src/a.rs"))).collect());
        assert_eq!(many.validate(0).unwrap_err().code, "invalid_subscription");
        assert_eq!(
            watching(Vec::new()).validate(0).unwrap_err().code,
            "invalid_subscription"
        );
        let one = watching(vec![exact(file("src/a.rs"))]);
        assert!(one.validate(MAX_SUBSCRIPTION_DEPTH).is_ok());
        assert_eq!(one.validate(3).unwrap_err().code, "invalid_subscription");
        assert_eq!(
            watching(vec![exact(file("../a.rs"))])
                .validate(0)
                .unwrap_err()
                .code,
            "invalid_path"
        );
        assert!(
            watching(vec![exact(symbol("src/a.rs", &[]))])
                .validate(0)
                .is_err()
        );
    }
}
