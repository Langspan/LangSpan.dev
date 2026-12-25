//! A derived, rebuildable index of symbols and references per workspace.
//!
//! It lives in its own SQLite file beside the event store. Deleting the file
//! loses nothing: it is rebuilt from the working trees. Every row is keyed
//! by workspace and path and carries the digest of the exact content it was
//! extracted from, so each worktree is indexed as it is on disk. One thread
//! writes; the daemon's request path reads. See ADR 0008.

use crate::git::observer::{BLOB, Files, Look, Snapshot};
use head::Retries;
use langspan_core::InterfaceChange;
use parse::Parsed;
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use write::{add_file_and_say_if_known, put_aside, same_view, write_file, write_scan_blind};

const SCHEMA: i64 = 17;
pub(crate) const MAX_RESULTS: u32 = 200;

pub struct Index {
    connection: Connection,
    checkpoint_pending: bool,
    log_held: bool,
    files_per_pass: usize,
    /// The scan each workspace's index already matches in full: nothing was
    /// left to parse, compare or retry. The same scan again has no work, so
    /// `update` only counts the pass.
    settled: HashMap<String, Settled>,
    complete: bool,
    left: BTreeSet<String>,
    misnamed: Vec<String>,
    came: HashMap<String, BTreeSet<String>>,
    unfinished: bool,
    watched: std::collections::HashSet<String>,
}

#[derive(Clone, Copy)]
pub(crate) enum PassTime {
    Until(Instant),
    /// Parsing and comparing with `HEAD` each have this much, and parsing one batch.
    Slice(std::time::Duration),
}

impl PassTime {
    fn ends(self) -> Instant {
        match self {
            Self::Until(end) => end,
            Self::Slice(slice) => Instant::now() + slice,
        }
    }
}

impl From<Instant> for PassTime {
    fn from(end: Instant) -> Self {
        Self::Until(end)
    }
}

type Indexed = BTreeMap<String, (Option<String>, Option<String>)>;
type Scanned = HashMap<String, (String, bool)>;

struct Settled {
    root: PathBuf,
    revision: u32,
    scan: Arc<Look>,
    complete: bool,
    unfinished: BTreeSet<String>,
}

impl Settled {
    /// The files that can have other rows after a pass over `scan`.
    fn differing(mut self, scan: &Look) -> BTreeSet<String> {
        let changes = self.scan.files.changes(&scan.files).into_iter();
        let dirty = scan.files.apart().filter(|(_, version)| version.dirty);
        let differ = changes
            .map(|(path, ..)| path)
            .chain(dirty.map(|(path, _)| path));
        self.unfinished.extend(differ.map(str::to_owned));
        let seen = self.scan.unobserved.symmetric_difference(&scan.unobserved);
        self.unfinished.extend(seen.cloned());
        self.unfinished
    }
}

/// An exported symbol of `path` changed between two indexed versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub path: String,
    /// The content the comparison started from and ended at. Together they
    /// name one transition, so A→B and a later C→B are different notices.
    pub before_digest: String,
    pub digest: String,
    /// The workspace's index pass that found it. A transition can repeat
    /// (a file moved `a → b → a → b`, content `A → B → A → B`); the pass
    /// tells each occurrence apart, and stays the same for every delivery
    /// of one.
    pub pass: i64,
    pub unwatched: bool,
    pub changes: Vec<InterfaceChange>,
}

pub(crate) type Failure = Box<dyn std::error::Error + Send + Sync>;

mod compact;
mod head;
mod parse;
mod query;
mod write;

pub use head::InflightRow;
pub use write::{ScanBlind, ScanView};

impl Index {
    /// Bring one workspace's index up to `scan.files`. A path in
    /// `scan.unobserved` keeps what the index holds for it and is not treated
    /// as removed. What is left at `deadline` is for the next call. `revision`
    /// is the workspace's registration when the scan was taken.
    pub fn update(
        &mut self,
        workspace_id: &str,
        root: &Path,
        revision: u32,
        scan: &ScanView,
        deadline: Instant,
    ) -> Result<Vec<Notice>, Failure> {
        self.retry_checkpoint()?;
        self.settled.remove(workspace_id);
        self.bring_up(workspace_id, root, revision, (scan, None), deadline.into())
    }

    fn bring_up(
        &mut self,
        workspace_id: &str,
        root: &Path,
        revision: u32,
        scan: (&ScanView, Option<&BTreeSet<String>>),
        time: PassTime,
    ) -> Result<Vec<Notice>, Failure> {
        (self.unfinished, self.complete) = (false, false);
        let done = self.pass(workspace_id, root, revision, scan, time);
        let restored = self.cache_for(0);
        let notices = done?;
        restored?;
        Ok(notices)
    }

    fn pass(
        &mut self,
        workspace_id: &str,
        root: &Path,
        revision: u32,
        (scan, among): (&ScanView, Option<&BTreeSet<String>>),
        time: PassTime,
    ) -> Result<Vec<Notice>, Failure> {
        self.start_again_at(workspace_id, root, revision, &scan.common_dir)?;
        let (files, unobserved) = (&scan.files, &scan.unobserved);
        let waited = self.bring_back(workspace_id, files)?;
        let (mut indexed, scanned) = self.rows(workspace_id, among)?;
        let left_out = crate::git::observer::left_out;
        let removed: Vec<String> = indexed
            .keys()
            .filter(|path| !files.contains_key(*path) && !left_out(unobserved, path))
            .cloned()
            .collect();
        let as_head = |path: &&String| scanned.get(*path).is_some_and(|(_, dirty)| !dirty);
        let by_head: BTreeSet<&String> = files.keys().filter(as_head).collect();
        let gone = waited || !removed.is_empty();
        let known = self.came.remove(workspace_id);
        let mut came = known.or_else(|| (gone && !waited).then(BTreeSet::new));
        if let Some(came) = &mut came {
            came.extend(
                files
                    .keys()
                    .filter(|path| !indexed.contains_key(*path))
                    .cloned(),
            );
        }
        self.record_scan(workspace_id, scan, &removed, &mut indexed, &scanned)?;
        let waits = gone && self.new_is_unread(workspace_id, scan)?;
        let mut notices = Vec::new();
        if waits {
            self.came
                .extend(came.map(|came| (workspace_id.to_owned(), came)));
        } else if gone {
            notices = self.tell_gone(workspace_id, scan, came.as_ref())?;
        }

        let pass = self.next_pass(workspace_id)?;
        let retries = Retries::load(&self.connection, workspace_id, Retries::INDEX, pass)?;
        let waiting: Vec<_> = files
            .iter()
            .filter(|(path, digest)| {
                let (indexed, oversize) = indexed.get(*path).cloned().unwrap_or_default();
                indexed.as_ref() != Some(digest) && oversize.as_ref() != Some(digest)
            })
            .map(|(path, digest)| ((path, digest), path.as_str(), digest.clone()))
            .collect();
        let mut settled = removed.is_empty() && !waits && retries.exhausted(&waiting);
        let mut left: BTreeSet<_> = waiting.iter().map(|(_, path, _)| *path).collect();
        let pending = retries.order(waiting);
        let untried = pending
            .iter()
            .filter(|(failures, _)| *failures == 0)
            .count();
        let due: Vec<_> = pending.into_iter().take(self.files_per_pass).collect();
        let (mut tried, mut misnamed) = (0, Vec::new());
        self.cache_for(due.len())?;
        let batch = self.connection.unchecked_transaction()?;
        let paths: Vec<(&str, &str)> = due
            .iter()
            .map(|(_, (path, digest))| (path.as_str(), digest.as_str()))
            .collect();
        let start_batch = matches!(time, PassTime::Slice(_));
        parse::parse_each(root, &paths, time.ends(), start_batch, |at, parsed| {
            let Some((failures, (path, digest))) = due.get(at) else {
                return Ok(());
            };
            if *failures == 0 {
                tried += 1;
            }
            let file = match parsed {
                Parsed::File(file) => file,
                Parsed::Never => return retries.give_up(&batch, path, digest),
                Parsed::Moved => {
                    misnamed.extend(digest.starts_with(BLOB).then(|| path.to_string()));
                    retries.failed(&batch, path, digest, *failures)?;
                    return Ok(());
                }
                Parsed::TooLarge => {
                    left.remove(path.as_str());
                    batch.execute(
                        "UPDATE files SET oversize_digest = ?3 WHERE workspace_id = ?1 AND path = ?2",
                        params![workspace_id, path, digest],
                    )?;
                    return retries.clear(&batch, path);
                }
            };
            left.remove(path.as_str());
            retries.clear(&batch, path)?;
            let before = self.baseline(workspace_id, path)?;
            write_file(&batch, workspace_id, path, digest, &file)?;
            if file.graph.partial {
                return Ok(());
            }
            if let Some(before) = before
                && !(by_head.contains(*path) && !scan.dirty.contains_key(*path))
            {
                notices.extend(self.notice(
                    workspace_id,
                    path,
                    before,
                    ((*digest).clone(), &file.graph),
                )?);
            }
            Ok::<_, Failure>(())
        })?;
        batch.commit()?;
        self.left = left.into_iter().map(str::to_owned).collect();
        self.misnamed = misnamed;
        self.unfinished = tried < untried;
        let unwatched = !self.watched.contains(workspace_id);
        if tried == untried && !scan.reads_on {
            self.watched.insert(workspace_id.to_owned());
        }
        settled &= self.update_inflight(workspace_id, root, scan, pass, time)?;
        self.checkpoint_after_batch();
        self.complete = settled;
        for notice in &mut notices {
            (notice.pass, notice.unwatched) = (pass, unwatched);
        }
        Ok(notices)
    }

    fn add_files_of_folders(
        &self,
        workspace_id: &str,
        among: &mut BTreeSet<String>,
    ) -> Result<(), Failure> {
        let mut below = self.connection.prepare_cached(
            "SELECT path FROM files WHERE workspace_id = ?1 AND path > ?2 || '/' AND path < ?2 || '0'",
        )?;
        let folders = among.iter().filter_map(|path| path.strip_suffix('/'));
        let mut files = Vec::new();
        for folder in folders {
            for path in below.query_map([workspace_id, folder], |row| row.get(0))? {
                files.push(path?);
            }
        }
        among.extend(files);
        Ok(())
    }

    fn rows(
        &self,
        workspace_id: &str,
        among: Option<&BTreeSet<String>>,
    ) -> Result<(Indexed, Scanned), Failure> {
        let (mut indexed, mut scanned) = (Indexed::new(), Scanned::new());
        let mut statement = self.connection.prepare_cached(match among {
            None => {
                "SELECT path, digest, oversize_digest, scan_digest, dirty
                 FROM files WHERE workspace_id = ?1 AND ?2 IS NULL"
            }
            Some(_) => {
                "SELECT path, digest, oversize_digest, scan_digest, dirty FROM files
                 WHERE workspace_id = ?1 AND path IN (SELECT value FROM json_each(?2))"
            }
        })?;
        let among = among.map(serde_json::to_string).transpose()?;
        let mut rows = statement.query(params![workspace_id, among])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            scanned.insert(path.clone(), (row.get(3)?, row.get(4)?));
            indexed.insert(path, (row.get(1)?, row.get(2)?));
        }
        Ok((indexed, scanned))
    }

    fn record_scan(
        &mut self,
        workspace_id: &str,
        scan: &ScanView,
        removed: &[String],
        indexed: &mut Indexed,
        scanned: &Scanned,
    ) -> Result<(), Failure> {
        let transaction = self.connection.transaction()?;
        put_aside(&transaction, workspace_id, removed)?;
        for (path, digest) in &scan.files {
            let dirty = scan.dirty.contains_key(path);
            if scanned
                .get(path)
                .is_some_and(|(version, was)| version == digest && *was == dirty)
            {
                continue;
            }
            if indexed.contains_key(path) {
                transaction
                    .prepare_cached(
                        "UPDATE files SET scan_digest = ?3, dirty = ?4
                         WHERE workspace_id = ?1 AND path = ?2",
                    )?
                    .execute(params![workspace_id, path, digest, dirty])?;
            } else if add_file_and_say_if_known(&transaction, workspace_id, path, digest, dirty)? {
                indexed.insert(path.clone(), (Some(digest.clone()), None));
            }
        }
        write_scan_blind(&transaction, workspace_id, &scan.blind)?;
        transaction.commit()?;
        Ok(())
    }

    /// Whether the last `update` stopped with files it had not tried yet, so
    /// that another with the same scan would go on at once.
    pub(crate) fn unfinished(&self) -> bool {
        self.unfinished && self.files_per_pass == usize::MAX
    }

    pub(crate) fn follow(
        &mut self,
        workspace_id: &str,
        root: &Path,
        revision: u32,
        scan: &Arc<Look>,
        time: impl Into<PassTime>,
    ) -> Result<Vec<Notice>, Failure> {
        self.retry_checkpoint()?;
        let known = self.settled.remove(workspace_id);
        let mut known = known.filter(|at| {
            let there = at.root == root && at.scan.common_dir == scan.common_dir;
            there && at.revision == revision
        });
        let same = known.take_if(|at| at.complete && same_view(&at.scan, scan));
        let done = |complete, unfinished| Settled {
            root: root.to_path_buf(),
            revision,
            scan: scan.clone(),
            complete,
            unfinished,
        };
        if same.is_some() {
            self.unfinished = false;
            self.next_pass(workspace_id)?;
            self.settled
                .insert(workspace_id.to_owned(), done(true, BTreeSet::new()));
            return Ok(Vec::new());
        }
        let mut among = known.map(|known| known.differing(scan));
        if let Some(among) = &mut among {
            self.add_files_of_folders(workspace_id, among)?;
        }
        let view = ScanView::seen(scan, among.as_ref());
        let asked = (&view, among.as_ref());
        let notices = self.bring_up(workspace_id, root, revision, asked, time.into())?;
        let common = scan.files.common();
        let misnamed = std::mem::take(&mut self.misnamed);
        if !misnamed.is_empty() {
            let mut told = common.misnamed();
            let told = told.entry(PathBuf::from(&scan.root)).or_default();
            told.extend(misnamed);
        }
        let left = std::mem::take(&mut self.left);
        self.settled
            .insert(workspace_id.to_owned(), done(self.complete, left));
        Ok(notices)
    }
}

#[cfg(test)]
mod follow_tests;

#[cfg(test)]
mod review_regressions {
    use super::*;
    use super::{head::*, write::*};
    use crate::git::observer::{FileKind, FileVersion};
    use langspan_core::GraphCoverage;
    use langspan_graph::MAX_SOURCE_BYTES;
    use rusqlite::OptionalExtension;
    use std::fs;
    use std::time::Duration;

    struct Dir(std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup(name: &str) -> (Dir, Index) {
        let dir = std::env::temp_dir().join(format!("ls-graph-unit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let index = Index::open(&dir.join("graph.sqlite3")).unwrap();
        (Dir(dir), index)
    }

    /// Write files and index the whole set, as a scan would.
    fn pass(dir: &Dir, index: &mut Index, files: &[(&str, &str)]) -> Vec<Notice> {
        pass_at(dir, index, files, Duration::from_secs(10))
    }

    fn pass_at(
        dir: &Dir,
        index: &mut Index,
        files: &[(&str, &str)],
        budget: Duration,
    ) -> Vec<Notice> {
        let mut digests = BTreeMap::new();
        for (path, text) in files {
            let file = dir.0.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
            digests.insert(
                (*path).to_owned(),
                crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes())),
            );
        }
        let scan = ScanView {
            dirty: digests.keys().map(|path| (path.clone(), None)).collect(),
            files: digests,
            ..ScanView::default()
        };
        index
            .update("w", &dir.0, 0, &scan, Instant::now() + budget)
            .unwrap()
    }

    #[test]
    fn a_large_pass_that_fails_gives_its_cache_back() {
        let (dir, mut index) = setup("cache-back");
        let cache = |index: &Index| -> i64 {
            index
                .connection
                .pragma_query_value(None, "cache_size", |r| r.get(0))
                .unwrap()
        };
        let before = cache(&index);
        index
            .connection
            .execute_batch(
                "CREATE TEMP TRIGGER fails BEFORE INSERT ON main.symbols
                 BEGIN SELECT RAISE(ABORT, 'on purpose'); END;",
            )
            .unwrap();
        let text = "pub fn one() {}\n";
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
        let mut scan = ScanView::default();
        for n in 0..200 {
            let path = format!("f{n}.rs");
            fs::write(dir.0.join(&path), text).unwrap();
            scan.files.insert(path, digest.clone());
        }
        let far = Instant::now() + Duration::from_secs(30);
        let failed = index
            .update("w", &dir.0, 0, &scan, far)
            .map(|notices| notices.len())
            .unwrap_err();
        assert!(failed.to_string().contains("on purpose"), "{failed}");
        assert_eq!(cache(&index), before);
    }

    #[test]
    fn the_first_definitions_of_a_common_name_cost_the_same_in_a_larger_folder() {
        let steps = [300, 900].map(|files| {
            let (dir, mut writer) = setup(&format!("common-{files}"));
            let texts: Vec<(String, String)> = (0..files)
                .map(|n| {
                    (
                        format!("src/f{n}.rs"),
                        format!("pub fn run(n: [u8; {n}]) {{}}\n"),
                    )
                })
                .collect();
            let files: Vec<(&str, &str)> = (texts.iter()).map(|(p, t)| (&**p, &**t)).collect();
            pass(&dir, &mut writer, &files);
            let path = dir.0.join("graph.sqlite3");
            let reader = Index::open_reader(&path)
                .unwrap()
                .read_through(|connection| crate::store::work::counted(connection, &path));
            for at in [None, Some("src/f7.rs")] {
                let found = reader.anchor_definitions("w", at, "run", 4).unwrap();
                assert_eq!(found.len(), at.map_or(5, |_| 1));
            }
            assert_eq!(reader.symbol("w", "run", 4).unwrap().len(), 5);
            let work = crate::store::work::take(&path);
            work.steps.values().sum::<u64>()
        });
        assert!(steps[1] < steps[0] * 3 / 2, "{steps:?}");
    }

    #[test]
    fn indexing_reclaims_the_wal_between_reader_snapshots() {
        let (dir, mut writer) = setup("batch-wal");
        let path = dir.0.join("graph.sqlite3");
        let wal = dir.0.join("graph.sqlite3-wal");
        let reader = Index::open_reader(&path).unwrap();
        let upload = ("src/api.rs", "pub fn upload() {}\n");
        pass(&dir, &mut writer, &[CALLER]);
        for round in 0..8 {
            let snapshot = reader.connection.unchecked_transaction().unwrap();
            let symbols = reader.symbol("w", "upload", 10).unwrap();
            assert!(symbols.is_empty());
            pass(&dir, &mut writer, &[upload, CALLER]);
            let pinned = fs::metadata(&wal).unwrap().len();
            assert!(pinned > 0);
            assert!(reader.symbol("w", "upload", 10).unwrap().is_empty());
            let deferred = writer.update(
                "w",
                &dir.0,
                0,
                &ScanView::default(),
                Instant::now() + Duration::from_secs(10),
            );
            let error = deferred.unwrap_err().to_string();
            assert!(error.contains("checkpoint is busy"), "{error}");
            assert_eq!(fs::metadata(&wal).unwrap().len(), pinned);
            snapshot.commit().unwrap();
            assert_eq!(reader.symbol("w", "upload", 10).unwrap().len(), 1);
            pass(&dir, &mut writer, &[CALLER]);
            assert_eq!(fs::metadata(&wal).unwrap().len(), 0, "batch {round}");
        }
    }

    /// Workspace `w` at `root`, never moved or removed: what `pass` indexes.
    fn of(root: &Path) -> crate::ids::registration::Registration {
        crate::ids::registration::Registration {
            workspace_id: "w".into(),
            root: root.to_path_buf(),
            revision: 0,
        }
    }

    /// How many supported files the index cannot answer for.
    fn blind(index: &Index, root: &Path) -> u32 {
        let ((), coverage) = index.with_coverage(&of(root), |_| Ok(())).unwrap();
        coverage.blind_in_scope
    }

    /// Answers are for the workspace's current registration: until the
    /// indexer starts its index, the index of another root or of the
    /// registration before a removal is not read.
    #[test]
    fn an_answer_for_another_registration_reads_nothing() {
        let (dir, mut index) = setup("registration");
        pass(&dir, &mut index, &[("src/api.rs", "pub fn upload() {}\n")]);
        let (symbols, coverage) = index
            .with_coverage(&of(&dir.0), |index| index.symbol("w", "upload", 10))
            .unwrap();
        assert_eq!((symbols.len(), coverage.scanned), (1, true));
        let moved = crate::ids::registration::Registration {
            root: dir.0.join("elsewhere"),
            ..of(&dir.0)
        };
        let removed = crate::ids::registration::Registration {
            revision: 1,
            ..of(&dir.0)
        };
        for other in [moved, removed] {
            let (symbols, coverage) = index
                .with_coverage(&other, |index| index.symbol("w", "upload", 10))
                .unwrap();
            assert!(symbols.is_empty(), "{other:?}: {symbols:?}");
            assert_eq!(coverage, GraphCoverage::default(), "{other:?}");
        }
    }

    /// A restarted coordinator holds the previous run's index, which the
    /// disk may have outgrown: until its first scan, no file is counted as
    /// current and the scan is named as still running.
    #[test]
    fn a_restarted_index_claims_no_current_file_until_its_first_scan() {
        let (dir, mut index) = setup("restart");
        let path = dir.0.join("graph.sqlite3");
        pass(&dir, &mut index, &[("src/api.rs", "pub fn upload() {}\n")]);
        let coverage = |index: &Index| {
            index
                .with_coverage(&of(&dir.0), |index| index.symbol("w", "upload", 10))
                .unwrap()
        };
        let (_, running) = coverage(&index);
        assert_eq!((running.current_files, running.scan_running), (1, false));
        drop(index);
        let reader = Index::open_reader(&path).unwrap();
        let mut index = Index::open(&path).unwrap();
        let (found, coverage_before) = coverage(&index);
        assert_eq!(found[0].signature, "pub fn upload()", "the old row stays");
        assert_eq!(coverage_before.indexable_files, 1);
        assert_eq!(
            (coverage_before.current_files, coverage_before.scan_running),
            (0, true)
        );
        let (_, seen) = reader
            .with_coverage(&of(&dir.0), |index| index.symbol("w", "upload", 10))
            .unwrap();
        assert!(seen.scan_running, "{seen:?}");
        pass(
            &dir,
            &mut index,
            &[("src/api.rs", "pub fn upload(x: u8) {}\n")],
        );
        let (found, after) = coverage(&index);
        assert_eq!(found[0].signature, "pub fn upload(x: u8)");
        assert_eq!((after.current_files, after.scan_running), (1, false));
    }

    const BROKEN: (&str, &str) = ("src/broken.rs", "pub fn half( {{{\n");

    #[test]
    fn partial_and_waiting_files_are_counted_as_blind() {
        let (dir, mut index) = setup("blind");
        let api = ("src/api.rs", "pub fn upload() {}\n");
        pass(&dir, &mut index, &[api, BROKEN, CALLER]);
        assert_eq!(blind(&index, &dir.0), 1);

        let later = ("src/broken.rs", "pub fn half( {{{ x\n");
        pass_at(
            &dir,
            &mut index,
            &[api, later, CALLER],
            Duration::from_secs(10),
        );
        assert_eq!(blind(&index, &dir.0), 1);

        let fixed = ("src/broken.rs", "pub fn half() {}\n");
        pass(&dir, &mut index, &[api, fixed, CALLER]);
        assert_eq!(blind(&index, &dir.0), 0);

        let changed = ("src/api.rs", "pub fn upload(x: u8) {}\n");
        pass_at(&dir, &mut index, &[changed, fixed, CALLER], Duration::ZERO);
        assert_eq!(blind(&index, &dir.0), 1);
        pass(&dir, &mut index, &[changed, fixed, CALLER]);
        assert_eq!(blind(&index, &dir.0), 0);
    }

    #[test]
    fn a_file_over_the_parse_bound_is_counted_as_blind() {
        let (dir, mut index) = setup("oversize");
        let big = format!("// {}\n", "x".repeat(MAX_SOURCE_BYTES));
        pass(&dir, &mut index, &[("src/big.rs", &big), CALLER]);
        assert_eq!(blind(&index, &dir.0), 1);
        let oversize: Option<String> = index
            .connection
            .query_row(
                "SELECT oversize_digest FROM files WHERE path = 'src/big.rs'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(oversize.map(|digest| digest.len()), Some(64));
        pass(
            &dir,
            &mut index,
            &[("src/big.rs", "pub fn small() {}\n"), CALLER],
        );
        assert_eq!(blind(&index, &dir.0), 0);
    }

    #[test]
    fn a_small_scanned_version_is_not_marked_too_large_by_a_later_large_file() {
        let (dir, mut index) = setup("oversize-race");
        let small = "pub fn small() {}\n";
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(small.as_bytes()));
        let big = format!("// {}\n", "x".repeat(MAX_SOURCE_BYTES));
        fs::write(dir.0.join("src/api.rs"), &big).unwrap();
        let scan = ScanView {
            files: BTreeMap::from([("src/api.rs".to_owned(), digest.clone())]),
            ..ScanView::default()
        };
        let far = Instant::now() + Duration::from_secs(10);
        index.update("w", &dir.0, 0, &scan, far).unwrap();
        let oversize: Option<String> = index
            .connection
            .query_row(
                "SELECT oversize_digest FROM files WHERE path = 'src/api.rs'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            oversize, None,
            "the large bytes are not the scanned version"
        );
        fs::write(dir.0.join("src/api.rs"), small).unwrap();
        let far = Instant::now() + Duration::from_secs(10);
        index.update("w", &dir.0, 0, &scan, far).unwrap();
        assert_eq!(blind(&index, &dir.0), 0);
    }

    #[test]
    fn a_new_folder_is_indexed_from_what_others_hold_without_its_files_being_read() {
        let (dir, mut index) = setup("known");
        let half = ("src/half.rs", "fn half( {{{\n");
        pass(&dir, &mut index, &[CHAIN[0], CHAIN[1], CHAIN[2], half]);
        index.set_files_per_pass(1);
        let digest =
            |body: &str| crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
        let files =
            [CHAIN[0], CHAIN[1], CHAIN[2], half].map(|(path, body)| (path.into(), digest(body)));
        let scan = ScanView {
            files: BTreeMap::from(files),
            ..ScanView::default()
        };
        let nowhere = dir.0.join("nowhere");
        let far = Instant::now() + Duration::from_secs(30);
        let notices = index.update("new", &nowhere, 0, &scan, far).unwrap();
        assert_eq!(notices, []);
        assert_eq!(index.references("new", "beta", 10).unwrap().len(), 1);
        assert_eq!(index.symbol("new", "gamma", 10).unwrap().len(), 1);
        let rows = |workspace: &str| -> Vec<(String, String, bool, i64, Option<i64>)> {
            index
                .query_all(
                    "SELECT path, digest, partial, content, baseline FROM files
                     WHERE workspace_id = ?1 ORDER BY path",
                    [workspace],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .unwrap()
        };
        assert_eq!(rows("new"), rows("w"));
    }

    #[test]
    fn a_name_mentioned_only_by_a_partial_file_counts_one_blind_file() {
        let (dir, mut index) = setup("scope");
        let api = ("src/api.rs", "pub fn lonely() {}\n");
        let user = ("src/user.rs", "fn caller() { lonely(); }\nfn half( {{{\n");
        pass(&dir, &mut index, &[api, user]);
        let (references, coverage) = index
            .with_coverage(&of(&dir.0), |index| index.references("w", "lonely", 10))
            .unwrap();
        assert_eq!(coverage.partial_files, 1);
        assert_eq!(coverage.blind_in_scope, 1);
        assert!(
            references
                .iter()
                .all(|reference| reference.path == "src/user.rs")
        );
    }

    #[test]
    fn files_a_real_scan_did_not_read_are_counted_as_blind() {
        let (dir, mut index) = setup("scan");
        let root = fs::canonicalize(&dir.0).unwrap();
        let status = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .arg(&root)
            .status()
            .unwrap();
        assert!(status.success());
        fs::write(root.join("src/0huge.rs"), "x".repeat(200)).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(root.join(format!("src/{name}.rs")), "pub fn f() {}\n").unwrap();
        }
        let limits = crate::git::observer::Limits {
            max_file_bytes: 100,
            ..crate::git::observer::Limits::default()
        };
        let snapshot = crate::git::observer::memo::tests::stopped_at(&root, 2, limits);
        let scan = ScanView::of(&snapshot);
        index
            .update(
                "w",
                &root,
                0,
                &scan,
                Instant::now() + Duration::from_secs(10),
            )
            .unwrap();
        assert_eq!(blind(&index, &root), 2);
    }

    #[test]
    fn a_folder_that_moved_and_is_read_in_several_scans_keeps_every_move() {
        use crate::git::{observer, test_support::git};
        let (dir, mut index) = setup("moved-folder");
        let root = fs::canonicalize(&dir.0).unwrap().join("work");
        fs::create_dir_all(root.join("old")).unwrap();
        for name in ["a", "b", "c"] {
            let text = format!("fn {name}() {{}}\n");
            fs::write(root.join(format!("old/{name}.rs")), text).unwrap();
        }
        git(&root, &["init", "--quiet"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "--quiet", "-m", "one"]);
        let aside = root.with_extension("index");
        let mut memo = observer::memo::tests::quick(aside, Some(Duration::ZERO));
        let far = Instant::now() + Duration::from_secs(60);
        let mut read_whole = |index: &mut Index| {
            let mut moves = Vec::new();
            loop {
                memo.begin(crate::store::wall_now_ms());
                let scan = observer::scan_with_memo(&root, far, &mut memo, true, &[]).unwrap();
                let notices = index
                    .update("w", &root, 0, &ScanView::seen(&scan, None), far)
                    .unwrap();
                moves.extend(notices.into_iter().filter_map(|notice| {
                    Some((notice.changes[0].before_path.clone()?, notice.path))
                }));
                if scan.coverage.omitted == 0 {
                    return moves;
                }
            }
        };
        assert_eq!(read_whole(&mut index), []);
        git(&root, &["mv", "old", "new"]);
        let moved = |name: &str| (format!("old/{name}.rs"), format!("new/{name}.rs"));
        assert_eq!(read_whole(&mut index), ["a", "b", "c"].map(moved));
    }

    const CALLER: (&str, &str) = ("src/main.rs", "fn main() { api::upload(); api::gate(); }\n");

    /// `a.rs` exports `alpha`, `b.rs` mentions it and exports `beta`,
    /// `c.rs` mentions `beta` and exports `gamma`, which `a.rs` mentions.
    const CHAIN: [(&str, &str); 3] = [
        ("src/a.rs", "pub fn alpha() { gamma(); }\n"),
        ("src/b.rs", "pub fn beta() { alpha(); }\n"),
        ("src/c.rs", "pub fn gamma() { beta(); }\n"),
    ];

    #[test]
    fn an_answer_and_its_coverage_come_from_one_snapshot() {
        let (dir, mut index) = setup("references-snapshot");
        pass(&dir, &mut index, &CHAIN);
        let reader = Index::open_reader(&dir.0.join("graph.sqlite3")).unwrap();
        let (found, coverage) = reader
            .with_coverage(&of(&dir.0), |reader| {
                let found = reader.references("w", "beta", 10)?;
                let more = ("src/d.rs", "fn d() { beta(); }\n");
                pass(&dir, &mut index, &[CHAIN[0], CHAIN[1], CHAIN[2], more]);
                Ok(found)
            })
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(coverage.indexable_files, 3, "{coverage:?}");
        let (after, coverage) = reader
            .with_coverage(&of(&dir.0), |reader| reader.references("w", "beta", 10))
            .unwrap();
        assert_eq!(after.len(), 2);
        assert_eq!(coverage.indexable_files, 4);
    }

    /// A file of each indexed language, for `signature_tokens`.
    fn language_path(language: langspan_graph::Language) -> &'static str {
        match language {
            langspan_graph::Language::Rust => "src/a.rs",
            langspan_graph::Language::Python => "src/a.py",
            langspan_graph::Language::TypeScript => "src/a.ts",
            langspan_graph::Language::Tsx => "src/a.tsx",
            langspan_graph::Language::Go => "src/a.go",
            langspan_graph::Language::Java => "src/A.java",
            langspan_graph::Language::CSharp => "src/A.cs",
            langspan_graph::Language::C => "src/a.c",
            langspan_graph::Language::CHeader => "src/a.h",
            langspan_graph::Language::Ruby => "lib/a.rb",
            langspan_graph::Language::Php => "src/a.php",
            langspan_graph::Language::Cpp => "src/a.cpp",
            langspan_graph::Language::CppHeader => "include/a.hpp",
            langspan_graph::Language::Kotlin => "src/A.kt",
            langspan_graph::Language::Swift => "Sources/A.swift",
        }
    }

    /// Whitespace between two words is never dropped from a signature
    /// comparison, in any indexed language: `chan int` and `chanint` are
    /// different Go types (review comment 4704678366), as `impl Trait` and
    /// `implTrait` are different Rust ones. Words meet next to keywords,
    /// inside generics and after pointer, reference and channel markers.
    #[test]
    fn signature_comparison_never_joins_two_words_in_any_indexed_language() {
        const WORDS: &[&str] = &[
            "fn",
            "impl",
            "dyn",
            "mut",
            "const",
            "unsafe",
            "chan",
            "func",
            "map",
            "interface",
            "struct",
            "final",
            "extends",
            "super",
            "typeof",
            "keyof",
            "readonly",
            "lambda",
            "async",
            "def",
            "int",
            "string",
            "T",
            "x",
        ];
        const PLACES: &[&str] = &[
            "{a} {b}",
            "f({a} {b})",
            "f<{a} {b}>",
            "f[{a} {b}]",
            "f(x *{a} {b})",
            "f(x <-{a} {b})",
            "f(x: &{a} {b})",
            "f(x: Vec<Box<{a} {b}>>)",
        ];
        for language in langspan_graph::Language::ALL {
            let path = language_path(language);
            for place in PLACES {
                for a in WORDS {
                    for b in WORDS {
                        let spaced = place.replace("{a}", a).replace("{b}", b);
                        let joined = place.replace("{a} {b}", &format!("{a}{b}"));
                        let joined = joined.replace("{a}", a).replace("{b}", b);
                        assert_ne!(
                            signature_tokens(path, &spaced),
                            signature_tokens(path, &joined),
                            "{path}: {spaced:?} and {joined:?}"
                        );
                    }
                }
            }
        }
    }

    /// Each indexed language's own declarations: a change where two tokens
    /// meet is a changed signature; spacing between tokens, and a line
    /// break, are not; whitespace inside a string literal is part of it.
    #[test]
    fn signature_comparison_keeps_each_languages_token_boundaries() {
        use langspan_graph::Language::*;
        let changed: &[(langspan_graph::Language, &str, &str)] = &[
            (Rust, "pub fn f(x: impl Trait)", "pub fn f(x: implTrait)"),
            (Rust, "pub fn f(x: &dyn Fn())", "pub fn f(x: &dynFn())"),
            (Rust, "pub fn f(x: *const u8)", "pub fn f(x: *constu8)"),
            (Rust, "pub fn f<'a>(x: &'a str)", "pub fn f<'a>(x: &'astr)"),
            (
                Rust,
                "pub fn f(x: Vec<Box<dyn Any>>)",
                "pub fn f(x: Vec<Box<dynAny>>)",
            ),
            (
                Rust,
                "pub fn f(x: &str) -> &'static str",
                "pub fn f(x: &str) -> &'staticstr",
            ),
            (
                Rust,
                r#"pub const A: &str = "a b""#,
                r#"pub const A: &str = "ab""#,
            ),
            (Python, "def f(x=lambda y: y)", "def f(x=lambday: y)"),
            (Python, "async def f(x)", "asyncdef f(x)"),
            (Python, r#"def f(x="a b")"#, r#"def f(x="ab")"#),
            (
                TypeScript,
                "export function f(x: typeof y)",
                "export function f(x: typeofy)",
            ),
            (
                TypeScript,
                "export function f(x: keyof T)",
                "export function f(x: keyofT)",
            ),
            (
                TypeScript,
                "export function f(x: readonly string[])",
                "export function f(x: readonlystring[])",
            ),
            (
                TypeScript,
                "export function f<T extends U>(x: T)",
                "export function f<TextendsU>(x: T)",
            ),
            (
                TypeScript,
                "export function f(x = 'a b')",
                "export function f(x = 'ab')",
            ),
            (
                Tsx,
                "export function F(p: Props<keyof T>)",
                "export function F(p: Props<keyofT>)",
            ),
            (Go, "func F(x chan int)", "func F(x chanint)"),
            (Go, "func F(x <-chan int)", "func F(x <-chanint)"),
            (Go, "func F(x *pkg.T)", "func F(x *pkgT)"),
            (Go, "func F[T any](x T)", "func F[Tany](x T)"),
            (
                Go,
                "func F(f func(x int) error)",
                "func F(f func(xint) error)",
            ),
            (
                Go,
                "func (s *S) F(x struct{ A int })",
                "func (s *S) F(x struct{ Aint })",
            ),
            (
                Go,
                r#"func F(x string) (y string, err error)"#,
                r#"func F(x string) (ystring, err error)"#,
            ),
            (Go, r#"const A = "a b""#, r#"const A = "ab""#),
            (Go, "const A = `a b`", "const A = `ab`"),
            (
                Java,
                "public static int f(final Foo x)",
                "public static int f(finalFoo x)",
            ),
            (
                Java,
                "public <T extends Comparable<T>> T max(List<? extends T> xs)",
                "public <T extends Comparable<T>> T max(List<?extendsT> xs)",
            ),
            (
                Java,
                "public static void f(int[] x)",
                "public staticvoid f(int[] x)",
            ),
            (
                Java,
                r#"@Named("a b") public void f()"#,
                r#"@Named("ab") public void f()"#,
            ),
            (
                CSharp,
                "public static int F(ref Foo x)",
                "public static int F(refFoo x)",
            ),
            (
                CSharp,
                "public async Task<T> F<T>(T x) where T : class",
                "public asyncTask<T> F<T>(T x) where T : class",
            ),
            (
                CSharp,
                r#"public string F(string x = @"a b")"#,
                r#"public string F(string x = @"ab")"#,
            ),
            (
                C,
                "static unsigned long f(const struct cart *c)",
                "static unsignedlong f(const struct cart *c)",
            ),
            (CHeader, "#define CLAMP(x, lo)", "#define CLAMP(xlo)"),
            (Ruby, "def place(cart)", "def place(cart, coupon)"),
            (
                Php,
                "function place(Cart $cart): Order",
                "function place(Cart $cart, Coupon $c): Order",
            ),
            (
                Cpp,
                "unsigned long total(const Cart& c)",
                "unsignedlong total(const Cart& c)",
            ),
            (
                CppHeader,
                "Order place(Cart c)",
                "Order place(Cart c, Coupon k)",
            ),
            (
                Kotlin,
                "fun place(cart: Cart): Order",
                "fun place(cart: Cart): Order?",
            ),
            (
                Swift,
                "func place(_ cart: Cart) -> Order",
                "func place(for cart: Cart) -> Order",
            ),
        ];
        for (language, before, after) in changed {
            let path = language_path(*language);
            assert_ne!(
                signature_tokens(path, before),
                signature_tokens(path, after),
                "{path}: {before:?} and {after:?}"
            );
        }
        let respaced: &[(langspan_graph::Language, &str, &str)] = &[
            (
                Rust,
                "pub fn f( x : Vec< u8 > ) -> u8",
                "pub fn f(x: Vec<u8>) -> u8",
            ),
            (Python, "def f( x : int = 1 )", "def f(x: int = 1)"),
            (
                TypeScript,
                "export function f( x : T )",
                "export function f(x: T)",
            ),
            (
                Tsx,
                "export function F( p : Props )",
                "export function F(p: Props)",
            ),
            (
                Go,
                "func F( x  * T ,\n\ty map[ string ]int )",
                "func F(x *T, y map[string]int)",
            ),
            (Go, "func F(x <-chan int)", "func F(x <- chan int)"),
            (Go, "func F(x chan<- int)", "func F(x chan <-int)"),
            (Java, "public  int  f( int[]  x )", "public int f(int[] x)"),
            (
                CSharp,
                "public  int  F( int[]  x ,  ref  T  y )",
                "public int F(int[] x, ref T y)",
            ),
            (
                C,
                "struct order* place(struct cart* cart,\n                    int n)",
                "struct order *place(struct cart *cart, int n)",
            ),
            (
                Ruby,
                "def  place( cart ,  coupon = nil )",
                "def place(cart, coupon = nil)",
            ),
            (
                Php,
                "function  place( Cart $cart ,  ?Coupon $c = null ): Order",
                "function place(Cart $cart, ?Coupon $c = null): Order",
            ),
            (
                CppHeader,
                "Order  place( const Cart &cart ,\n              int n )",
                "Order place(const Cart& cart, int n)",
            ),
            (
                Kotlin,
                "fun  place( cart : Cart ,\n    n : Int ) : Order",
                "fun place(cart: Cart, n: Int): Order",
            ),
            (
                Swift,
                "func  place( _ cart : Cart ,\n    n : Int ) -> Order",
                "func place(_ cart: Cart, n: Int) -> Order",
            ),
        ];
        for (language, before, after) in respaced {
            let path = language_path(*language);
            assert_eq!(
                signature_tokens(path, before),
                signature_tokens(path, after),
                "{path}: {before:?} and {after:?}"
            );
        }
    }

    #[test]
    fn coverage_describes_the_same_snapshot_as_the_results_it_comes_with() {
        let (dir, mut writer) = setup("snapshot");
        pass(&dir, &mut writer, &[CALLER]);
        let reader = Index::open_reader(&dir.0.join("graph.sqlite3")).unwrap();
        let (symbols, coverage) = reader
            .with_coverage(&of(&dir.0), |reader| {
                let symbols = reader.symbol("w", "upload", 10)?;
                pass(
                    &dir,
                    &mut writer,
                    &[("src/api.rs", "pub fn upload() {}\n"), CALLER],
                );
                Ok(symbols)
            })
            .unwrap();
        assert!(symbols.is_empty(), "read before api.rs was indexed");
        assert_eq!(
            (coverage.indexable_files, coverage.current_files),
            (1, 1),
            "coverage must not include api.rs, which the results do not"
        );
        let (symbols, coverage) = reader
            .with_coverage(&of(&dir.0), |reader| reader.symbol("w", "upload", 10))
            .unwrap();
        assert_eq!(symbols.len(), 1);
        assert_eq!((coverage.indexable_files, coverage.current_files), (2, 2));
    }

    /// Run Git in `dir` and return its trimmed standard output.
    fn git(dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// A Git repository whose `HEAD` holds `committed`.
    fn repo(name: &str, committed: &[(&str, &[u8])]) -> (Dir, Index) {
        let (dir, index) = setup(name);
        git(&dir.0, &["init", "--quiet"]);
        for (key, value) in [
            ("user.name", "LangSpan test"),
            ("user.email", "test@example.invalid"),
            ("commit.gpgsign", "false"),
            ("gc.auto", "0"),
        ] {
            git(&dir.0, &["config", key, value]);
        }
        fs::write(dir.0.join(".gitignore"), "graph.sqlite3*\n").unwrap();
        for (path, bytes) in committed {
            fs::write(dir.0.join(path), bytes).unwrap();
        }
        git(&dir.0, &["add", "--all"]);
        git(&dir.0, &["commit", "--quiet", "-m", "base"]);
        (dir, index)
    }

    /// What a scan of `paths` would hand the index now: each file's digest
    /// and, as every one of them is taken to differ from `HEAD`, its blob
    /// there if `HEAD` has one.
    fn head_scan(dir: &Dir, paths: &[String]) -> ScanView {
        let listing = git(&dir.0, &["ls-tree", "-r", "HEAD"]);
        let at_head: BTreeMap<&str, &str> = listing
            .lines()
            .filter_map(|line| {
                let (meta, path) = line.split_once('\t')?;
                Some((path, meta.split(' ').nth(2)?))
            })
            .collect();
        let mut scan = ScanView::default();
        for path in paths {
            let bytes = fs::read(dir.0.join(path)).unwrap();
            let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(&bytes));
            scan.files.insert(path.clone(), digest);
            let head = at_head
                .get(path.as_str())
                .map(|object| (*object).to_owned());
            scan.dirty.insert(path.clone(), head);
        }
        scan
    }

    fn update(dir: &Dir, index: &mut Index, scan: &ScanView) {
        let far = Instant::now() + Duration::from_secs(30);
        let dirty = |(path, digest): (&String, &String)| {
            let version = FileVersion {
                digest: Some(digest.clone()),
                kind: FileKind::Regular,
                dirty: true,
                conflicted: false,
            };
            (path.clone(), version)
        };
        let files: BTreeMap<_, _> = scan.files.iter().map(dirty).collect();
        let at_head =
            |(path, blob): (&String, &Option<String>)| Some((path.clone(), blob.clone()?));
        let look = Arc::new(Look {
            files: Files::from(files),
            head_objects: scan.dirty.iter().filter_map(at_head).collect(),
            ..Look::default()
        });
        index.follow("w", &dir.0, 0, &look, far).unwrap();
    }

    /// The in-flight set, as `path: name`.
    fn in_flight(index: &Index) -> Vec<String> {
        index
            .connection
            .prepare("SELECT path || ': ' || name FROM inflight ORDER BY 1")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// Whether the comparison of `path` is recorded: it is not read again
    /// until the file or its `HEAD` blob changes.
    fn compared(index: &Index, path: &str) -> bool {
        index
            .connection
            .query_row(
                "SELECT COUNT(*) > 0 FROM inflight_files WHERE path = ?1",
                [path],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// Whether `path` is indexed at the scanned version.
    fn indexed(index: &Index, path: &str) -> bool {
        index
            .connection
            .query_row(
                "SELECT COUNT(*) > 0 FROM files WHERE path = ?1 AND digest IS scan_digest",
                [path],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// The failures recorded for `path` at `stage`.
    fn failures(index: &Index, stage: &str, path: &str) -> Option<u32> {
        index
            .connection
            .query_row(
                "SELECT failures FROM retries WHERE path = ?1 AND stage = ?2",
                [path, stage],
                |row| row.get(0),
            )
            .optional()
            .unwrap()
    }

    /// Move `path`'s `HEAD` blob out of the object store; returns where it
    /// was and where it is now.
    fn hide_head_blob(dir: &Dir, path: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let object = git(&dir.0, &["rev-parse", &format!("HEAD:{path}")]);
        let loose = dir
            .0
            .join(".git/objects")
            .join(&object[..2])
            .join(&object[2..]);
        let aside = dir.0.join(format!("aside-{object}"));
        fs::rename(&loose, &aside).unwrap();
        (loose, aside)
    }

    const GATE: &str = "pub fn upload() {}\npub fn gate(role: &str) -> bool { role.is_empty() }\n";

    fn oversized() -> Vec<u8> {
        format!(
            "// {}\npub fn upload() {{}}\n",
            "x".repeat(MAX_SOURCE_BYTES)
        )
        .into_bytes()
    }

    #[test]
    fn an_oversized_head_blob_is_remembered_for_that_version_and_not_read_again() {
        let big = oversized();
        let (dir, mut index) = repo("head-oversize", &[("src/api.rs", &big)]);
        fs::write(dir.0.join("src/api.rs"), GATE).unwrap();
        let scan = head_scan(&dir, &["src/api.rs".into()]);
        update(&dir, &mut index, &scan);
        assert!(indexed(&index, "src/api.rs"));
        assert!(compared(&index, "src/api.rs"), "left pending");
        assert_eq!(in_flight(&index), Vec::<String>::new());
        assert_eq!(failures(&index, Retries::COMPARE, "src/api.rs"), None);
        git(&dir.0, &["commit", "--quiet", "--all", "-m", "small"]);
        fs::write(
            dir.0.join("src/api.rs"),
            format!("{GATE}pub fn quota() {{}}\n"),
        )
        .unwrap();
        update(&dir, &mut index, &head_scan(&dir, &["src/api.rs".into()]));
        assert_eq!(in_flight(&index), ["src/api.rs: quota"]);
    }

    /// Roadmap D7 with C7: a file moved whole keeps its definitions under
    /// the new path, while its in-flight set is compared afresh against the
    /// new path's `HEAD` and nothing is left under the old path.
    #[test]
    fn a_moved_file_keeps_its_definitions_and_is_compared_again_at_its_new_path() {
        let (dir, mut index) = repo("moved-inflight", &[("src/api.rs", b"pub fn upload() {}\n")]);
        fs::write(dir.0.join("src/api.rs"), GATE).unwrap();
        update(&dir, &mut index, &head_scan(&dir, &["src/api.rs".into()]));
        assert_eq!(in_flight(&index), ["src/api.rs: gate"]);
        fs::rename(dir.0.join("src/api.rs"), dir.0.join("src/client.rs")).unwrap();
        update(
            &dir,
            &mut index,
            &head_scan(&dir, &["src/client.rs".into()]),
        );
        let paths: Vec<String> = index
            .symbol("w", "upload", 10)
            .unwrap()
            .into_iter()
            .map(|symbol| symbol.path)
            .collect();
        assert_eq!(paths, ["src/client.rs"]);
        assert_eq!(
            in_flight(&index),
            ["src/client.rs: gate", "src/client.rs: upload"]
        );
        assert!(!compared(&index, "src/api.rs"));
        assert!(compared(&index, "src/client.rs"));
    }

    #[test]
    fn a_binary_head_blob_is_remembered_for_that_version() {
        let binary: &[u8] = b"\x00\xff\xfe pub fn \x00 {{{ \x01\x02";
        let (dir, mut index) = repo("head-binary", &[("src/api.rs", binary)]);
        fs::write(dir.0.join("src/api.rs"), GATE).unwrap();
        update(&dir, &mut index, &head_scan(&dir, &["src/api.rs".into()]));
        assert!(compared(&index, "src/api.rs"), "left pending");
        assert_eq!(failures(&index, Retries::COMPARE, "src/api.rs"), None);
    }

    #[test]
    fn a_binary_working_file_is_indexed_partially_and_says_nothing_in_flight() {
        let (dir, mut index) = repo("work-binary", &[("src/api.rs", b"pub fn upload() {}\n")]);
        fs::write(
            dir.0.join("src/api.rs"),
            b"\x00\xff\xfe pub fn \x00 {{{ \x01",
        )
        .unwrap();
        update(&dir, &mut index, &head_scan(&dir, &["src/api.rs".into()]));
        assert!(indexed(&index, "src/api.rs"), "left pending");
        assert!(compared(&index, "src/api.rs"), "left pending");
        assert_eq!(in_flight(&index), Vec::<String>::new());
        assert_eq!(failures(&index, Retries::INDEX, "src/api.rs"), None);
    }

    #[test]
    fn a_missing_head_blob_is_compared_once_it_is_back() {
        let (dir, mut index) = repo("head-missing", &[("src/api.rs", b"pub fn upload() {}\n")]);
        let (loose, aside) = hide_head_blob(&dir, "src/api.rs");
        fs::write(dir.0.join("src/api.rs"), GATE).unwrap();
        let scan = head_scan(&dir, &["src/api.rs".into()]);
        update(&dir, &mut index, &scan);
        assert!(
            !compared(&index, "src/api.rs"),
            "an unread blob is not compared"
        );
        assert_eq!(failures(&index, Retries::COMPARE, "src/api.rs"), Some(1));
        fs::rename(&aside, &loose).unwrap();
        update(&dir, &mut index, &scan);
        assert_eq!(in_flight(&index), ["src/api.rs: gate"]);
        assert_eq!(failures(&index, Retries::COMPARE, "src/api.rs"), None);
    }

    #[test]
    fn a_head_blob_that_stays_unreadable_is_tried_a_bounded_number_of_times() {
        let (dir, mut index) = repo("head-bound", &[("src/api.rs", b"pub fn upload() {}\n")]);
        let (loose, aside) = hide_head_blob(&dir, "src/api.rs");
        fs::write(dir.0.join("src/api.rs"), GATE).unwrap();
        let scan = head_scan(&dir, &["src/api.rs".into()]);
        let mut passes = 0;
        while !compared(&index, "src/api.rs") {
            update(&dir, &mut index, &scan);
            passes += 1;
            assert!(passes <= 200, "still retried after {passes} passes");
        }
        assert!(passes > 100, "given up after only {passes} passes");
        assert_eq!(in_flight(&index), Vec::<String>::new());
        assert_eq!(failures(&index, Retries::COMPARE, "src/api.rs"), None);
        fs::rename(&aside, &loose).unwrap();
        update(&dir, &mut index, &scan);
        assert_eq!(in_flight(&index), Vec::<String>::new());
        fs::write(
            dir.0.join("src/api.rs"),
            format!("{GATE}pub fn quota() {{}}\n"),
        )
        .unwrap();
        update(&dir, &mut index, &head_scan(&dir, &["src/api.rs".into()]));
        assert_eq!(in_flight(&index), ["src/api.rs: gate", "src/api.rs: quota"]);
    }

    /// A working file that cannot be read for indexing (`break_it` makes it
    /// so after the scan) is tried again with a bound, then given up on
    /// for that version; a new version is indexed and compared.
    fn unreadable_working_file_is_bounded(name: &str, break_it: impl Fn(&Path)) {
        let (dir, mut index) = repo(name, &[("src/api.rs", b"pub fn upload() {}\n")]);
        let full = dir.0.join("src/api.rs");
        fs::write(&full, GATE).unwrap();
        let scan = head_scan(&dir, &["src/api.rs".into()]);
        break_it(&full);
        update(&dir, &mut index, &scan);
        assert_eq!(failures(&index, Retries::INDEX, "src/api.rs"), Some(1));
        let mut passes = 1;
        while failures(&index, Retries::INDEX, "src/api.rs") < Some(Retries::ATTEMPTS) {
            update(&dir, &mut index, &scan);
            passes += 1;
            assert!(passes <= 200, "still retried after {passes} passes");
        }
        assert!(!indexed(&index, "src/api.rs") && !compared(&index, "src/api.rs"));
        let _ = fs::remove_dir_all(&full);
        let _ = fs::remove_file(&full);
        fs::write(&full, format!("{GATE}pub fn quota() {{}}\n")).unwrap();
        update(&dir, &mut index, &head_scan(&dir, &["src/api.rs".into()]));
        assert_eq!(in_flight(&index), ["src/api.rs: gate", "src/api.rs: quota"]);
        assert_eq!(failures(&index, Retries::INDEX, "src/api.rs"), None);
    }

    #[test]
    fn a_working_file_deleted_after_the_scan_is_retried_with_a_bound() {
        unreadable_working_file_is_bounded("work-deleted", |full| fs::remove_file(full).unwrap());
    }

    #[test]
    fn a_working_file_that_is_no_longer_a_regular_file_is_retried_with_a_bound() {
        unreadable_working_file_is_bounded("work-not-file", |full| {
            fs::remove_file(full).unwrap();
            fs::create_dir(full).unwrap();
        });
    }

    #[test]
    fn a_working_file_changed_after_the_scan_is_retried_with_a_bound() {
        unreadable_working_file_is_bounded("work-changed", |full| {
            fs::write(full, "pub fn other() {}\n").unwrap();
        });
    }

    #[test]
    fn a_working_file_without_read_permission_is_retried_with_a_bound() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        unreadable_working_file_is_bounded("work-denied", |full| {
            fs::set_permissions(full, fs::Permissions::from_mode(0o000)).unwrap();
        });
    }

    /// More files than one pass reads whose `HEAD` blobs fail, some
    /// terminally (too large) and some for now (missing), sort before a
    /// good file: it still gets its in-flight entry.
    #[test]
    fn failing_head_blobs_beyond_the_pass_budget_do_not_starve_a_later_file() {
        const PER_PASS: usize = 2;
        let paths: Vec<String> = (0..=PER_PASS)
            .map(|n| format!("src/a{n:03}.rs"))
            .chain(["src/zz.rs".into()])
            .collect();
        let last = paths.len() - 1;
        let versions: Vec<Vec<u8>> = (0..paths.len())
            .map(|n| {
                let mut bytes = if n % 2 == 0 && n != last {
                    oversized()
                } else {
                    Vec::new()
                };
                bytes.extend(format!("pub fn upload() {{}}\n// {n}\n").bytes());
                bytes
            })
            .collect();
        let committed: Vec<(&str, &[u8])> = paths
            .iter()
            .zip(&versions)
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
            .collect();
        let (dir, mut index) = repo("head-starve", &committed);
        index.set_files_per_pass(PER_PASS);
        for (n, path) in paths.iter().enumerate() {
            if n % 2 == 1 && n != last {
                hide_head_blob(&dir, path);
            }
            fs::write(dir.0.join(path), GATE).unwrap();
        }
        let scan = head_scan(&dir, &paths);
        for _ in 0..4 {
            update(&dir, &mut index, &scan);
        }
        assert!(
            in_flight(&index).contains(&"src/zz.rs: gate".to_owned()),
            "starved"
        );
    }

    /// More working files than one pass reads that cannot be read sort
    /// before a good file: it is still indexed and gets its entry.
    #[test]
    fn unreadable_working_files_beyond_the_pass_budget_do_not_starve_a_later_file() {
        const PER_PASS: usize = 1000;
        let paths: Vec<String> = (0..=PER_PASS)
            .map(|n| format!("src/a{n:03}.rs"))
            .chain(["src/zz.rs".into()])
            .collect();
        let committed: Vec<(&str, &[u8])> = paths
            .iter()
            .map(|path| (path.as_str(), b"pub fn upload() {}\n".as_slice()))
            .collect();
        let (dir, mut index) = repo("work-starve", &committed);
        index.set_files_per_pass(PER_PASS);
        for path in &paths {
            fs::write(dir.0.join(path), GATE).unwrap();
        }
        let scan = head_scan(&dir, &paths);
        for path in paths.iter().filter(|path| *path != "src/zz.rs") {
            fs::remove_file(dir.0.join(path)).unwrap();
        }
        for _ in 0..4 {
            update(&dir, &mut index, &scan);
        }
        assert_eq!(in_flight(&index), ["src/zz.rs: gate"], "starved");
    }
}

#[cfg(test)]
#[path = "../tests/properties/core_graph.rs"]
mod core_properties;
