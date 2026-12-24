//! `git status` from a private copy of the index that holds Git's untracked
//! cache ([ADR 0011](../../docs/adr/0011-shell-writes.md)).

use crate::git::GitError;
use std::{path::Path, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copy {
    Make,
    Find,
}

pub(crate) fn status(
    copy: Copy,
    state_dir: &Path,
    (root, git_dir): (&Path, &Path),
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, GitError> {
    #[cfg(unix)]
    if let Some(printed) = unix::status(copy, (state_dir, root, git_dir), args, deadline, limit) {
        return Ok(printed);
    }
    crate::git::output(root, args, deadline, limit)
}

#[cfg(unix)]
pub(crate) mod unix {
    use super::Copy;
    use crate::{
        fs::local::{new_private_directory, private_directory},
        git::{Locks, oid::Oid, run_locking},
        ids::wire_id,
        shell::index_times::settled,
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
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    const RENEW: Duration = Duration::from_secs(10 * 60);
    const UNUSED: Duration = Duration::from_secs(24 * 60 * 60);
    static MADE: AtomicU64 = AtomicU64::new(0);
    const REDIRECTS: [&str; 4] = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ];
    const CACHED: [&str; 8] = [
        "-c",
        "core.trustctime=true",
        "-c",
        "core.checkStat=default",
        "-c",
        "core.untrackedCache=true",
        "-c",
        "status.showUntrackedFiles=all",
    ];
    const APART: [&str; 6] = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "hook.post-index-change.enabled=false",
        "-c",
        "core.splitIndex=false",
    ];

    pub(crate) struct Source {
        pub(super) index: PathBuf,
        pub(super) found: Metadata,
    }

    pub(super) fn status(
        copy: Copy,
        (state_dir, root, git_dir): (&Path, &Path, &Path),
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
        let source = Source::of(&git_dir.join("index"))?;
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
        let usable = |found: Metadata| copy == Copy::Find || younger(&found, RENEW);
        let printed = if fs::symlink_metadata(&kept).is_ok_and(usable) {
            let printed = ask(&kept, &[], Locks::None)?;
            fs::symlink_metadata(&kept).ok()?;
            printed
        } else if copy == Copy::Find {
            return None;
        } else {
            let clock = UNIX_EPOCH + Duration::from_millis(crate::shell::now_ms());
            let making = Making::new(&folder, &checkout, &source, clock)?;
            let printed = ask(&making.index(), &APART, Locks::Optional)?;
            making.publish(&kept, hash_length(&printed));
            prune(&folder, &checkout, &kept);
            printed
        };
        let still = {
            let mut untracked = printed
                .split(|byte| *byte == 0)
                .filter_map(|entry| entry.strip_prefix(b"? "))
                .map(|path| Path::new(OsStr::from_bytes(path)));
            source.unmoved() && repositories_still(root, &mut untracked)
        };
        still.then_some(printed)
    }

    /// The cache does not see a directory become a repository or stop being one.
    pub(crate) fn repositories_still<P: AsRef<Path>>(
        root: &Path,
        mut untracked: impl Iterator<Item = P>,
    ) -> bool {
        let mut plain = BTreeSet::new();
        untracked.all(|path| {
            let path = path.as_ref();
            if path.as_os_str().as_bytes().ends_with(b"/") {
                return is_repository(&root.join(path));
            }
            path.ancestors()
                .skip(1)
                .take_while(|folder| {
                    !folder.as_os_str().is_empty() && plain.insert(folder.to_path_buf())
                })
                .all(|folder| !is_repository(&root.join(folder)))
        })
    }

    fn hash_length(printed: &[u8]) -> Option<usize> {
        let mut entries = printed.split(|byte| *byte == 0);
        let head = entries.find_map(|entry| entry.strip_prefix(b"# branch.oid "))?;
        let head = std::str::from_utf8(head).ok()?;
        Oid::is_valid(head).then_some(head.len() / 2)
    }

    fn is_repository(folder: &Path) -> bool {
        let git = folder.join(".git");
        let pointed = fs::read_to_string(&git)
            .ok()
            .and_then(|text| Some(folder.join(text.strip_prefix("gitdir: ")?.trim_end())));
        pointed.unwrap_or(git).join("HEAD").exists()
    }

    impl Source {
        pub(crate) fn of(index: &Path) -> Option<Self> {
            let found = fs::symlink_metadata(index).ok()?;
            found.is_file().then(|| Self {
                index: index.to_path_buf(),
                found,
            })
        }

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

    pub(crate) struct Making {
        directory: PathBuf,
        started: SystemTime,
        copied: u64,
    }

    impl Drop for Making {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    impl Making {
        pub(crate) fn new(
            folder: &Path,
            checkout: &str,
            source: &Source,
            clock: SystemTime,
        ) -> Option<Self> {
            private_directory(folder).ok()?;
            let number = MADE.fetch_add(1, Ordering::Relaxed);
            let name = format!("{checkout}.{}-{number}.new", std::process::id());
            let directory = folder.join(name);
            let _ = fs::remove_dir_all(&directory);
            new_private_directory(&directory).ok()?;
            let stamped = fs::symlink_metadata(&directory).ok()?.modified().ok()?;
            let mut making = Self {
                directory,
                started: stamped.min(clock),
                copied: 0,
            };
            fs::copy(&source.index, making.index()).ok()?;
            making.copied = fs::symlink_metadata(making.index()).ok()?.ino();
            making.date(source.found.modified().ok()?)?;
            source.unmoved().then_some(making)
        }

        pub(crate) fn index(&self) -> PathBuf {
            self.directory.join("index")
        }

        /// Git looks again at whatever changed no earlier than its index did.
        fn date(&self, modified: SystemTime) -> Option<()> {
            let file = File::options().write(true).open(self.index()).ok()?;
            file.set_permissions(Permissions::from_mode(0o600)).ok()?;
            file.set_modified(modified).ok()?;
            rustix::fs::fsync(&file).ok()
        }

        /// Git replaces an index it writes. One it left as it was copied must
        /// not get a later date: that would hide what changed before it.
        pub(crate) fn publish(&self, kept: &Path, hash: Option<usize>) -> bool {
            let written =
                fs::symlink_metadata(self.index()).is_ok_and(|now| now.ino() != self.copied);
            written
                && self.settled(hash) == Some(true)
                && self.date(self.started).is_some()
                && fs::rename(self.index(), kept).is_ok()
        }

        fn settled(&self, hash: Option<usize>) -> Option<bool> {
            let started = self.started.duration_since(UNIX_EPOCH).ok()?.as_secs();
            let index = fs::read(self.index()).ok()?;
            settled(&index, hash?, u32::try_from(started).ok()?)
        }
    }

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

    /// FAT, for one, keeps no directory times.
    #[cfg(target_os = "macos")]
    pub(crate) fn stamps_folders(root: &Path) -> bool {
        rustix::fs::statfs(root).is_ok_and(|stat| {
            let name: Vec<u8> = stat
                .f_fstypename
                .iter()
                .map(|letter| letter.cast_unsigned())
                .take_while(|letter| *letter != 0)
                .collect();
            matches!(name.as_slice(), b"apfs" | b"hfs")
        })
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn stamps_folders(root: &Path) -> bool {
        File::open(root).is_ok_and(|root| crate::git::ref_lock::local_filesystem(&root))
    }
}

#[cfg(all(test, unix))]
#[path = "kept_index_tests.rs"]
mod tests;
