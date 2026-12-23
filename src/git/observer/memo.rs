//! What the last scan of one checkout read, so the next reads only what moved.
//!
//! A `Memo` keeps each answer with the file-system stamps of what it was read
//! from. While a stamp is the same, so is the answer. As in Git's own index, a
//! stamp is trusted only once it is older than the scan by `SETTLE`: a write
//! in the same clock tick as the read would otherwise leave no trace. A stamp
//! is taken before the question it belongs to is asked, so whatever moves
//! meanwhile shows at the next look.
//!
//! What moved is asked about by itself: a file is read again, the names that
//! came or went in a directory are asked of Git, and a commit or a staged
//! file asks for the index. Only a changed ignore rule or configuration, or
//! another repository inside, lists the whole tree again. A scan that runs
//! out of time leaves everything it read here, and the next goes on from it.

use super::{
    Candidates, Content, Limits, Listing, Snapshot, Unread, observe_file, open_root,
    rules::{behind_links, configuration, of_repository, repository},
    tree::{Asker, Tree, parent},
};
use crate::git::GitError;
use rustix::fd::OwnedFd;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// How much older than a read a change must be for its stamp to be trusted.
/// Longer than the coarsest file-system clock in use (FAT, 2 s).
const SETTLE: Duration = Duration::from_secs(3);
/// Everything is read again after this long even when no stamp moved, for what
/// no stamp shows: a system configuration file where there was none before, or
/// a write through a memory map that is still open.
const AUDIT_EVERY: Duration = Duration::from_secs(30 * 60);

/// What `lstat` says of a path. Equal stamps mean the same, unchanged file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    device: u64,
    inode: u64,
    links: u64,
    mode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

/// The bits of a field of any integer type a platform gives it.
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

    pub(super) fn is_directory(&self) -> bool {
        rustix::fs::RawMode::try_from(self.mode)
            .is_ok_and(|mode| rustix::fs::FileType::from_raw_mode(mode).is_dir())
    }
}

/// What was at a path, and whether finding the same there again proves that
/// nothing changed.
#[derive(Clone, Copy)]
pub(super) struct Seen {
    stamp: Option<Stamp>,
    trusted: bool,
}

impl Seen {
    pub(super) fn still(&self, now: Option<Stamp>) -> bool {
        self.trusted && self.stamp == now
    }
}

/// Paths looked at by name, each with what was there.
pub(super) type Watched = Vec<(PathBuf, Seen)>;

pub(super) fn unmoved(watched: &Watched) -> bool {
    watched
        .iter()
        .all(|(path, seen)| seen.still(stamp_of(path)))
}

/// Whether everything is where it was, trusted or not.
fn same(watched: &Watched) -> bool {
    watched
        .iter()
        .all(|(path, seen)| stamp_of(path) == seen.stamp)
}

/// A path that counts as moved every time.
pub(super) fn never(path: &Path) -> (PathBuf, Seen) {
    let seen = Seen {
        stamp: None,
        trusted: false,
    };
    (path.to_path_buf(), seen)
}

/// The checkout, and every file that decides how Git reads it.
struct Rules {
    identity: crate::git::Identity,
    watched: Watched,
    asked: Instant,
}

struct Refs {
    listing: Listing,
    /// `None` when these refs cannot be stamped: they are asked every time.
    watched: Option<Watched>,
}

struct KeptFile {
    seen: Seen,
    content: Content,
    /// The audit it was last read in.
    audit: u32,
}

pub(crate) struct Memo {
    limits: Limits,
    rules: Option<Rules>,
    refs: Option<Refs>,
    tree: Option<Tree>,
    candidates: Option<Candidates>,
    /// Directories that hold a candidate and are not in `Tree::directories`:
    /// ignored ones with tracked files, links and missing ones.
    apart: Vec<String>,
    files: HashMap<String, KeptFile>,
    /// The last snapshot given, and whether the listing is another one since.
    published: Option<Arc<Snapshot>>,
    relisted: bool,
    /// The wall clock when this scan began, in milliseconds. Zero trusts no
    /// stamp.
    now_ms: u64,
    audit: u32,
    /// When the last audit began.
    since: Instant,
    /// The longest a scan reads files. Without one, half of its deadline.
    slice: Option<Duration>,
    /// `SETTLE`, except where a test sets another.
    settle: Duration,
}

impl Default for Memo {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            rules: None,
            refs: None,
            tree: None,
            candidates: None,
            apart: Vec::new(),
            files: HashMap::new(),
            published: None,
            relisted: true,
            now_ms: 0,
            audit: 0,
            since: Instant::now(),
            slice: None,
            settle: SETTLE,
        }
    }
}

/// A path a scan has to read, with what is there now.
struct Waiting<'a> {
    rank: Rank,
    path: &'a String,
    stamp: Option<Stamp>,
}

/// What a scan reads first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Changed,
    Unread,
    /// Read before and unmoved since: only an audit reads it again.
    Audited,
}

impl Memo {
    /// A memo whose scans each read files for at most `slice`.
    pub(crate) fn sliced(slice: Duration) -> Self {
        Self {
            slice: Some(slice),
            ..Self::default()
        }
    }

    /// Start a scan at `now_ms` on the wall clock. When the last audit is too
    /// long ago the listing is asked afresh, and every file is read again as
    /// time allows; until then it counts as its stamp shows it.
    pub(crate) fn begin(&mut self, now_ms: u64) {
        if self.since.elapsed() >= AUDIT_EVERY {
            self.audit = self.audit.wrapping_add(1);
            self.since = Instant::now();
            self.rules = None;
        }
        self.now_ms = now_ms;
    }

    /// Scan within `limits` from now on. What a bound on files or bytes leaves
    /// out depends on everything else, so such a scan starts from nothing.
    pub(super) fn limit(&mut self, limits: Limits) {
        let bounded = limits.max_files != usize::MAX || limits.max_total_bytes != u64::MAX;
        if bounded || self.limits != limits {
            *self = Self {
                limits,
                now_ms: self.now_ms,
                slice: self.slice,
                settle: self.settle,
                ..Self::default()
            };
        }
    }

    pub(super) fn seen(&self, stamp: Option<Stamp>) -> Seen {
        Seen {
            stamp,
            trusted: stamp.is_none_or(|stamp| stamp.settled(self.now_ms, self.settle)),
        }
    }

    pub(super) fn watch(&self, paths: Vec<PathBuf>) -> Watched {
        paths
            .into_iter()
            .map(|path| {
                let mut seen = self.seen(stamp_of(&path));
                seen.trusted |= self.now_ms != 0
                    && path.ends_with(".git")
                    && seen.stamp.is_some_and(|stamp| stamp.is_directory());
                (path, seen)
            })
            .collect()
    }

    /// Bring the listing up to date with the checkout at `root`. `false` when
    /// it moved meanwhile.
    pub(super) fn look(&mut self, root: &Path, deadline: Instant) -> Result<bool, GitError> {
        let canonical = std::fs::canonicalize(root).ok();
        let held = self.rules.as_ref().is_some_and(|rules| {
            canonical.as_ref() == Some(&rules.identity.root)
                && rules.asked.elapsed() < AUDIT_EVERY
                && unmoved(&rules.watched)
        });
        if !held {
            self.rules = None;
            self.tree = None;
            let identity = crate::git::identity(root, deadline)?;
            let registered = std::fs::canonicalize(root)
                .map_err(|error| format!("cannot resolve observed workspace: {error}"))?;
            if registered != identity.root {
                return Err("Git observation requires the registered physical workspace root to be the Git toplevel".into());
            }
            let mut paths = of_repository(&identity);
            let known = configuration(&identity.root, deadline, self.limits, &mut paths)?.is_some();
            paths.extend(behind_links(&paths));
            let mut watched = self.watch(paths);
            watched.extend((!known).then(|| never(&identity.root)));
            self.refs = None;
            self.rules = Some(Rules {
                identity,
                watched,
                asked: Instant::now(),
            });
        }
        let Some(identity) = self.rules.as_ref().map(|rules| rules.identity.clone()) else {
            return Ok(false);
        };
        if !self.ask_refs(&identity, deadline)? {
            return Ok(false);
        }
        self.ask_tree(&identity.root, deadline)?;
        self.list();
        Ok(true)
    }

    fn ask_refs(
        &mut self,
        identity: &crate::git::Identity,
        deadline: Instant,
    ) -> Result<bool, GitError> {
        let watched = self.refs.as_ref().and_then(|refs| refs.watched.as_ref());
        if watched.is_some_and(unmoved) {
            return Ok(true);
        }
        let watched = repository(identity, deadline).map(|mut paths| {
            paths.extend(behind_links(&paths));
            self.watch(paths)
        });
        let listing = super::listing(&identity.root, deadline, self.limits)?;
        if watched.as_ref().is_some_and(|watched| !same(watched)) {
            return Ok(false);
        }
        let old = self.refs.as_ref().map(|refs| &refs.listing);
        if old != Some(&listing) {
            let kept = match (old, &mut self.tree) {
                (Some(old), Some(tree)) => tree.reindex(old, &listing),
                _ => false,
            };
            if !kept {
                self.tree = None;
            }
            self.relisted = true;
            self.candidates = None;
        }
        self.refs = Some(Refs { listing, watched });
        Ok(true)
    }

    fn ask_tree(&mut self, root: &Path, deadline: Instant) -> Result<(), GitError> {
        let folder = open_root(root)?;
        let asker = Asker {
            root,
            folder: &folder,
            deadline,
            limits: self.limits,
        };
        let held = self.tree.take().filter(Tree::holds);
        if let (Some(mut tree), Some(refs)) = (held, &self.refs) {
            let refreshed = tree.refresh(self, &refs.listing, &asker);
            if !matches!(refreshed, Ok(Some(false))) {
                self.relisted = true;
                self.candidates = None;
            }
            if !matches!(refreshed, Ok(None)) {
                self.tree = Some(tree);
                return refreshed.map(|_| ());
            }
        }
        self.relisted = true;
        self.candidates = None;
        self.tree = Some(Tree::whole(self, &asker)?);
        Ok(())
    }

    /// Work out what to look at, when the listing is another one.
    fn list(&mut self) {
        let (None, Some(refs), Some(tree)) = (&self.candidates, &self.refs, &self.tree) else {
            return;
        };
        let candidates = refs.listing.candidates(&tree.untracked);
        let mut apart = BTreeSet::new();
        let mut last = "";
        for path in &candidates.paths {
            let mut above = parent(path);
            if above == last {
                continue;
            }
            last = above;
            while !above.is_empty()
                && !tree.directories.contains_key(above)
                && apart.insert(above.to_owned())
            {
                above = parent(above);
            }
        }
        if self.files.len() > candidates.paths.len() {
            let listed: HashSet<&String> = candidates.paths.iter().collect();
            self.files.retain(|path, _| listed.contains(path));
        }
        let listing = &refs.listing;
        for path in listing.head_files.keys() {
            if !listing.index.contains_key(path) && !tree.untracked.contains(path) {
                self.files.remove(path);
            }
        }
        self.apart = apart.into_iter().collect();
        self.candidates = Some(candidates);
    }

    /// Forget the files whose directory is no longer one: what is reached
    /// through a link is not in this checkout.
    fn forget_astray(&mut self, folder: &OwnedFd) {
        let astray: Vec<_> = self
            .apart
            .iter()
            .filter(|path| !stamp_below(folder, path).is_some_and(|stamp| stamp.is_directory()))
            .map(|path| format!("{path}/"))
            .collect();
        if !astray.is_empty() {
            self.files
                .retain(|path, _| !astray.iter().any(|above| path.starts_with(above)));
        }
    }

    /// Read what moved, then what was never read, until the slice is over.
    /// `None` when everything is as it was published.
    pub(super) fn read(&mut self, deadline: Instant) -> Result<Option<Snapshot>, GitError> {
        let now = Instant::now();
        let half = deadline.saturating_duration_since(now) / 2;
        let until = now + self.slice.unwrap_or(half).min(half);
        let unlisted = || GitError::from("Git listing is missing; observation is incomplete");
        let folder = open_root(&self.rules.as_ref().ok_or_else(unlisted)?.identity.root)?;
        self.forget_astray(&folder);
        let candidates = self.candidates.take().ok_or_else(unlisted)?;
        let waiting = self.waiting(&folder, &candidates);
        let done = if waiting.is_empty() && !self.relisted && self.published.is_some() {
            Ok(None)
        } else {
            self.read_waiting(&folder, &candidates, waiting, until, deadline)
                .and_then(|left| self.assemble(&candidates, &left).map(Some))
        };
        self.candidates = Some(candidates);
        done
    }

    /// What has to be read, in the order to read it.
    fn waiting<'a>(&self, folder: &OwnedFd, candidates: &'a Candidates) -> Vec<Waiting<'a>> {
        let (Some(refs), Some(tree)) = (&self.refs, &self.tree) else {
            return Vec::new();
        };
        let mut waiting = Vec::new();
        for path in &candidates.paths {
            let indexed = refs.listing.index.contains_key(path);
            if !indexed && !tree.untracked.contains(path) {
                continue;
            }
            let stamp = stamp_below(folder, path);
            let rank = match self.files.get(path) {
                Some(kept) if !kept.seen.still(stamp) => Rank::Changed,
                Some(KeptFile {
                    content: Content::Read(read),
                    ..
                }) if indexed && read.blob.is_none() => Rank::Changed,
                Some(kept) if kept.audit == self.audit => continue,
                Some(_) => Rank::Audited,
                None if refs.listing.changed(path) || tree.reported.contains(path) => Rank::Changed,
                None => Rank::Unread,
            };
            waiting.push(Waiting { rank, path, stamp });
        }
        waiting.sort_by_key(|file| file.rank);
        waiting
    }

    /// Read `waiting` in order, and say which of them are left unread. One
    /// file is read however late it is, so that every scan gets further.
    fn read_waiting<'a>(
        &mut self,
        folder: &OwnedFd,
        candidates: &Candidates,
        waiting: Vec<Waiting<'a>>,
        until: Instant,
        deadline: Instant,
    ) -> Result<HashSet<&'a String>, GitError> {
        let object_length = self.refs.as_ref().and_then(|refs| {
            let first = refs.listing.index.values().next();
            first.map(|indexed| indexed.entry.object.len()).or(refs
                .listing
                .head
                .as_ref()
                .map(String::len))
        });
        let limits = self.limits;
        let mut versioned = candidates.paths.len() - waiting.len();
        let mut total = 0;
        let mut bytes = Vec::new();
        let mut left = HashSet::new();
        let mut ends = deadline;
        let mut over = false;
        for file in waiting {
            let size = file.stamp.map_or(0, |stamp| stamp.size);
            over = over
                || Instant::now() >= ends
                || versioned >= limits.max_files
                || size <= limits.max_file_bytes as u64
                    && size > limits.max_total_bytes.saturating_sub(total);
            ends = until;
            let content = if over {
                None
            } else {
                match observe_file(
                    folder,
                    file.path,
                    deadline,
                    limits,
                    object_length,
                    &mut bytes,
                ) {
                    Err(_) if Instant::now() >= deadline => None,
                    read => read?,
                }
            };
            let Some(content) = content else {
                if file.rank != Rank::Audited {
                    left.insert(file.path);
                }
                continue;
            };
            versioned += usize::from(!matches!(content, Content::TooLarge));
            total += bytes.len() as u64;
            let mut seen = self.seen(file.stamp);
            seen.trusted &= stamp_below(folder, file.path) == file.stamp;
            let kept = KeptFile {
                seen,
                content,
                audit: self.audit,
            };
            self.files.insert(file.path.clone(), kept);
        }
        Ok(left)
    }

    /// The snapshot these files make, all but those `left` unread.
    fn assemble(
        &self,
        candidates: &Candidates,
        left: &HashSet<&String>,
    ) -> Result<Snapshot, GitError> {
        let (Some(rules), Some(refs)) = (&self.rules, &self.refs) else {
            return Err("Git listing is missing; observation is incomplete".into());
        };
        let text = |path: &Path, error: &'static str| path.to_str().map(str::to_owned).ok_or(error);
        let (identity, listing) = (&rules.identity, &refs.listing);
        let mut snapshot = Snapshot {
            root: text(&identity.root, "workspace root is not UTF-8")?,
            common_dir: text(&identity.common_dir, "Git common directory is not UTF-8")?,
            head: listing.head.clone(),
            head_tree: listing.head_tree.clone(),
            branch: listing.branch.clone(),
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
                if snapshot.coverage.too_large_paths.len() < langspan_core::COVERAGE_PATHS {
                    snapshot.coverage.too_large_paths.push(path.clone());
                }
                Unread::TooLarge
            } else {
                let read = match content {
                    Some(Content::Read(read)) => Some(read),
                    _ => None,
                };
                let (version, object) = listing.version(path, read);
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

    /// Whether the refs and index are still the ones this scan began with.
    /// File contents are point-in-time reads, not an atomic tree.
    pub(super) fn still(&self, deadline: Instant) -> Result<bool, GitError> {
        let (Some(rules), Some(refs)) = (&self.rules, &self.refs) else {
            return Ok(false);
        };
        match &refs.watched {
            Some(watched) => Ok(same(watched)),
            None => {
                let again = super::listing(&rules.identity.root, deadline, self.limits)?;
                Ok(again == refs.listing)
            }
        }
    }

    /// Give out `snapshot`, or the last one again when nothing in it differs.
    pub(super) fn publish(&mut self, snapshot: Option<Snapshot>) -> Arc<Snapshot> {
        self.relisted = false;
        let given = match (self.published.take(), snapshot) {
            (Some(last), Some(new)) if *last != new => Arc::new(new),
            (Some(last), _) => last,
            (None, new) => Arc::new(new.unwrap_or_default()),
        };
        if let Some(tree) = &mut self.tree
            && given.coverage.omitted == 0
        {
            tree.reported = BTreeSet::new();
        }
        self.published = Some(given.clone());
        given
    }
}

/// What is at `path` below `root`, not what it links to.
pub(super) fn stamp_below(root: &OwnedFd, path: &str) -> Option<Stamp> {
    let path = if path.is_empty() { "." } else { path };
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
mod tests;
