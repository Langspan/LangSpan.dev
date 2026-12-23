//! What the last scan of each workspace found: how the store keeps it, and
//! what a new scan changes in it. All that takes time with the number of
//! files is done here, by the scanner; the state owner writes the outcome.

use super::{IDENTITY_CHANGED, StoreResult, scan::observed_file_state};
use crate::git::observer::{
    Change, FileVersion, Snapshot, Unread, diff_from, holds_commit, same_root,
};
use langspan_core::validate_observed_file;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// A scan of more files than this is stored in rows beside its own, each
/// holding the files whose paths fall in one of `PARTS`, so that a change
/// rewrites one of them. A coordinator from before that reads such a scan as
/// a partial one that found no file yet.
const WHOLE: usize = 4096;
const PARTS: u32 = 256;

/// The last recorded scan, as the state owner hands it to the scanner.
pub(crate) enum Previous {
    None,
    /// `written`: whether the stored rows hold it.
    Known {
        scan: Arc<Snapshot>,
        written: bool,
    },
    /// Read from the store when the coordinator started: the scan's own row
    /// and its parts.
    Stored {
        row: String,
        parts: Vec<String>,
    },
}

/// A scan's own row. `in_parts` counts the files in the rows beside it.
#[derive(Serialize, Deserialize)]
struct Row {
    #[serde(flatten)]
    scan: Snapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    in_parts: Option<u64>,
}

/// The rows to write for a scan.
pub(super) struct Rows {
    pub(super) row: String,
    /// The parts that differ, each by its number; those not named stay.
    pub(super) parts: Vec<(u32, String)>,
    /// Whether every stored part goes first.
    pub(super) afresh: bool,
}

impl Previous {
    /// The scan, and whether the stored rows hold it as they would be written.
    fn load(self) -> StoreResult<(Option<Arc<Snapshot>>, bool)> {
        let (row, parts) = match self {
            Self::None => return Ok((None, false)),
            Self::Known { scan, written } => return Ok((Some(scan), written)),
            Self::Stored { row, parts } => (row, parts),
        };
        let Row { mut scan, in_parts } = serde_json::from_str(&row)?;
        let Some(count) = in_parts else {
            return Ok((Some(Arc::new(scan)), true));
        };
        for part in parts {
            let files: BTreeMap<String, FileVersion> = serde_json::from_str(&part)?;
            scan.files.extend(files);
        }
        let whole = scan.files.len() as u64 == count;
        if whole {
            scan.coverage.omitted = scan.coverage.omitted.saturating_sub(count);
        }
        Ok((Some(Arc::new(scan)), whole))
    }
}

fn part_of(path: &str) -> u32 {
    let mix = |hash: u32, byte| (hash ^ u32::from(byte)).wrapping_mul(16_777_619);
    path.bytes().fold(2_166_136_261, mix) % PARTS
}

impl Rows {
    /// `scan` as rows, given what the stored ones hold.
    fn of(stored: Option<&Snapshot>, scan: &Snapshot) -> StoreResult<Self> {
        if scan.files.len() <= WHOLE {
            return Ok(Self {
                row: serde_json::to_string(scan)?,
                parts: Vec::new(),
                afresh: true,
            });
        }
        let stored = stored.filter(|stored| stored.files.len() > WHOLE);
        let changed: BTreeSet<u32> = match stored {
            None => (0..PARTS).collect(),
            Some(stored) => {
                let (mut old, mut new) =
                    (stored.files.iter().peekable(), scan.files.iter().peekable());
                std::iter::from_fn(|| {
                    loop {
                        let path = match (old.peek(), new.peek()) {
                            (Some((a, _)), Some((b, _))) => *a.min(b),
                            (a, b) => a.or(b)?.0,
                        };
                        let before = old.next_if(|(at, _)| *at == path);
                        if before != new.next_if(|(at, _)| *at == path) {
                            return Some(part_of(path));
                        }
                    }
                })
                .collect()
            }
        };
        let mut parts: BTreeMap<u32, BTreeMap<&String, &FileVersion>> = changed
            .iter()
            .map(|part| (*part, BTreeMap::new()))
            .collect();
        for (path, version) in &scan.files {
            if let Some(part) = parts.get_mut(&part_of(path)) {
                part.insert(path, version);
            }
        }
        let count = scan.files.len() as u64;
        let mut coverage = scan.coverage.clone();
        coverage.omitted += count;
        let row = Row {
            scan: Snapshot {
                root: scan.root.clone(),
                common_dir: scan.common_dir.clone(),
                head: scan.head.clone(),
                head_tree: scan.head_tree.clone(),
                branch: scan.branch.clone(),
                branches: scan.branches.clone(),
                coverage,
                ..Snapshot::default()
            },
            in_parts: Some(count),
        };
        Ok(Self {
            row: serde_json::to_string(&row)?,
            parts: parts
                .iter()
                .map(|(part, files)| Ok((*part, serde_json::to_string(files)?)))
                .collect::<StoreResult<_>>()?,
            afresh: stored.is_none(),
        })
    }
}

/// A scan checked against the last one recorded, and what it changes.
pub(crate) struct VerifiedBaseline {
    pub(super) previous: Option<Arc<Snapshot>>,
    /// Whether the stored rows hold `previous`.
    written: bool,
    /// Whether the checkout is now reached by another path than the one stored.
    pub(super) respelled: bool,
    /// What to compare the next scan with: this one, and for each file it had
    /// no time to read the version last known.
    pub(super) scan: Arc<Snapshot>,
    /// Whether that is what `previous` is.
    pub(super) same: bool,
    pub(super) changes: Vec<Change>,
    rows: Option<Rows>,
    /// When the scan began reading (`Snapshot::scanned_from_ms`).
    pub(crate) scanned_from_ms: Option<u64>,
}

impl VerifiedBaseline {
    pub(crate) fn check(
        registered: &Path,
        previous: Previous,
        snapshot: &Arc<Snapshot>,
    ) -> StoreResult<Self> {
        let root = Path::new(&snapshot.root);
        if registered.as_os_str() != root.as_os_str() && !same_root(registered, root) {
            return Err("scan root differs from the registered physical workspace".into());
        }
        let (mut previous, written) = previous.load()?;
        let mut respelled = false;
        if let Some(old) = &mut previous
            && (old.root != snapshot.root || old.common_dir != snapshot.common_dir)
        {
            if !same_root(Path::new(&old.root), root)
                || !same_root(Path::new(&old.common_dir), Path::new(&snapshot.common_dir))
                || !old.head.as_deref().is_some_and(|head| {
                    holds_commit(root, head, Instant::now() + Duration::from_millis(500))
                        .unwrap_or(false)
                })
            {
                return Err(IDENTITY_CHANGED.into());
            }
            respelled = true;
            let old = Arc::make_mut(old);
            old.root.clone_from(&snapshot.root);
            old.common_dir.clone_from(&snapshot.common_dir);
        }
        let mut checked = Self {
            written,
            respelled,
            scan: snapshot.clone(),
            same: true,
            changes: Vec::new(),
            rows: None,
            scanned_from_ms: snapshot.scanned_from_ms,
            previous,
        };
        let previous = checked.previous.as_ref();
        if previous.is_some_and(|previous| Arc::ptr_eq(previous, snapshot)) {
            return Ok(checked);
        }
        for (path, version) in &snapshot.files {
            validate_observed_file(path, &observed_file_state(Some(version))?)?;
        }
        checked.changes = diff_from(previous.map(|previous| &**previous), snapshot);
        if let Some(previous) = previous {
            checked.scan = carried(previous, snapshot);
        }
        checked.same = previous.is_some_and(|previous| same_scan(previous, &checked.scan));
        if !checked.same && (!checked.changes.is_empty() || snapshot.coverage.omitted == 0) {
            checked.rows = Some(checked.write()?);
        }
        Ok(checked)
    }

    /// Whether the scan found all as the last one did.
    pub(crate) fn found_nothing(&self) -> bool {
        self.same && !self.respelled
    }

    fn write(&self) -> StoreResult<Rows> {
        let stored = self.previous.as_deref().filter(|_| self.written);
        Rows::of(stored, &self.scan)
    }

    pub(super) fn rows(&mut self) -> StoreResult<Rows> {
        self.rows.take().map_or_else(|| self.write(), Ok)
    }

    /// The scan to compare the next one with when this one was not stored.
    pub(super) fn unstored(self) -> Previous {
        Previous::Known {
            written: self.written && self.same,
            scan: self.scan,
        }
    }
}

/// `found`, with the version `previous` has of each file it did not get to.
fn carried(previous: &Snapshot, found: &Arc<Snapshot>) -> Arc<Snapshot> {
    let known: Vec<_> = found
        .unread
        .iter()
        .filter(|(_, reason)| **reason == Unread::Omitted)
        .filter_map(|(path, _)| previous.files.get_key_value(path))
        .collect();
    if known.is_empty() {
        return found.clone();
    }
    let mut scan = Snapshot::clone(found);
    for (path, version) in known {
        scan.files.insert(path.clone(), version.clone());
    }
    Arc::new(scan)
}

/// Whether a scan found all that `stored` holds. What a snapshot does not
/// persist is absent from a stored one, so it is not compared.
fn same_scan(stored: &Snapshot, found: &Snapshot) -> bool {
    let Snapshot {
        root,
        common_dir,
        head,
        head_tree,
        branch,
        files,
        branches,
        coverage,
        unobserved: _,
        unread: _,
        head_objects: _,
        scanned_from_ms: _,
    } = found;
    stored.root == *root
        && stored.common_dir == *common_dir
        && stored.head == *head
        && stored.head_tree == *head_tree
        && stored.branch == *branch
        && stored.files == *files
        && stored.branches == *branches
        && stored.coverage == *coverage
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::observer::FileKind;

    fn scan(files: usize) -> Snapshot {
        let version = |index: usize| FileVersion {
            digest: Some(format!("{index:064x}")),
            kind: FileKind::Regular,
            dirty: false,
            conflicted: false,
        };
        Snapshot {
            root: "/w".into(),
            common_dir: "/w/.git".into(),
            files: (0..files)
                .map(|index| (format!("src/f{index}.rs"), version(index)))
                .collect(),
            ..Snapshot::default()
        }
    }

    /// The stored rows of a workspace, as the store keeps them.
    #[derive(Default)]
    struct Kept(String, BTreeMap<u32, String>);

    impl Kept {
        fn write(&mut self, rows: Rows) -> usize {
            if rows.afresh {
                self.1.clear();
            }
            self.0 = rows.row;
            let written = rows.parts.len();
            self.1.extend(rows.parts);
            written
        }

        fn read(&self) -> (Option<Arc<Snapshot>>, bool) {
            let parts = self.1.values().cloned().collect();
            let row = self.0.clone();
            Previous::Stored { row, parts }.load().unwrap()
        }
    }

    #[test]
    fn a_large_scan_is_stored_in_parts_and_a_change_rewrites_one() {
        let mut kept = Kept::default();
        let small = scan(WHOLE);
        assert_eq!(kept.write(Rows::of(None, &small).unwrap()), 0);
        assert_eq!(kept.0, serde_json::to_string(&small).unwrap());

        let mut large = scan(WHOLE + 100);
        large.coverage.omitted = 7;
        assert_eq!(
            kept.write(Rows::of(Some(&small), &large).unwrap()),
            PARTS as usize
        );
        assert_eq!(kept.read(), (Some(Arc::new(large.clone())), true));
        let older: Snapshot = serde_json::from_str(&kept.0).unwrap();
        assert!(older.files.is_empty() && older.coverage.omitted > WHOLE as u64);

        let mut edited = large.clone();
        edited.files.get_mut("src/f9.rs").unwrap().dirty = true;
        assert_eq!(kept.write(Rows::of(Some(&large), &edited).unwrap()), 1);
        assert_eq!(kept.read(), (Some(Arc::new(edited.clone())), true));
        edited.files.remove("src/f9.rs");
        edited
            .files
            .insert("src/new.rs".into(), scan(1).files["src/f0.rs"].clone());
        kept.write(Rows::of(kept.read().0.as_deref(), &edited).unwrap());
        assert_eq!(kept.read(), (Some(Arc::new(edited)), true));

        kept.1.pop_first();
        let (torn, whole) = kept.read();
        assert!(!whole && torn.unwrap().coverage.is_partial());

        kept.write(Rows::of(Some(&large), &small).unwrap());
        assert!(kept.1.is_empty());
        assert_eq!(kept.read(), (Some(Arc::new(small)), true));
    }

    /// A file a scan had no time to read keeps the version last known, so what
    /// changed in it meanwhile is found by the scan that reads it.
    #[test]
    fn what_a_scan_did_not_get_to_is_compared_with_what_was_known_before() {
        let first = Arc::new(scan(3));
        let check = |previous: &Arc<Snapshot>, found: Snapshot| {
            let previous = Previous::Known {
                scan: previous.clone(),
                written: true,
            };
            VerifiedBaseline::check(Path::new("/w"), previous, &Arc::new(found)).unwrap()
        };
        let mut found = scan(3);
        let left = "src/f1.rs".to_owned();
        found.files.remove(&left);
        found.coverage.omitted = 1;
        found.unobserved.insert(left.clone());
        found.unread.insert(left.clone(), Unread::Omitted);
        let partial = check(&first, found);
        assert!(partial.changes.is_empty());
        assert_eq!(partial.scan.files, first.files);

        let mut whole = scan(3);
        whole.files.get_mut(&left).unwrap().digest = Some("f".repeat(64));
        let next = check(&partial.scan, whole);
        assert_eq!(next.changes.len(), 1);
        assert_eq!(next.changes[0].before, first.files.get(&left).cloned());
        assert!(!next.changes[0].before_unknown);

        let mut gone = scan(3);
        gone.files.remove(&left);
        assert_eq!(check(&partial.scan, gone).changes[0].after, None);
    }

    #[test]
    fn a_checkout_reached_by_another_path_is_respelled_and_another_one_refused() {
        let base = std::env::temp_dir().join(format!("ls-respelled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        std::fs::create_dir_all(real.join("elsewhere")).unwrap();
        let git = |args: &[&str]| {
            let ran = std::process::Command::new("git")
                .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
                .args(args)
                .current_dir(&real)
                .output()
                .unwrap();
            assert!(ran.status.success(), "git {args:?}");
            String::from_utf8(ran.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q", "."]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let head = git(&["rev-parse", "HEAD"]);
        let link = base.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let at = |root: &Path, head: &str| {
            Arc::new(Snapshot {
                root: root.to_str().unwrap().into(),
                common_dir: root.join(".git").to_str().unwrap().into(),
                head: Some(head.into()),
                ..Snapshot::default()
            })
        };
        let check = |old: &Arc<Snapshot>, found: &Arc<Snapshot>| {
            let previous = Previous::Known {
                scan: old.clone(),
                written: true,
            };
            VerifiedBaseline::check(&link, previous, found)
        };
        let found = at(&real, &head);
        let checked = check(&at(&link, &head), &found).unwrap();
        assert!(checked.respelled, "the stored root is another spelling");
        assert_eq!(checked.previous.unwrap().root, found.root);
        assert!(!check(&found, &found).unwrap().respelled);
        for other in [
            at(&link, &"1".repeat(40)),
            at(&real.join("elsewhere"), &head),
        ] {
            assert!(check(&other, &found).is_err(), "{}", other.root);
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
