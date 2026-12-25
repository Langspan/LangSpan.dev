//! What the last scan of one checkout read, so the next reads only what moved.
//!
//! A file is looked at on every scan, and read again unless its file-system
//! stamp is the one it was read with. As in Git's own index, a stamp is trusted
//! only once it is older than the scan by `SETTLE`: a write in the same clock
//! tick as the read would otherwise leave no trace.

use super::{
    Candidates, Content, FileKind, Limits, Listing, Mode, ReadFile, Snapshot, Unread, branches,
    check_deadline, head_tree, index, observe_file, open_root,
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
/// Everything is read again after this long even when no stamp moved, for what
/// no stamp shows: a write through a memory map that is still open.
const AUDIT_EVERY: Duration = Duration::from_secs(30 * 60);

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

#[derive(Clone, Copy)]
pub(super) struct Seen {
    stamp: Option<Stamp>,
    trusted: bool,
}

impl Seen {
    fn still(&self, now: Option<Stamp>) -> bool {
        self.trusted && self.stamp == now
    }
}

struct KeptFile {
    seen: Seen,
    content: Content,
    borrowed: bool,
    audit: u32,
}

/// The checkout and what stood at its `.git` and its index when Git was asked.
struct Found {
    place: Place,
    dot_git: Seen,
    index: Seen,
}

pub(crate) struct Memo {
    limits: Limits,
    /// Where Git reads a copy of the index: it answers more than one question
    /// from it, whatever happens to the index meanwhile.
    aside: Option<PathBuf>,
    found: Option<Found>,
    listing: Option<Listing>,
    candidates: Option<Candidates>,
    /// The folders with a listed file, and those below them with no file yet.
    folders: BTreeMap<String, Option<Stamp>>,
    files: HashMap<String, KeptFile>,
    /// What the last scan had no time to read. Until nothing is, the files read
    /// before are not looked at again.
    left: HashSet<String>,
    published: Option<Arc<Snapshot>>,
    relisted: bool,
    left_since_listed: HashSet<String>,
    left_in_look_before: HashSet<String>,
    pub(super) held_moves: bool,
    auditing: bool,
    /// The wall clock when this scan began, in milliseconds. Zero trusts no
    /// stamp.
    now_ms: u64,
    asked_ms: u64,
    pub(crate) borrowed_young: bool,
    began: Instant,
    audit: u32,
    since: Instant,
    /// The longest a scan reads files, or four times what the rest of it takes,
    /// at most eight times this. Without one, half of its deadline.
    slice: Option<Duration>,
    assembling: Duration,
    /// `SETTLE`, except where a test sets another.
    pub(crate) settle: Duration,
    #[cfg(test)]
    stamped: std::cell::Cell<usize>,
    #[cfg(test)]
    pub(crate) reads: usize,
    #[cfg(test)]
    looks: usize,
    /// What happens once Git has answered, before any file is read.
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
            folders: BTreeMap::new(),
            files: HashMap::new(),
            left: HashSet::new(),
            published: None,
            relisted: true,
            left_since_listed: HashSet::new(),
            left_in_look_before: HashSet::new(),
            held_moves: false,
            auditing: false,
            now_ms: 0,
            asked_ms: 0,
            borrowed_young: false,
            began: Instant::now(),
            audit: 0,
            since: Instant::now(),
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
    Changed,
    Unread,
    Audited,
}

impl Memo {
    pub(super) fn within(limits: Limits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    pub(crate) fn sliced(aside: PathBuf, slice: Duration) -> Self {
        Self {
            aside: Some(aside),
            slice: Some(slice),
            ..Self::default()
        }
    }

    /// Start a scan at `now_ms` on the wall clock. When it may `audit` and the
    /// last audit is too long ago the listing is asked afresh, and every file
    /// is read again as time allows; until then it counts as its stamp shows it.
    pub(crate) fn begin(&mut self, now_ms: u64, audit: bool) {
        if audit && self.since.elapsed() >= AUDIT_EVERY && !self.auditing {
            self.audit = self.audit.wrapping_add(1);
            self.since = Instant::now();
            self.found = None;
        }
        (self.now_ms, self.began) = (now_ms, Instant::now());
        self.left_since_listed.clear();
    }

    fn seen(&self, stamp: Option<Stamp>) -> Seen {
        Seen {
            stamp,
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
        let within = (deadline, self.limits);
        let dot_git = stamp_of(&root.join(".git"));
        let held = self.found.take().filter(|found| {
            std::fs::canonicalize(root).ok().as_ref() == Some(&found.place.identity.root)
                && found.dot_git.stamp == dot_git
        });
        let known = held.is_some();
        let mut found = match held {
            Some(found) => found,
            None => Found {
                place: Place::of(root, within)?,
                dot_git: self.seen(dot_git),
                index: self.seen(None),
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
            !moved && !settings.sparse && !old.index.values().any(|entry| entry.skip_worktree)
        };
        let index = match old.as_ref().filter(same) {
            Some(old) => old.index.clone(),
            None => {
                let new = Arc::new(index(root, &at, deadline)?);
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
        if aside.is_none() && !still(&found) {
            return Err("Git repository metadata changed during observation; observation is incomplete; retry".into());
        }
        self.found = Some(found);
        self.list(old, listing);
        #[cfg(test)]
        (self.looks += 1);
        #[cfg(test)]
        if let (Some(meanwhile), Some(found)) = (self.meanwhile, &self.found) {
            meanwhile(&found.place.identity.root);
        }
        Ok(())
    }

    fn list(&mut self, old: Option<Listing>, listing: Listing) {
        let same = old.as_ref().is_some_and(|old| old.lists(&listing));
        if let Some(old) = old.as_ref().filter(|_| !same && !self.left.is_empty()) {
            let files = self.files.keys();
            let moved = files.filter(|path| old.index.get(*path) != listing.index.get(*path));
            self.left.extend(moved.cloned());
        }
        let kept = self.candidates.take().filter(|_| same);
        let candidates = kept.unwrap_or_else(|| listing.candidates());
        let there = candidates.paths.iter().filter(|path| listing.has(path));
        let there: HashSet<_> = there.collect();
        self.files.retain(|path, _| there.contains(path));
        self.candidates = Some(candidates);
        self.relisted |= !same || !old.is_some_and(|old| old.refs() == listing.refs());
        self.listing = Some(listing);
    }

    pub(super) fn read(
        &mut self,
        deadline: Instant,
        others: &[&Self],
    ) -> Result<Option<Snapshot>, GitError> {
        let unlisted = || GitError::from("Git listing is missing; observation is incomplete");
        let found = self.found.as_ref().ok_or_else(unlisted)?;
        let folder = open_root(&found.place.identity.root)?;
        let candidates = self.candidates.take().ok_or_else(unlisted)?;
        let waiting = self.waiting(&folder, &candidates.paths);
        (self.auditing, self.borrowed_young) = (false, false);
        self.left_in_look_before = std::mem::take(&mut self.left_since_listed);
        let settled = waiting.is_empty() && self.left.is_empty() && !self.relisted;
        let done = if settled && self.published.is_some() {
            Ok(None)
        } else {
            let waiting = self.borrow_unchanged(others, &folder, waiting, deadline);
            let read = self.read_all(&folder, waiting, &candidates.paths, deadline);
            let began = Instant::now();
            let whole = read.and_then(|()| self.assemble(&candidates).map(Some));
            self.assembling = began.elapsed();
            whole
        };
        self.candidates = Some(candidates);
        done
    }

    /// Git goes by a file's times and size, so an unchanged one need not hold the
    /// blob's bytes: line endings change their number, and for what else can
    /// Git is asked.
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
        let lent = |file: &Waiting| {
            let entry = listing.unchanged(&file.path)?;
            let executable = entry.mode == Mode::Executable;
            if !(executable || entry.mode == Mode::File) || file.rank == Rank::Audited {
                return None;
            }
            let read = others.iter().find_map(|other| {
                let kept = other.files.get(&file.path)?;
                let Content::Read(read) = &kept.content else {
                    return None;
                };
                (read.blob.as_ref() == Some(&entry.object)).then_some(read)
            })?;
            let stamp = stamp_below(folder, &file.path)?;
            let as_asked = stamp.settled(self.asked_ms, Duration::ZERO);
            (as_asked && stamp.size == read.size).then(|| {
                let kind = FileKind::Regular;
                let read = ReadFile {
                    kind,
                    executable,
                    ..read.clone()
                };
                (stamp, read)
            })
        };
        let lent: Vec<_> = waiting.iter().map(lent).collect();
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
                    stamp: Some(stamp),
                    trusted,
                },
                content: Content::Read(read),
                borrowed: true,
                audit: self.audit,
            };
            self.files.insert(file.path, kept);
        }
        unread
    }

    fn read_all(
        &mut self,
        folder: &OwnedFd,
        waiting: Vec<Waiting>,
        paths: &[String],
        deadline: Instant,
    ) -> Result<(), GitError> {
        let went_on = !self.left.is_empty();
        self.left = self.read_waiting(folder, waiting, deadline)?;
        if went_on && self.left.is_empty() {
            let since = self.waiting(folder, paths);
            self.left = self.read_waiting(folder, since, deadline)?;
        }
        Ok(())
    }

    fn waiting(&self, folder: &OwnedFd, paths: &[String]) -> Vec<Waiting> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        let mut waiting = Vec::new();
        for path in paths.iter().filter(|path| listing.has(path)) {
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
                Some(kept) if !as_was(kept) => Rank::Changed,
                Some(kept) if kept.audit == self.audit => continue,
                Some(_) => Rank::Audited,
                None if listing.changed(path) => Rank::Changed,
                None => Rank::Unread,
            };
            let path = path.clone();
            waiting.push(Waiting { rank, path, stamp });
        }
        waiting.sort_by_key(|file| file.rank);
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
            over = over || Instant::now() >= ends;
            ends = until;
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
                if file.rank == Rank::Audited {
                    self.auditing = true;
                } else {
                    left.insert(file.path);
                }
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
                audit: self.audit,
            };
            self.files.insert(file.path, kept);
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
            None => listing.index.contains_key(path) || self.moving(),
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

    fn without_halves_of_moves(&self, mut snapshot: Snapshot) -> Snapshot {
        let Some(last) = &self.published else {
            return snapshot;
        };
        let there = |snapshot: &Snapshot, path: &String| {
            let version = snapshot.files.get(path);
            version.is_some_and(|version| version.kind != FileKind::Missing)
        };
        let paths: BTreeSet<_> = last.files.keys().chain(snapshot.files.keys()).collect();
        let moving = |path: &&&String| there(last, path) != there(&snapshot, path);
        let moving: Vec<_> = paths
            .iter()
            .filter(moving)
            .map(|path| (*path).clone())
            .collect();
        for path in moving {
            snapshot.files.remove(&path);
            snapshot.head_objects.remove(&path);
            snapshot.unread.insert(path.clone(), Unread::Omitted);
            snapshot.coverage.omitted += u64::from(snapshot.unobserved.insert(path));
        }
        snapshot
    }

    fn assemble(&self, candidates: &Candidates) -> Result<Snapshot, GitError> {
        let (Some(found), Some(listing)) = (&self.found, &self.listing) else {
            return Err("Git listing is missing; observation is incomplete".into());
        };
        let text = |path: &Path, error: &'static str| path.to_str().map(str::to_owned).ok_or(error);
        let identity = &found.place.identity;
        let mut snapshot = Snapshot {
            root: text(&identity.root, "workspace root is not UTF-8")?,
            common_dir: text(&identity.common_dir, "Git common directory is not UTF-8")?,
            head: listing.status.head.clone(),
            head_tree: listing.head_tree.clone(),
            branch: listing.status.branch.clone(),
            branches: listing.branches.clone(),
            coverage: candidates.coverage.clone(),
            unobserved: candidates.unobserved.clone(),
            ..Snapshot::default()
        };
        for path in &candidates.paths {
            let content = self.files.get(path).map(|kept| &kept.content);
            let reason = if self.left.contains(path) {
                snapshot.coverage.omitted += 1;
                Unread::Omitted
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
                snapshot.files.insert(path.clone(), version);
                continue;
            };
            snapshot.unread.insert(path.clone(), reason);
            snapshot.unobserved.insert(path.clone());
        }
        Ok(snapshot)
    }

    /// What moves with the index, `HEAD` or a branch, once a checkout is known.
    pub(super) fn refs(&self) -> Vec<PathBuf> {
        let (Some(found), Some(listing)) = (&self.found, &self.listing) else {
            return Vec::new();
        };
        let (index, common) = (&found.place.index, &found.place.identity.common_dir);
        let heads = common.join("refs/heads");
        let mut refs = vec![
            index.clone(),
            index.with_file_name("HEAD"),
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
        let found = self.found.as_ref()?;
        let candidates = self.candidates.as_ref()?;
        let root = open_root(&found.place.identity.root).ok()?;
        let mut seen = std::hash::DefaultHasher::new();
        let rules = |path: &&String| path.ends_with(".gitignore");
        for path in candidates.paths.iter().filter(rules) {
            stamp_below(&root, path).hash(&mut seen);
        }
        watch(&root, &candidates.folders, &mut self.folders);
        self.folders.hash(&mut seen);
        stamps(&self.refs()).hash(&mut seen);
        Some(seen.finish())
    }

    pub(crate) fn knows(&self, untracked: &BTreeSet<String>) -> bool {
        let listing = self.listing.as_ref();
        listing.is_some_and(|listing| listing.status.untracked == *untracked)
    }

    pub(super) fn publish(&mut self, snapshot: Option<Snapshot>) -> Arc<Snapshot> {
        self.held_moves = !self.settled() && !self.held_moves;
        self.relisted = self.held_moves;
        let snapshot = match snapshot {
            Some(snapshot) if self.held_moves => Some(self.without_halves_of_moves(snapshot)),
            snapshot => snapshot,
        };
        let given = match (self.published.take(), snapshot) {
            (Some(last), Some(new)) if *last != new => Arc::new(new),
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

/// What is at `path` below `root`, not what it links to.
fn stamp_below(root: &OwnedFd, path: &str) -> Option<Stamp> {
    rustix::fs::statat(root, path, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
        .ok()
        .as_ref()
        .map(Stamp::of)
}

/// Of a folder with files Git lists none of, all is ignored: it is not watched.
fn watch(root: &OwnedFd, listed: &BTreeSet<String>, folders: &mut BTreeMap<String, Option<Stamp>>) {
    let mut moved = Vec::new();
    folders.retain(|path, stamp| {
        let same = stamp_below(root, path) == *stamp;
        if !same {
            moved.push(path.clone());
        }
        same
    });
    let new = listed.iter().filter(|path| !folders.contains_key(*path));
    moved.extend(new.cloned());
    while let Some(path) = moved.pop() {
        if folders.contains_key(&path) {
            continue;
        }
        let stamp = stamp_below(root, &path);
        let (within, files) = folders_in(root, &path).unwrap_or((Vec::new(), true));
        if !files || listed.contains(&path) {
            folders.insert(path, stamp);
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
