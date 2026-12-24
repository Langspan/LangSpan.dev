//! What the last scan of one checkout read, so the next reads only what moved.
//!
//! `git status` names the files that differ from the index. A file it does not
//! name still has the content that was read, if that was the content in the
//! index. Every other file is looked at itself, and read again unless its
//! file-system stamp is the one it was read with. As in Git's own index, a
//! stamp is trusted only once it is older than the scan by `SETTLE`: a write
//! in the same clock tick as the read would otherwise leave no trace.

use super::{
    Candidates, Content, Limits, Listing, Snapshot, Unread, branches, check_deadline, head_tree,
    index, observe_file, open_root, sparse,
    status::{Asker, Moved, Place},
};
use crate::git::GitError;
use rustix::fd::OwnedFd;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    hash::{Hash, Hasher},
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

/// How much older than a read a change must be for its stamp to be trusted.
/// Longer than the coarsest file-system clock in use (FAT, 2 s).
const SETTLE: Duration = Duration::from_secs(3);
/// Everything is read again after this long even when no stamp moved, for what
/// no stamp shows: a write through a memory map that is still open.
const AUDIT_EVERY: Duration = Duration::from_secs(30 * 60);

/// What `lstat` says of a path. Equal stamps mean the same, unchanged file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Stamp {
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
    audit: u32,
}

/// The checkout and what stood at its `.git` and its index when Git was asked.
struct Found {
    place: Place,
    dot_git: Seen,
    index: Seen,
    /// Git then takes a file it left out as there once it is, and says nothing
    /// of it in the index.
    sparse: bool,
}

pub(crate) struct Memo {
    limits: Limits,
    found: Option<Found>,
    listing: Option<Listing>,
    asker: Asker,
    candidates: Option<Candidates>,
    files: HashMap<String, KeptFile>,
    /// The files that `git status` alone does not vouch for: not read yet, not
    /// as in the index, or read too soon after their last change.
    unsure: BTreeSet<String>,
    published: Option<Arc<Snapshot>>,
    relisted: bool,
    auditing: bool,
    /// The wall clock when this scan began, in milliseconds. Zero trusts no
    /// stamp.
    now_ms: u64,
    began: Instant,
    audit: u32,
    since: Instant,
    /// The longest a scan reads files, or as long as it took to find out which,
    /// at most eight times this. Without one, half of its deadline.
    slice: Option<Duration>,
    /// `SETTLE`, except where a test sets another.
    settle: Duration,
}

impl Default for Memo {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            found: None,
            listing: None,
            asker: Asker::new(None),
            candidates: None,
            files: HashMap::new(),
            unsure: BTreeSet::new(),
            published: None,
            relisted: true,
            auditing: false,
            now_ms: 0,
            began: Instant::now(),
            audit: 0,
            since: Instant::now(),
            slice: None,
            settle: SETTLE,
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

    /// Keep a copy of the index in `folder`, and read files for at most `slice`.
    pub(crate) fn sliced(folder: &Path, slice: Duration) -> Self {
        Self {
            asker: Asker::new(Some(folder.to_path_buf())),
            slice: Some(slice),
            ..Self::default()
        }
    }

    /// Start a scan at `now_ms` on the wall clock. When the last audit is too
    /// long ago the listing is asked afresh, and every file is read again as
    /// time allows; until then it counts as its stamp shows it.
    pub(crate) fn begin(&mut self, now_ms: u64) {
        if self.since.elapsed() >= AUDIT_EVERY && !self.auditing {
            self.audit = self.audit.wrapping_add(1);
            self.since = Instant::now();
            self.found = None;
        }
        (self.now_ms, self.began) = (now_ms, Instant::now());
    }

    fn seen(&self, stamp: Option<Stamp>) -> Seen {
        Seen {
            stamp,
            trusted: stamp.is_none_or(|stamp| stamp.settled(self.now_ms, self.settle)),
        }
    }

    pub(super) fn look(&mut self, root: &Path, deadline: Instant) -> Result<bool, GitError> {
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
                sparse: false,
            },
        };
        let stamp = stamp_of(&found.place.index);
        let old = self.listing.take().filter(|_| known);
        let moved = !known || !found.index.still(stamp);
        if moved {
            found.sparse = sparse(&found.place.identity.root, within)?;
        }
        let clock = Duration::from_millis(self.now_ms) + self.began.elapsed();
        let clock = SystemTime::UNIX_EPOCH + clock;
        let place = &found.place;
        let root = &place.identity.root;
        let same = |old: &&Listing| {
            !moved && !found.sparse && !old.index.values().any(|entry| entry.skip_worktree)
        };
        let index = match old.as_ref().filter(same) {
            Some(old) => old.index.clone(),
            None => {
                let new = Arc::new(index(root, deadline)?);
                let same = old.as_ref().map(|old| &old.index);
                same.filter(|old| **old == new).cloned().unwrap_or(new)
            }
        };
        if !known {
            self.asker.kept = None;
        }
        let known = old.as_ref().map_or(&[][..], |old| &old.branches);
        let mut branches = branches(root, known, deadline)?;
        let (status, changed) = self.asker.ask(place, &index, (clock, deadline))?;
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
        let as_listed = changed.is_some() || stamp_of(&found.place.index) == stamp;
        if !as_listed {
            self.asker.kept = None;
        }
        self.found = Some(found);
        self.list(old, listing, changed);
        Ok(as_listed)
    }

    fn list(&mut self, old: Option<Listing>, listing: Listing, moved: Moved) {
        let same = old.as_ref().is_some_and(|old| old.lists(&listing));
        if !same || self.candidates.is_none() {
            let candidates = listing.candidates();
            let there: HashSet<&String> = candidates
                .paths
                .iter()
                .filter(|path| listing.has(path))
                .collect();
            self.files.retain(|path, _| there.contains(path));
            self.unsure.retain(|path| there.contains(path));
            let new = there.iter().filter(|path| !self.files.contains_key(**path));
            self.unsure.extend(new.map(|path| (*path).clone()));
            self.candidates = Some(candidates);
        }
        let any = || self.files.keys().cloned().collect();
        self.unsure.extend(moved.unwrap_or_else(any));
        let named = listing.status.reported.keys();
        self.unsure.extend(named.cloned());
        self.unsure.retain(|path| listing.has(path));
        self.relisted |= !same || !old.is_some_and(|old| old.refs() == listing.refs());
        self.listing = Some(listing);
    }

    pub(super) fn read(&mut self, deadline: Instant) -> Result<Option<Snapshot>, GitError> {
        let unlisted = || GitError::from("Git listing is missing; observation is incomplete");
        let found = self.found.as_ref().ok_or_else(unlisted)?;
        let folder = open_root(&found.place.identity.root)?;
        let candidates = self.candidates.take().ok_or_else(unlisted)?;
        let waiting = self.waiting(&folder);
        self.auditing = false;
        let done = if waiting.is_empty() && !self.relisted && self.published.is_some() {
            Ok(None)
        } else {
            self.read_waiting(&folder, waiting, deadline)
                .and_then(|left| self.assemble(&candidates, &left).map(Some))
        };
        self.candidates = Some(candidates);
        done
    }

    fn waiting(&mut self, folder: &OwnedFd) -> Vec<Waiting> {
        let Some(listing) = &self.listing else {
            return Vec::new();
        };
        if self.files.values().any(|kept| kept.audit != self.audit) {
            self.unsure.extend(self.files.keys().cloned());
        }
        let mut waiting = Vec::new();
        for path in std::mem::take(&mut self.unsure) {
            let stamp = stamp_below(folder, &path);
            let gone = listing.status.reported.get(&path) == Some(&true);
            let as_was = |kept: &KeptFile| {
                kept.seen.still(stamp) && (!gone || matches!(kept.content, Content::Missing))
            };
            let rank = match self.files.get(&path) {
                Some(kept) if !as_was(kept) => Rank::Changed,
                Some(kept) if kept.audit == self.audit => {
                    if !listing.vouches(&path, &kept.content) {
                        self.unsure.insert(path);
                    }
                    continue;
                }
                Some(_) => Rank::Audited,
                None if listing.changed(&path) => Rank::Changed,
                None => Rank::Unread,
            };
            self.unsure.insert(path.clone());
            waiting.push(Waiting { rank, path, stamp });
        }
        waiting.sort_by_key(|file| file.rank);
        waiting
    }

    /// Read `waiting` in order, and say which of them are left unread. One
    /// file is read even past the slice, so that every scan gets further.
    fn read_waiting(
        &mut self,
        folder: &OwnedFd,
        waiting: Vec<Waiting>,
        deadline: Instant,
    ) -> Result<HashSet<String>, GitError> {
        check_deadline(deadline)?;
        let now = Instant::now();
        let half = deadline.saturating_duration_since(now) / 2;
        let spent = self.began.elapsed();
        let slice = self.slice.map(|slice| slice.max(spent.min(slice * 8)));
        let until = now + slice.unwrap_or(half).min(half);
        let object_length = self.found.as_ref().map(|found| found.place.object_length);
        let mut bytes = Vec::new();
        let mut left = HashSet::new();
        let mut ends = deadline;
        let mut over = false;
        for file in waiting {
            over = over || Instant::now() >= ends;
            ends = until;
            let content = if over {
                None
            } else {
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
            let mut seen = self.seen(file.stamp);
            seen.trusted &= stamp_below(folder, &file.path) == file.stamp;
            let kept = KeptFile {
                seen,
                content,
                audit: self.audit,
            };
            let sure = kept.seen.trusted && {
                let listing = self.listing.as_ref();
                listing.is_some_and(|listing| listing.vouches(&file.path, &kept.content))
            };
            if sure {
                self.unsure.remove(&file.path);
            }
            self.files.insert(file.path, kept);
            self.relisted = true;
        }
        Ok(left)
    }

    fn assemble(
        &self,
        candidates: &Candidates,
        left: &HashSet<String>,
    ) -> Result<Snapshot, GitError> {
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
            let reason = if left.contains(path) {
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

    /// Whether the index is still the one this scan began with. File contents
    /// are point-in-time reads, not an atomic tree.
    pub(super) fn still(&self) -> bool {
        let found = self.found.as_ref();
        found.is_some_and(|found| stamp_of(&found.place.index) == found.index.stamp)
    }

    /// What the file system says of all that is known here, as one number. It
    /// tells only that Git need not be asked yet: what it does not show, such
    /// as a setting, waits for the next time Git is.
    pub(crate) fn glance(&self) -> Option<u64> {
        let (found, listing) = (self.found.as_ref()?, self.listing.as_ref()?);
        let candidates = self.candidates.as_ref()?;
        let (root, common) = (&found.place.identity.root, &found.place.identity.common_dir);
        let folder = open_root(root).ok()?;
        let mut seen = std::hash::DefaultHasher::new();
        for path in candidates.paths.iter().chain(&candidates.folders) {
            stamp_below(&folder, path).hash(&mut seen);
        }
        let heads = common.join("refs/heads");
        let mut git: BTreeSet<_> = [
            found.place.index.clone(),
            found.place.index.with_file_name("HEAD"),
            common.join("packed-refs"),
        ]
        .into();
        let branches = listing
            .branches
            .iter()
            .map(|branch| heads.join(&branch.name));
        git.extend(branches.filter_map(|branch| branch.parent().map(Path::to_path_buf)));
        for path in git {
            stamp_of(&path).hash(&mut seen);
        }
        Some(seen.finish())
    }

    /// The last answer, if nothing is left to read or to look at again.
    pub(crate) fn settled(&self) -> Option<Arc<Snapshot>> {
        let trusted = |path| self.files.get(path).is_some_and(|kept| kept.seen.trusted);
        let settled = !self.auditing && self.unsure.iter().all(trusted);
        let last = self.published.clone();
        last.filter(|last| settled && last.coverage.omitted == 0)
    }

    /// Read more of what Git listed last.
    pub(crate) fn go_on(&mut self, deadline: Instant) -> Result<Arc<Snapshot>, GitError> {
        let read = self.read(deadline)?;
        Ok(self.publish(read))
    }

    pub(super) fn publish(&mut self, snapshot: Option<Snapshot>) -> Arc<Snapshot> {
        self.relisted = false;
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

/// What is at `path` below `root`, not what it links to.
fn stamp_below(root: &OwnedFd, path: &str) -> Option<Stamp> {
    rustix::fs::statat(root, path, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
        .ok()
        .as_ref()
        .map(Stamp::of)
}

/// Git makes and removes lock files in its own directory all the time; the
/// files that matter there are stamped by name, so its own stamp has no times.
fn stamp_of(path: &Path) -> Option<Stamp> {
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
