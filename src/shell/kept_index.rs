//! `git status` from LangSpan's own copy of a checkout's index, with Git's
//! untracked cache in it, so directories nothing was added to are not listed
//! again ([ADR 0011](../../docs/adr/0011-shell-writes.md)).
//!
//! The cache has to be written into an index, and the user's is not ours to
//! write. A copy belongs to one state of that index: when it is replaced, so
//! is the copy. Whatever is out of the ordinary is asked as if there was none.

use crate::git::GitError;
use std::{path::Path, time::Instant};

/// What `git ARGS`, a `status` of the checkout `root` that lists every
/// untracked file, prints.
pub(crate) fn status(
    state_dir: &Path,
    (root, git_dir): (&Path, &Path),
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, GitError> {
    #[cfg(unix)]
    if let Some(printed) = unix::status(state_dir, root, git_dir, args, deadline, limit) {
        return Ok(printed);
    }
    crate::git::output(root, args, deadline, limit)
}

#[cfg(unix)]
mod unix {
    use crate::{
        fs::local::{new_private_directory, private_directory},
        git::{Locks, run_locking},
        ids::wire_id,
    };
    use std::{
        collections::BTreeSet,
        ffi::OsStr,
        fs::{self, File, Metadata, Permissions},
        os::unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, PermissionsExt},
        },
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
        time::{Duration, Instant, SystemTime},
    };

    /// A copy older than this is made again, with what changed since.
    const RENEW: Duration = Duration::from_secs(10 * 60);
    /// A copy this old belongs to a checkout nobody works in.
    const UNUSED: Duration = Duration::from_secs(24 * 60 * 60);
    static MADE: AtomicU64 = AtomicU64::new(0);
    /// Any of these points Git at another checkout or index.
    const REDIRECTS: [&str; 4] = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ];
    const CACHED: [&str; 4] = [
        "-c",
        "core.untrackedCache=true",
        "-c",
        "status.showUntrackedFiles=all",
    ];
    /// Writing a copy must run no hook and leave no shared index beside the
    /// user's.
    const APART: [&str; 6] = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "hook.post-index-change.enabled=false",
        "-c",
        "core.splitIndex=false",
    ];

    struct Source {
        index: PathBuf,
        found: Metadata,
    }

    pub(super) fn status(
        state_dir: &Path,
        root: &Path,
        git_dir: &Path,
        args: &[&str],
        deadline: Instant,
        limit: usize,
    ) -> Option<Vec<u8>> {
        if REDIRECTS
            .iter()
            .any(|name| std::env::var_os(name).is_some())
            || !stamps_folders(root)
        {
            return None;
        }
        let index = git_dir.join("index");
        let found = fs::symlink_metadata(&index).ok()?;
        if !found.is_file() {
            return None;
        }
        let source = Source { index, found };
        let folder = state_dir.join("git-index");
        let checkout = wire_id("index", &[&root.to_string_lossy()]);
        let kept = folder.join(format!("{checkout}.{}", stamp(&source.found)));
        let ask = |index: &Path, more: &[&str], locks| {
            let args: Vec<&str> = CACHED.iter().chain(more).chain(args).copied().collect();
            let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.as_os_str())];
            let (status, printed, warned) =
                run_locking(root, &args, &env, deadline, limit, locks).ok()?;
            (status.success() && warned.is_empty()).then_some(printed)
        };
        let printed = if fs::symlink_metadata(&kept).is_ok_and(|copy| younger(&copy, RENEW)) {
            let printed = ask(&kept, &[], Locks::None)?;
            fs::symlink_metadata(&kept).ok()?;
            printed
        } else {
            let making = Making::new(&folder, &checkout, &source)?;
            let printed = ask(&making.index(), &APART, Locks::Optional)?;
            making.publish(&kept);
            prune(&folder, &checkout, &kept);
            printed
        };
        (source.unmoved() && repositories_still(root, &printed)).then_some(printed)
    }

    /// Whether every untracked directory listed as another repository is one
    /// now, and none that holds a listed file is. The cache sees neither
    /// change, and would hide files or show another repository's.
    fn repositories_still(root: &Path, printed: &[u8]) -> bool {
        let mut plain = BTreeSet::new();
        printed
            .split(|byte| *byte == 0)
            .filter_map(|entry| entry.strip_prefix(b"? "))
            .all(|path| {
                let path = Path::new(OsStr::from_bytes(path));
                if path.as_os_str().as_bytes().ends_with(b"/") {
                    return is_repository(&root.join(path));
                }
                path.ancestors()
                    .skip(1)
                    .take_while(|folder| !folder.as_os_str().is_empty() && plain.insert(*folder))
                    .all(|folder| !is_repository(&root.join(folder)))
            })
    }

    fn is_repository(folder: &Path) -> bool {
        let git = folder.join(".git");
        let pointed = fs::read_to_string(&git)
            .ok()
            .and_then(|text| Some(folder.join(text.strip_prefix("gitdir: ")?.trim_end())));
        pointed.unwrap_or(git).join("HEAD").exists()
    }

    impl Source {
        fn unmoved(&self) -> bool {
            fs::symlink_metadata(&self.index).is_ok_and(|now| stamp(&now) == stamp(&self.found))
        }
    }

    fn stamp(meta: &Metadata) -> String {
        let fields = [
            i128::from(meta.dev()),
            i128::from(meta.ino()),
            i128::from(meta.size()),
            i128::from(meta.mtime()),
            i128::from(meta.mtime_nsec()),
            i128::from(meta.ctime()),
            i128::from(meta.ctime_nsec()),
        ]
        .map(|field| field.to_string());
        wire_id("stamp", &fields.each_ref().map(String::as_str))
    }

    fn younger(meta: &Metadata, limit: Duration) -> bool {
        meta.modified()
            .is_ok_and(|then| then.elapsed().is_ok_and(|age| age < limit))
    }

    /// A copy in a directory of its own until Git has filled it.
    struct Making {
        directory: PathBuf,
        /// By the file system's clock, before the copy was read.
        started: SystemTime,
    }

    impl Drop for Making {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    impl Making {
        fn new(folder: &Path, checkout: &str, source: &Source) -> Option<Self> {
            private_directory(folder).ok()?;
            let number = MADE.fetch_add(1, Ordering::Relaxed);
            let name = format!("{checkout}.{}-{number}.new", std::process::id());
            let directory = folder.join(name);
            let _ = fs::remove_dir_all(&directory);
            new_private_directory(&directory).ok()?;
            let started = fs::symlink_metadata(&directory).ok()?.modified().ok()?;
            let making = Self { directory, started };
            fs::copy(&source.index, making.index()).ok()?;
            making.date(source.found.modified().ok()?)?;
            source.unmoved().then_some(making)
        }

        fn index(&self) -> PathBuf {
            self.directory.join("index")
        }

        /// Git compares the content of a file, and lists a directory, that
        /// changed no earlier than the index did. So a copy is as old as what
        /// it was made from, and a filled one as old as its reading's start:
        /// what changed meanwhile is looked at again.
        fn date(&self, modified: SystemTime) -> Option<()> {
            let file = File::options().write(true).open(self.index()).ok()?;
            file.set_permissions(Permissions::from_mode(0o600)).ok()?;
            file.set_modified(modified).ok()?;
            rustix::fs::fsync(&file).ok()
        }

        fn publish(&self, kept: &Path) {
            if self.date(self.started).is_some() {
                let _ = fs::rename(self.index(), kept);
            }
        }
    }

    /// Remove this checkout's older copies, those nobody uses (their checkout
    /// may be gone) and what a stopped hook left half made. A reader
    /// that loses its copy meanwhile sees that and asks Git the ordinary way.
    fn prune(folder: &Path, checkout: &str, kept: &Path) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let ours = entry.file_name().to_string_lossy().starts_with(checkout);
            if meta.is_dir() && !younger(&meta, RENEW) {
                let _ = fs::remove_dir_all(&path);
            } else if meta.is_file() && path != kept && (ours || !younger(&meta, UNUSED)) {
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// Whether a directory's own times show that an entry came or went, which
    /// the untracked cache relies on and FAT does not keep.
    #[cfg(target_os = "macos")]
    fn stamps_folders(root: &Path) -> bool {
        rustix::fs::statfs(root).is_ok_and(|stat| {
            let name: Vec<u8> = stat
                .f_fstypename
                .iter()
                .map(|letter| letter.to_ne_bytes()[0])
                .take_while(|letter| *letter != 0)
                .collect();
            matches!(name.as_slice(), b"apfs" | b"hfs")
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn stamps_folders(root: &Path) -> bool {
        File::open(root).is_ok_and(|root| crate::git::ref_lock::local_filesystem(&root))
    }
}

#[cfg(all(test, unix))]
#[path = "kept_index_tests.rs"]
mod tests;
