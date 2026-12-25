//! `git status` from a private copy of the index that holds Git's untracked
//! cache ([ADR 0011](../../docs/adr/0011-shell-writes.md)).

use crate::git::GitError;
use std::{path::Path, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copy {
    Make,
    Find,
    Keep,
}

pub(crate) use unix::is_due;

pub(crate) fn status(
    copy: Copy,
    state_dir: &Path,
    (root, git_dir): (&Path, &Path),
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, GitError> {
    if let Some(printed) = unix::status(copy, (state_dir, root, git_dir), args, deadline, limit) {
        return Ok(printed);
    }
    if copy == Copy::Keep {
        return Ok(Vec::new());
    }
    crate::git::output(root, args, deadline, limit)
}

mod unix {
    use super::Copy;
    use crate::{
        fs::local::{new_private_directory, private_directory},
        git::{Locks, oid::Oid, run_locking},
        ids::wire_id,
        process::bounded::poll_until,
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

    pub(super) struct Source {
        pub(super) index: PathBuf,
        pub(super) found: Metadata,
    }

    struct Place {
        source: Source,
        folder: PathBuf,
        checkout: String,
        kept: PathBuf,
    }

    impl Place {
        fn of((state_dir, root, git_dir): (&Path, &Path, &Path)) -> Option<Self> {
            let redirected = |name: &&str| std::env::var_os(name).is_some();
            if REDIRECTS.iter().any(redirected) || !stamps_folders(root) {
                return None;
            }
            let index = git_dir.join("index");
            let found = fs::symlink_metadata(&index).ok()?;
            let folder = state_dir.join("git-index");
            let checkout = wire_id("index", &[&root.to_string_lossy()]);
            let kept = folder.join(format!("{checkout}.{}", stamp(&found)));
            found.is_file().then_some(Self {
                source: Source { index, found },
                folder,
                checkout,
                kept,
            })
        }

        fn is_kept(&self) -> bool {
            fs::symlink_metadata(&self.kept).is_ok()
        }

        fn is_fresh(&self) -> bool {
            fs::symlink_metadata(&self.kept).is_ok_and(|found| younger(&found, RENEW))
        }
    }

    pub(crate) fn is_due(state_dir: &Path, root: &Path, git_dir: &Path) -> bool {
        Place::of((state_dir, root, git_dir)).is_some_and(|place| !place.is_fresh())
    }

    fn turn(state_dir: &Path, checkout: &str, deadline: Instant) -> Option<Option<File>> {
        let folder = state_dir.join("git-index-turns");
        let of_sixteen = checkout.chars().last()?.to_string();
        let lock = private_directory(&folder)
            .and_then(|()| crate::fs::local::private_file(&folder.join(of_sixteen), true));
        let Ok(lock) = lock else {
            return Some(None);
        };
        if lock.try_lock().is_ok() {
            return Some(Some(lock));
        }
        let free = || Ok(lock.try_lock().is_ok().then_some(None));
        poll_until(deadline, Duration::from_millis(5), free).ok()?
    }

    pub(super) fn status(
        copy: Copy,
        places @ (state_dir, root, _): (&Path, &Path, &Path),
        args: &[&str],
        deadline: Instant,
        limit: usize,
    ) -> Option<Vec<u8>> {
        let place = Place::of(places)?;
        let is_ready = || match copy {
            Copy::Keep => place.is_fresh(),
            Copy::Make | Copy::Find => place.is_kept(),
        };
        let _turn = match copy {
            Copy::Make | Copy::Keep if !is_ready() => turn(state_dir, &place.checkout, deadline)?,
            _ => None,
        };
        let Place {
            source,
            folder,
            checkout,
            kept,
        } = &place;
        let ask = |index: &Path, more: &[&str], locks| {
            let args: Vec<&str> = CACHED.iter().chain(more).chain(args).copied().collect();
            let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.as_os_str())];
            let (status, printed, warned) =
                run_locking(root, &args, &env, deadline, limit, locks).ok()?;
            (status.success() && warned.is_empty()).then_some(printed)
        };
        let printed = if is_ready() {
            if copy == Copy::Keep {
                return Some(Vec::new());
            }
            let printed = ask(kept, &[], Locks::None)?;
            fs::symlink_metadata(kept).ok()?;
            printed
        } else if copy == Copy::Find {
            return None;
        } else {
            let clock = UNIX_EPOCH + Duration::from_millis(crate::shell::now_ms());
            let making = Making::new(folder, checkout, source, clock)?;
            let printed = ask(&making.index(), &APART, Locks::Optional)?;
            making.publish(kept, hash_length(&printed));
            prune(folder, checkout, kept);
            printed
        };
        (source.unmoved() && repositories_still(root, &printed)).then_some(printed)
    }

    /// The cache does not see a directory become a repository or stop being one.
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

    pub(super) struct Making {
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
        pub(super) fn new(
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

        pub(super) fn index(&self) -> PathBuf {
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
        pub(super) fn publish(&self, kept: &Path, hash: Option<usize>) {
            let written =
                fs::symlink_metadata(self.index()).is_ok_and(|now| now.ino() != self.copied);
            if written && self.settled(hash) == Some(true) && self.date(self.started).is_some() {
                let _ = fs::rename(self.index(), kept);
            }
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
    fn stamps_folders(root: &Path) -> bool {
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
    fn stamps_folders(root: &Path) -> bool {
        const EXT: u32 = 0xef53;
        const XFS: u32 = 0x58465342;
        const BTRFS: u32 = 0x9123683e;
        const TMPFS: u32 = 0x01021994;
        rustix::fs::statfs(root)
            .is_ok_and(|stat| matches!(stat.f_type as u32, EXT | XFS | BTRFS | TMPFS))
    }
}

#[cfg(all(test, unix))]
#[path = "kept_index_tests.rs"]
mod tests;
