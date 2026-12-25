//! What the last scan of one checkout read, so the next reads only what moved.
//!
//! A file is looked at on every scan, and read again unless its file-system
//! stamp is the one it was read with. As in Git's own index, a stamp is trusted
//! only once it is older than the scan by `SETTLE`: a write in the same clock
//! tick as the read would otherwise leave no trace.

use super::{
    Candidates, Content, Entry, FileKind, Limits, Listing, Look, Mode, ReadFile, Unread, Version,
    branches, check_deadline,
    common::{Common, Line, OnLine, Over},
    head_tree, index, observe_file, open_root,
    status::{self, Place},
};
use crate::git::GitError;
use rustix::fd::OwnedFd;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// How much older than a read a change must be for its stamp to be trusted.
/// Longer than the coarsest file-system clock in use (FAT, 2 s).
const SETTLE: Duration = Duration::from_secs(3);

/// What `lstat` says of a path. Equal stamps mean the same, unchanged file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct Stamp {
    device: u64,
    inode: u64,
    links: u64,
    mode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

fn bits(field: impl TryInto<i128>) -> u64 {
    let wide: i128 = field.try_into().unwrap_or(i128::MAX);
    u64::try_from(wide & i128::from(u64::MAX)).unwrap_or(u64::MAX)
}

fn time(field: impl TryInto<i64>) -> i64 {
    field.try_into().unwrap_or(i64::MAX)
}

impl Stamp {
    fn of(stat: &rustix::fs::Stat) -> Self {
        Self {
            device: bits(stat.st_dev),
            inode: bits(stat.st_ino),
            links: bits(stat.st_nlink),
            mode: bits(stat.st_mode),
            size: bits(stat.st_size),
            modified: (time(stat.st_mtime), time(stat.st_mtime_nsec)),
            changed: (time(stat.st_ctime), time(stat.st_ctime_nsec)),
        }
    }

    pub(crate) fn is_settled(&self, now_ms: u64) -> bool {
        let settle = crate::text::test_setting::at_most("LANGSPAN_TEST_SETTLE_MS", SETTLE);
        self.settled(now_ms, settle)
    }

    /// Whether the last change was more than `settle` before `now_ms`. Some
    /// file systems keep no times for a directory (the root of an exFAT
    /// volume): such a stamp shows nothing.
    fn settled(&self, now_ms: u64, settle: Duration) -> bool {
        let limit = time(now_ms).saturating_sub(time(settle.as_millis()));
        let limit = (limit.div_euclid(1000), limit.rem_euclid(1000) * 1_000_000);
        self.modified < limit && self.changed < limit && self.changed.0 != 0
    }

    fn is_directory(&self) -> bool {
        rustix::fs::RawMode::try_from(self.mode)
            .is_ok_and(|mode| rustix::fs::FileType::from_raw_mode(mode).is_dir())
    }
}

const FEWEST: usize = 64;
const AT_ONCE: usize = 100_000;

type Mark = u64;

const NO_MARK: Mark = 0;

fn set<T>(row: &mut [T], at: Option<usize>, value: T) {
    if let Some(held) = at.and_then(|at| row.get_mut(at)) {
        *held = value;
    }
}

fn mark(stamp: Option<Stamp>) -> Mark {
    let mut hasher = std::hash::DefaultHasher::new();
    stamp.hash(&mut hasher);
    hasher.finish().max(NO_MARK + 1)
}

#[derive(Clone, Copy)]
pub(super) struct Seen {
    mark: Mark,
    trusted: bool,
}

impl Seen {
    fn still(&self, now: Option<Stamp>) -> bool {
        self.trusted && self.mark == mark(now)
    }
}

struct KeptFile {
    seen: Seen,
    content: Content,
    borrowed: bool,
}

/// The checkout and what stood at its `.git` and its index when Git was asked.
struct Found {
    place: Place,
    dot_git: Seen,
    index: Seen,
    index_written: Option<(i64, i64)>,
}

pub(crate) struct Memo {
    limits: Limits,
    /// Where Git reads a copy of the index: it answers more than one question
    /// from it, whatever happens to the index meanwhile.
    aside: Option<PathBuf>,
    found: Option<Found>,
    listing: Option<Listing>,
    candidates: Option<Candidates>,
    common: Arc<Common>,
    /// By position the files that are as their line says; the others are in `files`.
    marks: Vec<Mark>,
    spare: usize,
    /// Fewer unread files than this take less time to read than to ask Git about.
    fewest: usize,
    /// The folders with a listed file, and those below them with no file yet.
    folders: (Vec<Mark>, BTreeMap<String, Mark>),
    files: HashMap<String, KeptFile>,
    refs: Vec<Option<Stamp>>,
    /// What the last scan had no time to read. Until nothing is, the files read
    /// before are not looked at again.
    left: HashSet<String>,
    doubted: BTreeSet<String>,
    published: Option<Arc<Look>>,
    relisted: bool,
    left_since_listed: HashSet<String>,
    left_in_look_before: HashSet<String>,
    pub(super) held_moves: bool,
    /// The wall clock when this scan began, in milliseconds. Zero trusts no
    /// stamp.
    now_ms: u64,
    asked_ms: u64,
    pub(crate) borrowed_young: bool,
    began: Instant,
    /// The longest a scan reads files, or four times what the rest of it takes,
    /// at most eight times this. Without one, half of its deadline.
    slice: Option<Duration>,
    assembling: Duration,
    pub(crate) settle: Duration,
    #[cfg(test)]
    stamped: std::cell::Cell<usize>,
    #[cfg(test)]
    pub(crate) reads: usize,
    #[cfg(test)]
    looks: usize,
    #[cfg(test)]
    meanwhile: Option<fn(&Path)>,
}

impl Default for Memo {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            aside: None,
            found: None,
            listing: None,
            candidates: None,
            common: Arc::default(),
            marks: Vec::new(),
            spare: 1024,
            fewest: usize::MAX,
            folders: Default::default(),
            files: HashMap::new(),
            refs: Vec::new(),
            left: HashSet::new(),
            doubted: BTreeSet::new(),
            published: None,
            relisted: true,
            left_since_listed: HashSet::new(),
            left_in_look_before: HashSet::new(),
            held_moves: false,
            now_ms: 0,
            asked_ms: 0,
            borrowed_young: false,
            began: Instant::now(),
            slice: None,
            assembling: Duration::ZERO,
            settle: SETTLE,
            #[cfg(test)]
            stamped: Default::default(),
            #[cfg(test)]
            reads: 0,
            #[cfg(test)]
            looks: 0,
            #[cfg(test)]
            meanwhile: None,
        }
    }
}

struct Waiting {
    rank: Rank,
    path: String,
    stamp: Option<Stamp>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Gone,
    Changed,
    Unread,
}

impl Memo {
    pub(super) fn within(limits: Limits) -> Self {
        Self {
            limits,
            spare: usize::MAX,
            ..Self::default()
        }
    }

    pub(crate) fn sliced(aside: PathBuf, slice: Duration) -> Self {
        Self {
            aside: Some(aside),
            slice: Some(slice),
            fewest: FEWEST,
            ..Self::default()
        }
    }

    pub(crate) fn repository(&self) -> Option<PathBuf> {
        let found = self.found.as_ref()?;
        Some(found.place.identity.common_dir.clone())
    }

    pub(crate) fn knowing(self, common: Arc<Common>) -> Self {
        Self {
            marks: vec![NO_MARK; common.lines.len()],
            common,
            ..self
        }
    }

    pub(crate) fn begin(&mut self, now_ms: u64) {
        (self.now_ms, self.began) = (now_ms, Instant::now());
        self.left_since_listed.clear();
        let root = self.found.as_ref().map(|found| &found.place.identity.root);
        let misnamed = root.and_then(|root| self.common.misnamed().remove(root));
        self.doubt(misnamed.into_iter().flatten());
    }

    /// The next scan reads `paths`, whatever their stamps and Git say.
    pub(crate) fn doubt(&mut self, paths: impl IntoIterator<Item = String>) {
        for path in paths {
            let mark = self.common.at(&path).and_then(|at| self.marks.get_mut(at));
            if let Some(mark) = mark.filter(|mark| **mark != NO_MARK) {
                *mark = mark.wrapping_add(1).max(NO_MARK + 1);
            } else if let Some(kept) = self.files.get_mut(&path) {
                kept.seen.trusted = false;
            } else {
                continue;
            }
            self.doubted.insert(path);
        }
    }

    fn seen(&self, stamp: Option<Stamp>) -> Seen {
        Seen {
            mark: mark(stamp),
            trusted: stamp.is_none_or(|stamp| stamp.settled(self.now_ms, self.settle)),
        }
    }

    pub(super) fn look(
        &mut self,
        root: &Path,
        deadline: Instant,
        others: &[&Self],
    ) -> Result<(), GitError> {
        self.asked_ms = self.now_ms;
        crate::git::agents::see(root, deadline)?;
        let within = (deadline, self.limits);
        let dot_git = stamp_of(&root.join(".git"));
        let held = self.found.take().filter(|found| {
            std::fs::canonicalize(root).ok().as_ref() == Some(&found.place.identity.root)
                && found.dot_git.mark == mark(dot_git)
        });
        let known = held.is_some();
        let mut found = match held {
            Some(found) => found,
            None => Found {
                place: Place::of(root, within)?,
                dot_git: self.seen(dot_git),
                index: self.seen(None),
                index_written: None,
            },
        };
        let stamp = stamp_of(&found.place.index);
        let old = self.listing.take().filter(|_| known);
        let aside = self.aside.as_ref();
        let aside = aside.filter(|aside| copy_as_old(&found.place.index, aside).is_ok());
        let still = |found: &Found| stamp_of(&found.place.index) == stamp;
        let moved = !known || !found.index.still(stamp) || !still(&found);
        let at = aside.unwrap_or(&found.place.index).clone();
        let place = &found.place;
        let root = &place.identity.root;
        let settings = crate::git::settings(root, deadline)?;
        let same = |old: &&Listing| {
            !moved
                && !settings.sparse
                && !old
                    .index
                    .own
                    .values()
                    .flatten()
                    .any(|entry| entry.skip_worktree)
        };
        let index = match old.as_ref().filter(same) {
            Some(old) => old.index.clone(),
            None => {
                let new = index(root, &at, deadline)?;
                let new = Arc::new(Over::of(self.common.clone(), new));
                let same = old.as_ref().map(|old| &old.index);
                same.filter(|old| **old == new).cloned().unwrap_or(new)
            }
        };
        let last = others.iter().filter_map(|other| other.listing.as_ref());
        let known: Vec<_> = match &old {
            Some(old) => vec![&*old.branches],
            None => last.map(|listing| &*listing.branches).collect(),
        };
        let mut branches = branches(root, &known, deadline)?;
        let status = status::ask(place, &settings.no_filters, &at, deadline)?;
        let head_tree = head_tree(root, status.head.as_ref(), &branches, within)?;
        let on = branches
            .iter_mut()
            .find(|on| Some(&on.name) == status.branch.as_ref());
        if let (Some(on), Some(commit), Some(tree)) = (on, &status.head, &head_tree) {
            (on.commit, on.tree) = (commit.clone(), tree.clone());
        }
        let listing = Listing {
            head_tree,
            branches,
            index,
            status,
        };
        found.index = self.seen(stamp);
        found.index_written = stamp.map(|stamp| stamp.modified);
        if aside.is_none() && !still(&found) {
            return Err("Git repository metadata changed during observation; observation is incomplete; retry".into());
        }
        self.found = Some(found);
        self.list(old, listing, others);
        #[cfg(test)]
        (self.looks += 1);
        #[cfg(test)]
        if let (Some(meanwhile), Some(found)) = (self.meanwhile, &self.found) {
            meanwhile(&found.place.identity.root);
        }
        Ok(())
    }

    fn list(&mut self, old: Option<Listing>, listing: Listing, others: &[&Self]) {
        let same = old.as_ref().is_some_and(|old| old.lists(&listing));
        if let Some(old) = old.as_ref().filter(|_| !same && !self.left.is_empty()) {
            let files = self.files.keys();
            let moved = files.filter(|path| old.index.get(path) != listing.index.get(path));
            self.left.extend(moved.cloned());
        }
        self.relisted |= !same || !old.is_some_and(|old| old.refs() == listing.refs());
        let otherwise = listing.index.own.keys();
        for path in otherwise.chain(listing.status.reported.keys()) {
            set(&mut self.marks, self.common.at(path), NO_MARK);
        }
        self.listing = Some(listing);
        self.move_closer(others);
        if let Some(listing) = &self.listing {
            let candidates = listing.candidates(&self.marks);
            let there = |path: &String| candidates.paths.contains(path) && listing.has(path);
            self.files.retain(|path, _| there(path));
            self.candidates = Some(candidates);
        }
    }

    fn move_closer(&mut self, others: &[&Self]) {
        let Some(listing) = &self.listing else {
            return;
        };
        let lent = !self.marks.is_empty() && self.marks.iter().all(|mark| *mark == NO_MARK);
        let apart = listing.index.apart_from_lines();
        if !lent && apart <= self.room(&self.common) {
            return;
        }
        let mut near: Vec<&Arc<Common>> = Vec::new();
        for other in others {
            let known = near.iter().any(|near| Arc::ptr_eq(near, &other.common));
            if !known && !Arc::ptr_eq(&other.common, &self.common) && !other.common.lines.is_empty()
            {
                near.push(&other.common);
            }
        }
        if near.is_empty() {
            return;
        }
        let index = listing.index.plain();
        let near = near
            .into_iter()
            .map(|near| Over::of(near.clone(), index.clone()));
        let near = near.map(|index| (index.apart_from_lines(), index));
        let nearest = near.min_by_key(|(apart, _)| *apart);
        let limit = if lent { apart } else { apart / 2 };
        if let Some((_, index)) = nearest.filter(|(apart, _)| *apart <= limit) {
            self.share(Arc::new(index));
        }
    }

    /// How many files new lines would take in, and how many lines they would drop.
    fn apart(&self) -> usize {
        let Some(listing) = &self.listing else {
            return 0;
        };
        let mut idle = self.marks.iter().filter(|mark| **mark == NO_MARK).count();
        let mut more = 0;
        for (path, kept) in &self.files {
            if self.as_line(path, &kept.content) {
                idle = idle.saturating_sub(1);
            } else if listing.could_be_line(path, &kept.content) {
                more += 1;
            }
        }
        more + idle
    }

    fn room(&self, common: &Common) -> usize {
        self.spare.saturating_add(common.lines.len() / 16)
    }

    fn share(&mut self, index: Arc<Over<super::Indexed>>) {
        self.relisted = true;
        let old = std::mem::replace(&mut self.common, index.common.clone());
        let marks = vec![NO_MARK; self.common.lines.len()];
        let marks = std::mem::replace(&mut self.marks, marks);
        let (folders, mut others) = std::mem::take(&mut self.folders);
        others.extend(old.folders.iter().map(|path| path.to_string()).zip(folders));
        let folders = self.common.folders.iter();
        let folders = folders.map(|path| others.remove(&**path).unwrap_or(NO_MARK));
        self.folders.0 = folders.collect();
        others.retain(|_, mark| *mark != NO_MARK);
        self.folders.1 = others;
        if let Some(listing) = &mut self.listing {
            listing.index = index;
        }
        for (line, mark) in old.lines.iter().zip(marks) {
            if mark == NO_MARK {
                continue;
            }
            let kept = KeptFile {
                seen: Seen {
                    mark,
                    trusted: true,
                },
                content: Content::Read(line.read()),
                borrowed: true,
            };
            self.files.insert(line.path.to_string(), kept);
        }
        for (path, kept) in std::mem::take(&mut self.files) {
            self.keep(path, kept);
        }
    }

    fn on_line(&self, path: &str) -> Option<&Line> {
        let line = self.common.line(path)?;
        let mark = self.marks.get(self.common.at(path)?)?;
        (*mark != NO_MARK).then_some(line)
    }

    fn as_line(&self, path: &str, content: &Content) -> bool {
        self.common.line(path).is_some_and(|line| {
            let unchanged = self.listing.as_ref().and_then(|on| on.unchanged(path));
            unchanged.is_some_and(|entry| entry == line.entry)
                && matches!(content, Content::Read(read)
                    if ReadFile { digest: None, ..read.clone() } == line.read())
        })
    }

    fn keep(&mut self, path: String, kept: KeptFile) {
        let at = self.common.at(&path);
        if kept.seen.trusted && self.as_line(&path, &kept.content) {
            set(&mut self.marks, at, kept.seen.mark);
            self.files.remove(&path);
        } else {
            set(&mut self.marks, at, NO_MARK);
            self.files.insert(path, kept);
        }
    }

    fn lends(&self, path: &str, object: &str) -> Option<ReadFile> {
        let line = self.common.line(path);
        if let Some(line) = line.filter(|line| *line.entry.object == *object) {
            return Some(line.read());
        }
        match &self.files.get(path)?.content {
            Content::Read(read) if read.blob.as_deref() == Some(object) => Some(read.clone()),
            _ => None,
        }
    }

    fn gather(&mut self, candidates: &mut Candidates, others: &[&Self]) {
        if self.left.is_empty() && self.apart() > self.room(&self.common) {
            self.move_closer(others);
            let apart = self.apart();
            if apart > self.room(&self.common) {
                self.write_lines();
            }
            if let Some(listing) = &self.listing {
                *candidates = listing.candidates(&self.marks);
            }
        }
        let listing = self.listing.as_ref();
        let staged = |path: &str| listing.is_some_and(|listing| listing.staged(path));
        candidates
            .paths
            .retain(|path| self.on_line(path).is_none() || staged(path));
    }

    fn write_lines(&mut self) {
        let Some(listing) = &self.listing else {
            return;
        };
        let line = |(path, indexed): (&str, super::Indexed)| {
            let read = match self.on_line(path) {
                Some(line) => line.read(),
                None => match &self.files.get(path)?.content {
                    content @ Content::Read(read) if listing.could_be_line(path, content) => {
                        read.clone()
                    }
                    _ => return None,
                },
            };
            Some(Line {
                path: path.into(),
                entry: indexed.entry,
                size: read.size,
            })
        };
        let lines: Vec<_> = listing.index.iter().filter_map(line).collect();
        let index = Over::of(Arc::new(Common::of(lines)), listing.index.plain());
        self.share(Arc::new(index));
    }

    pub(super) fn read(
        &mut self,
        named: Option<&[String]>,
        deadline: Instant,
        others: &[&Self],
    ) -> Result<Option<Look>, GitError> {
        let unlisted = || GitError::from("Git listing is missing; observation is incomplete");
        let found = self.found.as_ref().ok_or_else(unlisted)?;
        let folder = open_root(&found.place.identity.root)?;
        let mut candidates = self.candidates.take().ok_or_else(unlisted)?;
        let waiting = self.waiting(&folder, &mut candidates.paths, named);
        self.borrowed_young = false;
        self.left_in_look_before = std::mem::take(&mut self.left_since_listed);
        let settled = waiting.is_empty() && self.left.is_empty() && !self.relisted;
        let done = if settled && self.published.is_some() {
            Ok(None)
        } else {
            let waiting = self.borrow_unchanged(others, &folder, waiting, deadline);
            let read = self.read_all(&folder, waiting, &mut candidates.paths, deadline);
            let began = Instant::now();
            self.gather(&mut candidates, others);
            let whole = read.and_then(|()| self.assemble(&candidates).map(Some));
            self.assembling = began.elapsed();
            whole
        };
        self.candidates = Some(candidates);
        done
    }

    /// Git goes by a file's times and size, so an unchanged one need not hold the
    /// blob's bytes: line endings change their number, and for what else can
    /// Git is asked. What nobody has read is then taken as the blob itself,
    /// unless the file is as young as the index, where Git's times show nothing.
    fn borrow_unchanged(
        &mut self,
        others: &[&Self],
        folder: &OwnedFd,
        waiting: Vec<Waiting>,
        deadline: Instant,
    ) -> Vec<Waiting> {
        let (Some(found), Some(listing)) = (&self.found, &self.listing) else {
            return waiting;
        };
        let known = |file: &Waiting| {
            let entry = listing.unchanged(&file.path)?;
            let regular = matches!(entry.mode, Mode::File | Mode::Executable);
            if !regular || self.doubted.contains(&file.path) {
                return None;
            }
            let own = (file.rank == Rank::Unread).then_some(&*self);
            let mut all = own.into_iter().chain(others.iter().copied());
            let read = all.find_map(|other| other.lends(&file.path, &entry.object));
            Some((entry, read))
        };
        let known: Vec<_> = waiting.iter().map(known).collect();
        let unread = waiting.iter().zip(&known).filter_map(|(file, known)| {
            let (entry, read) = known.as_ref()?;
            (file.rank == Rank::Unread && read.is_none()).then(|| entry.object.clone())
        });
        let sizes = self.sizes_in_git(unread.take(AT_ONCE).collect(), deadline);
        let lent = |(file, known): (&Waiting, Option<(Entry, Option<ReadFile>)>)| {
            let (entry, read) = known?;
            let executable = entry.mode == Mode::Executable;
            let stamp = stamp_below(folder, &file.path)?;
            let as_blob = || {
                let size = *sizes.get(&entry.object)?;
                if size > self.limits.max_file_bytes as u64 {
                    return None;
                }
                let older = Some(stamp.modified) < found.index_written;
                (file.rank == Rank::Unread && older).then(|| ReadFile {
                    digest: None,
                    size,
                    kind: FileKind::Regular,
                    executable,
                    blob: Some(entry.object.clone()),
                })
            };
            let read = read.or_else(as_blob)?;
            let as_asked = stamp.settled(self.asked_ms, Duration::ZERO);
            (as_asked && stamp.links == 1 && stamp.size == read.size).then(|| {
                let kind = FileKind::Regular;
                let read = ReadFile {
                    kind,
                    executable,
                    ..read
                };
                (stamp, read)
            })
        };
        let lent: Vec<_> = waiting.iter().zip(known).map(lent).collect();
        if lent.iter().all(Option::is_none) {
            return waiting;
        }
        let paths = waiting.iter().map(|file| &*file.path);
        let root = &found.place.identity.root;
        let Ok(rewritten) = status::rewritten_paths(root, paths, deadline) else {
            return waiting;
        };
        let mut unread = Vec::new();
        for (file, lent) in waiting.into_iter().zip(lent) {
            let Some((stamp, read)) = lent.filter(|_| !rewritten.contains(&file.path)) else {
                unread.push(file);
                continue;
            };
            let trusted = stamp.settled(self.asked_ms, self.settle);
            self.borrowed_young |= !trusted;
            self.relisted = true;
            let kept = KeptFile {
                seen: Seen {
                    mark: mark(Some(stamp)),
                    trusted,
                },
                content: Content::Read(read),
                borrowed: true,
            };
            self.keep(file.path, kept);
        }
        unread
    }

    fn sizes_in_git(&self, blobs: Vec<Box<str>>, deadline: Instant) -> HashMap<Box<str>, u64> {
        let Some(found) = self.found.as_ref().filter(|_| blobs.len() >= self.fewest) else {
            return HashMap::new();
        };
        let arguments = super::raw(&["cat-file", "--buffer", "--batch-check=%(objectsize)"]);
        let asked = blobs.iter().flat_map(|blob| [blob, "\n"]).collect();
        let root = &found.place.identity.root;
        let told = crate::git::run_with_input(root, &arguments, &[], asked, deadline, usize::MAX);
        let told = told.map(|(_, told)| told).unwrap_or_default();
        let sizes = told.split(|byte| *byte == b'\n');
        let sizes = sizes.map(|size| std::str::from_utf8(size).ok()?.parse().ok());
        let sizes = blobs.into_iter().zip(sizes);
        sizes
            .filter_map(|(blob, size)| Some((blob, size?)))
            .collect()
    }

    fn read_all(
        &mut self,
        folder: &OwnedFd,
        waiting: Vec<Waiting>,
        paths: &mut BTreeSet<String>,
        deadline: Instant,
    ) -> Result<(), GitError> {
        let went_on = !self.left.is_empty();
        self.left = self.read_waiting(folder, waiting, deadline)?;
        if went_on && self.left.is_empty() {
            let since = self.waiting(folder, paths, None);
            self.left = self.read_waiting(folder, since, deadline)?;
        }
        Ok(())
    }

    fn waiting(
        &mut self,
        folder: &OwnedFd,
        paths: &mut BTreeSet<String>,
        named: Option<&[String]>,
    ) -> Vec<Waiting> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        let mut waiting = Vec::new();
        let lines = self.marks.len();
        let look_at = |at: usize| {
            let line = self.common.lines.get(at).zip(self.marks.get_mut(at));
            let Some((line, was)) = line.filter(|(_, was)| **was != NO_MARK) else {
                return;
            };
            #[cfg(test)]
            self.stamped.set(self.stamped.get() + 1);
            let stamp = stamp_below(folder, &line.path);
            let rank = if mark(stamp) != *was {
                *was = NO_MARK;
                stamp.map_or(Rank::Gone, |_| Rank::Changed)
            } else {
                return;
            };
            let path = line.path.to_string();
            paths.insert(path.clone());
            waiting.push(Waiting { rank, path, stamp });
        };
        match named {
            Some(named) => named
                .iter()
                .filter_map(|path| self.common.at(path))
                .for_each(look_at),
            None if self.left.is_empty() => (0..lines).for_each(look_at),
            None => {}
        }
        let met: HashSet<String> = waiting.iter().map(|file| file.path.clone()).collect();
        let asked = |path: &&String| named.is_none_or(|named| named.contains(path));
        for path in paths.iter().filter(|path| listing.has(path)).filter(asked) {
            if met.contains(path) || self.on_line(path).is_some() {
                continue;
            }
            let kept = self.files.get(path);
            let reported = listing.status.reported.get(path);
            let later = kept.is_some() && reported.is_none() && !self.left.contains(path);
            if later && !self.left.is_empty() {
                continue;
            }
            #[cfg(test)]
            self.stamped
                .set(self.stamped.get() + usize::from(kept.is_some()));
            let stamp = kept.and_then(|_| stamp_below(folder, path));
            let gone = reported == Some(&true);
            let vouched = |kept: &KeptFile| match (&kept.content, listing.unchanged(path)) {
                (Content::Read(read), Some(entry)) => read.blob.as_ref() == Some(&entry.object),
                _ => false,
            };
            let as_was = |kept: &KeptFile| {
                kept.seen.still(stamp)
                    && (!kept.borrowed || vouched(kept))
                    && (!gone || matches!(kept.content, Content::Missing))
            };
            let rank = match kept {
                Some(kept) if !as_was(kept) && stamp.is_none() => Rank::Gone,
                Some(kept) if !as_was(kept) => Rank::Changed,
                Some(_) => continue,
                None if gone => Rank::Gone,
                None if listing.changed(path) => Rank::Changed,
                None => Rank::Unread,
            };
            let path = path.clone();
            waiting.push(Waiting { rank, path, stamp });
        }
        waiting.sort_by(|a, b| (a.rank, &a.path).cmp(&(b.rank, &b.path)));
        waiting
    }

    /// Read `waiting` in order, and say which are left unread. One file is read
    /// even past the slice, one slice past the deadline: every scan gets further.
    fn read_waiting(
        &mut self,
        folder: &OwnedFd,
        waiting: Vec<Waiting>,
        deadline: Instant,
    ) -> Result<HashSet<String>, GitError> {
        let now = Instant::now();
        let half = deadline.saturating_duration_since(now) / 2;
        let spent = self.began.elapsed() + self.assembling;
        let slice = self
            .slice
            .map(|slice| slice.max((spent * 4).min(slice * 8)));
        let least = self.slice.unwrap_or_default();
        let until = now + slice.unwrap_or(half).min(half).max(least);
        let deadline = deadline.max(until);
        check_deadline(deadline)?;
        let object_length = self.found.as_ref().map(|found| found.place.object_length);
        let mut bytes = Vec::new();
        let mut left = HashSet::with_capacity(waiting.len());
        let mut ends = deadline;
        let mut over = false;
        for mut file in waiting {
            let gone = file.rank == Rank::Gone;
            if !gone {
                over = over || Instant::now() >= ends;
                ends = until;
            }
            let content = if over {
                None
            } else {
                if file.stamp.is_none() {
                    file.stamp = stamp_below(folder, &file.path);
                }
                #[cfg(test)]
                (self.reads += 1);
                match observe_file(
                    folder,
                    &file.path,
                    deadline,
                    self.limits,
                    object_length,
                    &mut bytes,
                ) {
                    Err(_) if Instant::now() >= deadline => None,
                    read => read?,
                }
            };
            let Some(content) = content else {
                left.insert(file.path);
                continue;
            };
            if matches!(content, Content::Missing) && self.just_left(&file.path) {
                left.insert(file.path);
                continue;
            }
            let mut seen = self.seen(file.stamp);
            seen.trusted &= stamp_below(folder, &file.path) == file.stamp;
            let kept = KeptFile {
                seen,
                content,
                borrowed: false,
            };
            self.doubted.remove(&file.path);
            self.keep(file.path, kept);
            self.relisted = true;
        }
        Ok(left)
    }

    fn just_left(&mut self, path: &str) -> bool {
        let Some(listing) = &self.listing else {
            return false;
        };
        let known = match self.files.get(path) {
            Some(kept) => !matches!(kept.content, Content::Missing),
            None => {
                let had = listing.index.has(path) || self.common.at(path).is_some();
                had || self.moving()
            }
        };
        let listed_again = self.left_in_look_before.contains(path);
        known
            && !listed_again
            && listing.status.reported.get(path) != Some(&true)
            && self.left_since_listed.insert(path.to_owned())
    }

    pub(super) fn settled(&self) -> bool {
        self.left_since_listed.is_empty()
    }

    fn moving(&self) -> bool {
        !self.left_since_listed.is_empty() || !self.left_in_look_before.is_empty()
    }

    fn without_halves_of_moves(&self, mut look: Look) -> Look {
        let Some(last) = &self.published else {
            return look;
        };
        let there = |version: &Option<Version>| {
            let version = version.as_ref();
            version.is_some_and(|version| version.kind != FileKind::Missing)
        };
        let changes = last.files.changes(&look.files).into_iter();
        let moving: Vec<_> = changes
            .filter(|(_, was, is)| there(was) != there(is))
            .map(|(path, ..)| path.to_owned())
            .collect();
        for path in moving {
            look.files.remove(&path);
            look.head_objects.remove(&path);
            look.unread.insert(path.clone(), Unread::Changed);
            look.coverage.omitted += u64::from(look.unobserved.insert(path));
        }
        look
    }

    fn assemble(&self, candidates: &Candidates) -> Result<Look, GitError> {
        let (Some(found), Some(listing)) = (&self.found, &self.listing) else {
            return Err("Git listing is missing; observation is incomplete".into());
        };
        let text = |path: &Path, error: &'static str| path.to_str().map(str::to_owned).ok_or(error);
        let identity = &found.place.identity;
        let mut snapshot = Look {
            root: text(&identity.root, "workspace root is not UTF-8")?,
            common_dir: text(&identity.common_dir, "Git common directory is not UTF-8")?,
            head: listing.status.head.clone(),
            head_tree: listing.head_tree.clone(),
            branch: listing.status.branch.clone(),
            branches: listing.branches.clone(),
            coverage: candidates.coverage.clone(),
            unobserved: candidates.unobserved.clone(),
            ..Look::default()
        };
        let mut files: BTreeMap<String, Option<Version>> = BTreeMap::new();
        for (line, mark) in self.common.lines.iter().zip(&self.marks) {
            if *mark == NO_MARK {
                files.insert(line.path.to_string(), None);
            }
        }
        for path in &candidates.paths {
            let line = self.on_line(path);
            let on_line = line.map(|line| Content::Read(line.read()));
            let kept = self.files.get(path).map(|kept| &kept.content);
            let content = on_line.as_ref().or(kept);
            let reason = if self.left.contains(path) {
                snapshot.coverage.omitted += 1;
                if listing.changed(path) {
                    Unread::Changed
                } else {
                    Unread::Omitted
                }
            } else if let Some(Content::TooLarge) = content {
                snapshot.coverage.too_large += 1;
                name(&mut snapshot.coverage.too_large_paths, path);
                Unread::TooLarge
            } else if let Some(Content::Unreadable) = content {
                snapshot.coverage.unreadable += 1;
                name(&mut snapshot.coverage.unreadable_paths, path);
                Unread::Omitted
            } else {
                let (version, object) = listing.version(path, content);
                snapshot
                    .head_objects
                    .extend(object.map(|object| (path.clone(), object)));
                let line = self.common.line(path);
                if line.is_some_and(|line| Version::on(line) == version) {
                    files.remove(path);
                } else {
                    files.insert(path.clone(), Some(version));
                }
                continue;
            };
            snapshot.unread.insert(path.clone(), reason);
            snapshot.unobserved.insert(path.clone());
        }
        snapshot.files = Over {
            common: self.common.clone(),
            own: files,
        };
        Ok(snapshot)
    }

    pub(super) fn refs(&self) -> Vec<PathBuf> {
        let (Some(found), Some(listing)) = (&self.found, &self.listing) else {
            return Vec::new();
        };
        let (index, common) = (&found.place.index, &found.place.identity.common_dir);
        let heads = common.join("refs/heads");
        let mut refs = vec![
            index.clone(),
            index.with_file_name("HEAD"),
            index.with_file_name("reftable/tables.list"),
            common.join("reftable/tables.list"),
            common.join("packed-refs"),
        ];
        let branches = listing
            .branches
            .iter()
            .map(|branch| heads.join(&branch.name));
        refs.extend(branches.filter_map(|branch| branch.parent().map(Path::to_path_buf)));
        refs.dedup();
        refs
    }

    /// What the file system says of all that decides which files there are. While
    /// it is the same only such things as a setting can have changed that.
    pub(crate) fn glance(&mut self) -> Option<u64> {
        self.glance_and_age().map(|(glance, _)| glance)
    }

    pub(crate) fn glance_at_rest(&mut self) -> Option<u64> {
        let (glance, at_rest) = self.glance_and_age()?;
        at_rest.then_some(glance)
    }

    fn glance_and_age(&mut self) -> Option<(u64, bool)> {
        let (asked_ms, settle) = (self.asked_ms, self.settle);
        let mut at_rest = true;
        let mut aged = |stamp: Option<Stamp>| {
            at_rest &= stamp.is_some_and(|stamp| stamp.settled(asked_ms, settle));
            stamp
        };
        let found = self.found.as_ref()?;
        let until = Instant::now() + SETTLE;
        crate::git::agents::see(&found.place.identity.root, until).ok()?;
        let candidates = self.candidates.as_ref()?;
        let root = open_root(&found.place.identity.root).ok()?;
        let mut seen = std::hash::DefaultHasher::new();
        let rules = |path: &&String| path.ends_with(".gitignore");
        for path in candidates.paths.iter().filter(rules) {
            aged(stamp_below(&root, path)).hash(&mut seen);
        }
        let common = &self.common;
        for path in common
            .rules
            .iter()
            .filter(|path| self.on_line(path).is_some())
        {
            aged(stamp_below(&root, path)).hash(&mut seen);
        }
        let stamp = |path: &str| mark(aged(stamp_below(&root, path)));
        watch(&root, stamp, common, &candidates.folders, &mut self.folders);
        self.folders.hash(&mut seen);
        self.refs = stamps(&self.refs());
        self.refs.hash(&mut seen);
        for stamp in self.refs.iter().flatten() {
            aged(Some(*stamp));
        }
        Some((seen.finish(), at_rest))
    }

    pub(super) fn may_look_at(&self, named: &[String]) -> bool {
        let (Some(found), Some(listing)) = (&self.found, &self.listing) else {
            return false;
        };
        let Ok(root) = open_root(&found.place.identity.root) else {
            return false;
        };
        let there = |path: &String| {
            let stamp = stamp_below(&root, path);
            let rules = path.ends_with(".gitignore");
            !rules && listing.has(path) && stamp.is_some_and(|stamp| !stamp.is_directory())
        };
        let read = self.left.is_empty() && !self.held_moves;
        read && self.published.is_some()
            && self.refs == stamps(&self.refs())
            && named.iter().all(there)
    }

    pub(crate) fn knows(&self, untracked: &BTreeSet<String>) -> bool {
        let listing = self.listing.as_ref();
        listing.is_some_and(|listing| listing.status.untracked == *untracked)
    }

    pub(super) fn publish(&mut self, snapshot: Option<Look>) -> Arc<Look> {
        self.held_moves = !self.settled() && !self.held_moves;
        self.relisted = self.held_moves;
        let snapshot = match snapshot {
            Some(snapshot) if self.held_moves => Some(self.without_halves_of_moves(snapshot)),
            snapshot => snapshot,
        };
        let given = match (self.published.take(), snapshot) {
            (Some(last), Some(new))
                if *last != new || !Arc::ptr_eq(&last.files.common, &new.files.common) =>
            {
                Arc::new(new)
            }
            (Some(last), _) => last,
            (None, new) => Arc::new(new.unwrap_or_default()),
        };
        self.published = Some(given.clone());
        given
    }
}

pub(super) fn name(named: &mut Vec<String>, path: &str) {
    if named.len() < langspan_core::COVERAGE_PATHS {
        named.push(path.to_owned());
    }
}

/// As old as well: Git reads a file again that is not older than its index.
fn copy_as_old(index: &Path, to: &Path) -> std::io::Result<()> {
    let mut index = std::fs::File::open(index)?;
    let modified = index.metadata()?.modified()?;
    let mut to = std::fs::File::create(to)?;
    std::io::copy(&mut index, &mut to)?;
    to.set_modified(modified)
}

#[cfg(test)]
thread_local! {
    pub(crate) static STAMPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn stamp_below(root: &OwnedFd, path: &str) -> Option<Stamp> {
    #[cfg(test)]
    STAMPED.set(STAMPED.get() + 1);
    rustix::fs::statat(root, path, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
        .ok()
        .as_ref()
        .map(Stamp::of)
}

/// Of a folder with files Git lists none of, all is ignored: it is not watched.
fn watch(
    root: &OwnedFd,
    mut stamp: impl FnMut(&str) -> Mark,
    common: &Common,
    listed: &BTreeSet<String>,
    (row, others): &mut (Vec<Mark>, BTreeMap<String, Mark>),
) {
    let mut moved = Vec::new();
    row.resize(common.folders.len(), NO_MARK);
    for (path, was) in common.folders.iter().zip(row.iter_mut()) {
        if stamp(path) != *was {
            *was = NO_MARK;
            moved.push(path.to_string());
        }
    }
    others.retain(|path, was| {
        let same = stamp(path) == *was;
        if !same {
            moved.push(path.clone());
        }
        same
    });
    let new = listed.iter().filter(|path| !others.contains_key(*path));
    moved.extend(new.cloned());
    while let Some(path) = moved.pop() {
        let at = common.folder(&path);
        let known = at
            .and_then(|at| row.get(at))
            .is_some_and(|was| *was != NO_MARK);
        if known || others.contains_key(&path) {
            continue;
        }
        let stamp = stamp(&path);
        let (within, files) = folders_in(root, &path).unwrap_or((Vec::new(), true));
        if at.is_some() {
            set(row, at, stamp);
            moved.extend(within);
        } else if !files || listed.contains(&path) {
            others.insert(path, stamp);
            moved.extend(within);
        }
    }
}

fn folders_in(root: &OwnedFd, path: &str) -> Option<(Vec<String>, bool)> {
    use rustix::fs::{Dir, FileType, Mode, OFlags};
    let how = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let folder = rustix::fs::openat(root, path, how, Mode::empty()).ok()?;
    let (mut folders, mut files) = (Vec::new(), false);
    for entry in Dir::new(folder).ok()? {
        let entry = entry.ok()?;
        match entry.file_name().to_str() {
            Ok("." | "..") => {}
            Ok(name) if name != ".git" && entry.file_type() == FileType::Directory => {
                folders.push(match path {
                    "." => name.to_owned(),
                    _ => format!("{path}/{name}"),
                });
            }
            _ => files = true,
        }
    }
    Some((folders, files))
}

/// Git makes and removes lock files in its own directory all the time; the
/// files that matter there are stamped by name, so its own stamp has no times.
pub(super) fn stamps(paths: &[PathBuf]) -> Vec<Option<Stamp>> {
    paths.iter().map(|path| stamp_of(path)).collect()
}

pub(crate) fn stamp_of(path: &Path) -> Option<Stamp> {
    #[cfg(test)]
    STAMPED.set(STAMPED.get() + 1);
    let stat = rustix::fs::lstat(path).ok()?;
    let mut stamp = Stamp::of(&stat);
    if path.ends_with(".git") && stamp.is_directory() {
        (stamp.links, stamp.size) = (0, 0);
        (stamp.modified, stamp.changed) = ((0, 0), (0, 0));
    }
    Some(stamp)
}

#[cfg(test)]
#[path = "memo_tests.rs"]
pub(crate) mod tests;
