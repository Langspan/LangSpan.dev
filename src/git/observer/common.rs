//! What the checkouts of one repository share: each holds only what differs.

use super::{Entry, FileKind, FileVersion, Indexed, Mode, ReadFile, Snapshot, Version};
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeMap};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

/// A file as it is wherever the index holds `entry` and nobody changed it.
pub(crate) struct Line {
    pub(super) path: Box<str>,
    pub(super) entry: Entry,
    pub(super) size: u64,
}

impl Line {
    pub(super) fn read(&self) -> ReadFile {
        ReadFile {
            digest: None,
            size: self.size,
            kind: self.entry.kind(),
            executable: self.entry.mode == Mode::Executable,
            blob: Some(self.entry.object.clone()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Common {
    pub(super) lines: Vec<Line>,
    pub(super) folders: Vec<Box<str>>,
    pub(super) rules: Vec<Box<str>>,
    misnamed: Mutex<BTreeMap<PathBuf, BTreeSet<String>>>,
}

impl Common {
    /// By checkout the files that do not hold the blob a scan took them for.
    pub(crate) fn misnamed(&self) -> MutexGuard<'_, BTreeMap<PathBuf, BTreeSet<String>>> {
        self.misnamed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn of(lines: Vec<Line>) -> Self {
        let folders = folders_of(lines.iter().map(|line| &*line.path));
        let rules = lines.iter().map(|line| &line.path);
        let rules = rules.filter(|path| path.ends_with(".gitignore"));
        Self {
            rules: rules.cloned().collect(),
            folders: folders.into_iter().map(Into::into).collect(),
            lines,
            misnamed: Mutex::default(),
        }
    }

    pub(super) fn at(&self, path: &str) -> Option<usize> {
        let found = self.lines.binary_search_by(|line| (*line.path).cmp(path));
        found.ok()
    }

    pub(super) fn line(&self, path: &str) -> Option<&Line> {
        self.at(path).and_then(|at| self.lines.get(at))
    }

    pub(super) fn folder(&self, path: &str) -> Option<usize> {
        self.folders
            .binary_search_by(|held| (**held).cmp(path))
            .ok()
    }
}

pub(super) fn folders_of<'a>(paths: impl Iterator<Item = &'a str>) -> BTreeSet<&'a str> {
    let mut folders = BTreeSet::from(["."]);
    for path in paths {
        for (end, _) in path.rmatch_indices('/') {
            if !folders.insert(&path[..end]) {
                break;
            }
        }
    }
    folders
}

pub(crate) trait OnLine: Clone + PartialEq {
    fn on(line: &Line) -> Self;
}

impl OnLine for Indexed {
    fn on(line: &Line) -> Self {
        Self {
            entry: line.entry.clone(),
            conflicted: false,
            skip_worktree: false,
            assumed: false,
        }
    }
}

impl OnLine for Version {
    fn on(line: &Line) -> Self {
        Self {
            digest: None,
            blob: Some(line.entry.object.clone()),
            kind: line.entry.kind(),
            dirty: false,
            conflicted: false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Over<V> {
    pub(super) common: Arc<Common>,
    pub(super) own: BTreeMap<String, Option<V>>,
}

pub(crate) type Files = Over<Version>;

pub(crate) type Look = Snapshot<Files>;

impl<V> Default for Over<V> {
    fn default() -> Self {
        Self {
            common: Arc::default(),
            own: BTreeMap::new(),
        }
    }
}

impl<V: OnLine> From<BTreeMap<String, V>> for Over<V> {
    fn from(all: BTreeMap<String, V>) -> Self {
        Self::of(Arc::default(), all)
    }
}

impl From<BTreeMap<String, FileVersion>> for Files {
    fn from(all: BTreeMap<String, FileVersion>) -> Self {
        let all = all.into_iter().map(|(path, held)| (path, held.into()));
        Self::from(all.collect::<BTreeMap<String, Version>>())
    }
}

impl Over<Indexed> {
    pub(super) fn apart_from_lines(&self) -> usize {
        let could_be_line = |held: &Indexed| {
            let looked_at = !held.conflicted && !held.skip_worktree && !held.assumed;
            looked_at && held.entry.mode != Mode::Gitlink
        };
        let own = self.own.iter();
        own.filter(|(path, held)| {
            held.as_ref().is_none_or(could_be_line) || self.common.at(path).is_some()
        })
        .count()
    }
}

impl<V: OnLine> Over<V> {
    pub(super) fn of(common: Arc<Common>, all: BTreeMap<String, V>) -> Self {
        let mut own = BTreeMap::new();
        let mut all = all.into_iter().peekable();
        for line in &common.lines {
            while let Some((path, held)) = all.next_if(|(path, _)| **path < *line.path) {
                own.insert(path, Some(held));
            }
            let held = all.next_if(|(path, _)| **path == *line.path);
            if held.as_ref().is_none_or(|(_, held)| *held != V::on(line)) {
                own.insert(line.path.to_string(), held.map(|(_, held)| held));
            }
        }
        own.extend(all.map(|(path, held)| (path, Some(held))));
        Self { common, own }
    }

    pub(crate) fn get(&self, path: &str) -> Option<V> {
        match self.own.get(path) {
            Some(own) => own.clone(),
            None => self.common.line(path).map(V::on),
        }
    }

    pub(crate) fn has(&self, path: &str) -> bool {
        let own = self.own.get(path).map(Option::is_some);
        own.unwrap_or_else(|| self.common.at(path).is_some())
    }

    /// Those that are not as their line says, and that no line has.
    pub(crate) fn apart(&self) -> impl Iterator<Item = (&str, &V)> {
        let own = self.own.iter();
        own.filter_map(|(path, held)| Some((path.as_str(), held.as_ref()?)))
    }

    pub(crate) fn len(&self) -> usize {
        let at = |path: &str| self.common.at(path).is_some();
        let own = self.own.iter();
        let (more, less) = own.fold((0, 0), |(more, less), (path, held)| match held {
            Some(_) => (more + usize::from(!at(path)), less),
            None => (more, less + usize::from(at(path))),
        });
        self.common.lines.len() + more - less
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, V)> {
        let mut lines = self.common.lines.iter().peekable();
        let mut own = self.own.iter().peekable();
        std::iter::from_fn(move || {
            loop {
                let next = lines.peek().map(|line| &*line.path);
                let Some((path, held)) =
                    own.next_if(|(path, _)| next.is_none_or(|at| ***path <= *at))
                else {
                    return lines.next().map(|line| (&*line.path, V::on(line)));
                };
                lines.next_if(|line| *line.path == **path);
                if let Some(held) = held {
                    return Some((path.as_str(), held.clone()));
                }
            }
        })
    }

    pub(crate) fn changes<'a>(&'a self, later: &'a Self) -> Vec<(&'a str, Option<V>, Option<V>)> {
        if Arc::ptr_eq(&self.common, &later.common) {
            let paths: BTreeSet<&String> = self.own.keys().chain(later.own.keys()).collect();
            let both = paths.into_iter();
            let both = both.map(|path| (path.as_str(), self.get(path), later.get(path)));
            return both.filter(|(_, was, is)| was != is).collect();
        }
        let (mut old, mut new) = (self.iter().peekable(), later.iter().peekable());
        let mut changes = Vec::new();
        while let Some(path) = match (old.peek(), new.peek()) {
            (Some((a, _)), Some((b, _))) => Some(*a.min(b)),
            (a, b) => a.or(b).map(|(path, _)| *path),
        } {
            let was = old.next_if(|(at, _)| *at == path).map(|(_, held)| held);
            let is = new.next_if(|(at, _)| *at == path).map(|(_, held)| held);
            if was != is {
                changes.push((path, was, is));
            }
        }
        changes
    }

    pub(crate) fn insert(&mut self, path: &str, held: V) {
        let line = self.common.line(path).map(V::on);
        if line.as_ref() == Some(&held) {
            self.own.remove(path);
        } else {
            self.own.insert(path.to_owned(), Some(held));
        }
    }

    pub(super) fn remove(&mut self, path: &str) {
        self.own.remove(path);
        if self.common.at(path).is_some() {
            self.own.insert(path.to_owned(), None);
        }
    }

    pub(crate) fn lends_less_than(&self, other: &Self) -> bool {
        self.common.lines.len() * 2 < other.common.lines.len()
    }

    pub(super) fn plain(&self) -> BTreeMap<String, V> {
        let all = self.iter();
        all.map(|(path, held)| (path.to_owned(), held)).collect()
    }
}

impl<V: OnLine> PartialEq for Over<V> {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.common, &other.common) {
            self.own == other.own
        } else {
            self.iter().eq(other.iter())
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Stored {
    #[serde(flatten)]
    version: FileVersion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blob: Option<(Box<str>, u64, bool)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<Box<str>>,
}

impl Files {
    pub(crate) fn common(&self) -> Arc<Common> {
        self.common.clone()
    }

    pub(crate) fn stored(&self, wanted: impl Fn(&str) -> bool) -> Vec<(&str, Stored)> {
        let all = self.iter().filter(|(path, _)| wanted(path));
        let stored = all.map(|(path, mut version)| {
            let line = self.common.line(path);
            let line = line.filter(|_| !self.own.contains_key(path));
            let blob = line.map(|Line { entry, size, .. }| {
                (entry.object.clone(), *size, entry.mode == Mode::Executable)
            });
            let id = version.blob.take().filter(|_| blob.is_none());
            let version = version.into();
            (path, Stored { version, blob, id })
        });
        stored.collect()
    }

    pub(crate) fn from_stored(all: BTreeMap<String, Stored>) -> Self {
        let mut own = BTreeMap::new();
        let mut lines = Vec::new();
        for (path, Stored { version, blob, id }) in all {
            let regular = version.kind == FileKind::Regular;
            let (Some((object, size, executable)), false) =
                (blob, version.dirty || version.conflicted)
            else {
                let version = Version {
                    blob: id,
                    ..version.into()
                };
                own.insert(path, Some(version));
                continue;
            };
            let mode = match (regular, executable) {
                (false, _) => Mode::Symlink,
                (true, true) => Mode::Executable,
                (true, false) => Mode::File,
            };
            lines.push(Line {
                path: path.into(),
                entry: Entry { object, mode },
                size,
            });
        }
        let common = Arc::new(Common::of(lines));
        Self { common, own }
    }
}

impl Serialize for Files {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for (path, file) in self.stored(|_| true) {
            map.serialize_entry(path, &file)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Files {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        BTreeMap::deserialize(deserializer).map(Self::from_stored)
    }
}

impl<F> Snapshot<F> {
    pub(crate) fn with<G>(self, files: impl FnOnce(F) -> G) -> Snapshot<G> {
        Snapshot {
            root: self.root,
            common_dir: self.common_dir,
            head: self.head,
            head_tree: self.head_tree,
            branch: self.branch,
            files: files(self.files),
            branches: self.branches,
            coverage: self.coverage,
            unobserved: self.unobserved,
            unread: self.unread,
            head_objects: self.head_objects,
            scanned_from_ms: self.scanned_from_ms,
        }
    }
}
