//! The file versions a session read or wrote, by path, in pieces that two
//! states share.

use serde::{Deserialize, Serialize};

use crate::KnownVersion;
use crate::state::Shared;

const PIECE: usize = 128;

#[derive(Debug, Clone, Default)]
pub struct KnownVersions(Vec<Shared<Vec<KnownVersion>>>);

impl KnownVersions {
    fn place(&self, path: &str) -> (usize, Result<usize, usize>) {
        let at = (self.0).partition_point(|piece| {
            (piece.first()).is_some_and(|version| version.path.as_str() <= path)
        });
        let at = at.saturating_sub(1);
        let within = self.0.get(at).map_or(Err(0), |piece| {
            piece.binary_search_by(|version| version.path.as_str().cmp(path))
        });
        (at, within)
    }

    pub fn get(&self, path: &str) -> Option<&KnownVersion> {
        let (at, within) = self.place(path);
        self.0.get(at)?.get(within.ok()?)
    }

    pub fn iter(&self) -> impl Iterator<Item = &KnownVersion> {
        self.0.iter().flat_map(|piece| piece.iter())
    }

    pub(crate) fn len(&self) -> usize {
        self.0.iter().map(|piece| piece.len()).sum()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn since(&self, path: String) -> impl Iterator<Item = &KnownVersion> {
        let pieces = self.0.iter().skip(self.place(&path).0);
        let versions = pieces.flat_map(|piece| piece.iter());
        versions.skip_while(move |version| version.path.as_str() < path.as_str())
    }

    pub fn insert(&mut self, version: KnownVersion) {
        let (at, within) = self.place(&version.path);
        let Some(piece) = self.0.get_mut(at) else {
            self.0.push(vec![version].into());
            return;
        };
        match within {
            Ok(held) => piece.splice(held..=held, [version]).for_each(drop),
            Err(new) => piece.insert(new, version),
        }
        if piece.len() > PIECE {
            let rest = piece.split_off(PIECE / 2);
            self.0.insert(at + 1, rest.into());
        }
    }

    pub(crate) fn remove(&mut self, path: &str) {
        if let (at, Ok(within)) = self.place(path)
            && let Some(piece) = self.0.get_mut(at)
        {
            piece.remove(within);
            if piece.is_empty() {
                self.0.remove(at);
            }
        }
    }

    pub(crate) fn of_an_earlier_generation(&mut self) {
        for piece in &mut self.0 {
            for version in piece.iter_mut() {
                version.at_ms = 0;
            }
        }
    }
}

impl PartialEq for KnownVersions {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl Eq for KnownVersions {}

impl FromIterator<KnownVersion> for KnownVersions {
    fn from_iter<T: IntoIterator<Item = KnownVersion>>(versions: T) -> Self {
        let mut known = Self::default();
        for version in versions {
            known.insert(version);
        }
        known
    }
}

impl Serialize for KnownVersions {
    fn serialize<S: serde::Serializer>(&self, writer: S) -> Result<S::Ok, S::Error> {
        writer.collect_seq(self.iter())
    }
}

impl<'de> Deserialize<'de> for KnownVersions {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        Vec::<KnownVersion>::deserialize(reader).map(Self::from_iter)
    }
}

#[cfg(test)]
mod tests {
    use crate::known::KnownVersions;
    use crate::{FileState, KnownVersion};
    use std::collections::BTreeMap;

    fn version(n: u64, at_ms: u64) -> KnownVersion {
        KnownVersion {
            path: format!("src/f{n}.rs"),
            state: FileState::Missing,
            at_ms,
        }
    }

    #[test]
    fn it_holds_what_a_map_holds_in_the_order_of_paths() {
        let (mut known, mut map) = (KnownVersions::default(), BTreeMap::new());
        for step in 0..4_000 {
            let asked = version(step * 7_919 % 1_000, step);
            if step % 3 == 2 {
                known.remove(&asked.path);
                map.remove(&asked.path);
            } else {
                known.insert(asked.clone());
                map.insert(asked.path.clone(), asked);
            }
            assert_eq!(known.iter().count(), map.len());
        }
        assert!(known.iter().eq(map.values()));
        assert!(map.iter().all(|(path, held)| known.get(path) == Some(held)));
        let stored = serde_json::to_string(&known).unwrap();
        assert_eq!(
            serde_json::from_str::<KnownVersions>(&stored).unwrap(),
            known
        );
    }

    #[test]
    fn one_more_read_copies_one_piece_of_those_before_it() {
        let before: KnownVersions = (0..10_000).map(|n| version(n, 0)).collect();
        let mut after = before.clone();
        after.insert(version(5_000, 1));
        let copied =
            (before.0.iter().zip(&after.0)).filter(|(old, new)| !core::ptr::eq(&***old, &***new));
        assert_eq!(copied.count(), 1);
    }
}
