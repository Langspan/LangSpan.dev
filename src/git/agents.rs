//! An agent may write to all of its folder, `.git` included. So no Git of LangSpan reads that
//! configuration or runs those hooks: it works in a worktree of the person's repository that only
//! LangSpan writes, and `HEAD`, refs, logs and index of the folder are read as data.

use super::{GitError, Identity, Locks, Ran, oid::Oid, start};
use crate::time::clock::UnixMs;
use rustix::{
    fd::OwnedFd,
    fs::{AtFlags, CWD, Mode, OFlags, openat},
};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    time::{Instant, SystemTime},
};

pub(crate) use crate::hosts::vendor::{CODEX_FOLDERS, FOLDERS};
pub(crate) const OURS: &str = "folder-git";
const HIDDEN: &str = "folder-moves";

const RUN_NOTHING: [&str; 10] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "hook.reference-transaction.enabled=false",
    "-c",
    "hook.post-index-change.enabled=false",
    "-c",
    "hook.post-checkout.enabled=false",
];
const GIT: &str = "git";
pub(crate) const SEEN: &str = "HEAD";
pub(crate) const INDEX: &str = "index";
pub(crate) const BUSY: [&str; 5] = [
    "rebase-merge",
    "rebase-apply",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
];
const MOST: u64 = 1 << 30;
const LISTED: usize = 64 << 20;

static AS_THE_AGENT: AtomicBool = AtomicBool::new(false);
static NAMES: AtomicU64 = AtomicU64::new(0);

pub(super) fn run_as_the_agent() {
    AS_THE_AGENT.store(true, Relaxed);
}

pub(crate) struct Agents {
    pub(crate) top: PathBuf,
    pub(crate) ours: PathBuf,
    pub(crate) git: PathBuf,
}

fn io(error: io::Error) -> GitError {
    GitError::Io(format!("an agent's folder cannot be read: {error}"))
}

fn split(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let found = path.ancestors().filter_map(|top| {
        let kind = top.parent()?.parent()?;
        let there = kind.with_file_name(OURS).is_dir() || is_from_0_71(top);
        Some((top.to_owned(), ours_of(top).filter(|_| there)?))
    });
    found.last()
}

pub(crate) fn of(path: &Path) -> Result<Option<Agents>, GitError> {
    let named = std::path::absolute(path).map_err(io)?;
    let real = named.canonicalize().unwrap_or_else(|_| named.clone());
    let Some((top, ours)) = split(&real).or_else(|| split(&named)) else {
        return Ok(None);
    };
    let is_dir = |one: &Path| one.symlink_metadata().is_ok_and(|one| one.is_dir());
    let all_real = top.ancestors().take(3).all(is_dir);
    let git = fs::read_to_string(ours.join(GIT)).map(PathBuf::from);
    match git.ok().filter(|_| all_real) {
        Some(git) if git.is_dir() => Ok(Some(Agents { top, ours, git })),
        Some(git) => Err(GitError::Invalid(format!(
            "the person's repository is not at {} any more, so nothing from {} reaches main",
            git.ancestors().nth(3).unwrap_or(&git).display(),
            top.display()
        ))),
        None => Err(GitError::Invalid(format!(
            "{} is not a folder of this LangSpan",
            top.display()
        ))),
    }
}

pub(crate) fn see(path: &Path, deadline: Instant) -> Result<(), GitError> {
    of(path)?.map_or(Ok(()), |agents| agents.follow(deadline))
}

pub(crate) fn is_from_0_71(top: &Path) -> bool {
    let is_hash = |hash: &str| hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    let named = |all: &Path| Some(is_hash(all.file_name()?.to_str()?.rsplit_once('-')?.1));
    let state = |all: &Path| Some(all.parent()?.with_file_name("line").is_dir());
    top.parent().is_some_and(|all| {
        let kind = all.parent().is_some_and(|kind| kind.ends_with(FOLDERS));
        kind && named(all) == Some(true) && state(all) == Some(true)
    })
}

pub(crate) fn ours_of(top: &Path) -> Option<PathBuf> {
    let kind = top.parent()?.parent()?;
    let known = [FOLDERS, CODEX_FOLDERS]
        .iter()
        .any(|one| kind.ends_with(one));
    known.then(|| Some(kind.with_file_name(OURS).join(top.strip_prefix(kind).ok()?)))?
}

pub(crate) fn folder_of(ours: &Path) -> Option<PathBuf> {
    let codex = ours.file_name()?.as_encoded_bytes().starts_with(b"codex-");
    let kind = ours.parent()?.parent()?;
    let all = kind.with_file_name(if codex { CODEX_FOLDERS } else { FOLDERS });
    Some(all.join(ours.strip_prefix(kind).ok()?))
}

pub(crate) fn known_as(top: &Path) -> Result<Agents, GitError> {
    let gone = || {
        let ours = ours_of(top).filter(|_| top.symlink_metadata().is_err())?;
        let git = PathBuf::from(fs::read_to_string(ours.join(GIT)).ok()?);
        let top = top.to_owned();
        git.is_dir().then_some(Agents { top, ours, git })
    };
    match gone() {
        Some(gone) => Ok(gone),
        None => of(top)?.ok_or_else(|| super::corrupt("not a folder of an agent")),
    }
}

pub(crate) fn real(top: &Path) -> PathBuf {
    let gone = || Some(top.parent()?.canonicalize().ok()?.join(top.file_name()?));
    top.canonicalize().ok().or_else(gone).unwrap_or(top.into())
}

pub(crate) fn hidden(top: &Path) -> Option<PathBuf> {
    let kind = top.parent()?.parent()?;
    let known = [FOLDERS, CODEX_FOLDERS]
        .iter()
        .any(|one| kind.ends_with(one));
    let below = top.strip_prefix(kind).ok()?;
    known.then(|| kind.with_file_name(HIDDEN).join(below))
}

impl Agents {
    pub(crate) fn identity(&self) -> Result<Identity, GitError> {
        let common = self.git.ancestors().nth(2).map(Path::to_owned);
        Ok(Identity {
            root: self.top.clone(),
            common_dir: common.ok_or_else(|| super::corrupt("no repository"))?,
        })
    }

    fn directory<'n>(&self, name: &'n str, make: bool) -> io::Result<(OwnedFd, &'n str)> {
        let how = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let (above, last) = name.rsplit_once('/').unwrap_or(("", name));
        let mut at = openat(CWD, &self.top, how, Mode::empty())?;
        for part in [".git"].into_iter().chain(above.split('/')) {
            if matches!(part, "" | "." | "..") {
                continue;
            }
            if make {
                let _ = rustix::fs::mkdirat(&at, part, Mode::from_raw_mode(0o755));
            }
            at = openat(&at, part, how, Mode::empty())?;
        }
        Ok((at, last))
    }

    fn open(&self, name: &str, how: OFlags) -> io::Result<File> {
        let (at, last) = self.directory(name, false)?;
        let how = how | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = File::from(openat(&at, last, how, Mode::from_raw_mode(0o644))?);
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > MOST {
            return Err(io::Error::other(format!("{name} is no ordinary file")));
        }
        Ok(file)
    }

    pub(crate) fn read(&self, name: &str) -> Result<Option<Vec<u8>>, GitError> {
        let mut file = match self.open(name, OFlags::RDONLY) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            file => file.map_err(io)?,
        };
        let mut all = Vec::new();
        Read::by_ref(&mut file)
            .take(MOST)
            .read_to_end(&mut all)
            .map_err(io)?;
        Ok(Some(all))
    }

    pub(crate) fn at(&self, top: &Path) -> Self {
        Self {
            top: top.to_owned(),
            ours: self.ours.clone(),
            git: self.git.clone(),
        }
    }

    pub(crate) fn is_there(&self) -> bool {
        self.top.symlink_metadata().is_ok()
    }

    fn below(&self, name: &str) -> io::Result<Vec<String>> {
        let (mut open, mut files) = (vec![name.to_owned()], Vec::new());
        while let Some(name) = open.pop() {
            let at = match self.directory(&format!("{name}/"), false) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                at => at?.0,
            };
            for one in rustix::fs::Dir::read_from(&at)? {
                let one = one?;
                let last = one.file_name().to_str().map_err(io::Error::other)?;
                if matches!(last, "." | "..") {
                    continue;
                }
                let stat = rustix::fs::statat(&at, last, AtFlags::SYMLINK_NOFOLLOW)?;
                let is_dir = rustix::fs::FileType::from_raw_mode(stat.st_mode).is_dir();
                let to = if is_dir { &mut open } else { &mut files };
                to.push(format!("{name}/{last}"));
            }
        }
        Ok(files)
    }

    pub(crate) fn known(
        &self,
        by: Instant,
    ) -> Result<(BTreeSet<String>, BTreeSet<String>), GitError> {
        let made = format!("{}/made", self.held());
        let ask = ["for-each-ref", "--format=%(objectname)", &made];
        let held = self.git(&ask, &[], Stdio::null(), by)?;
        let mut logs: BTreeSet<_> = held.lines().map(str::to_owned).collect();
        if !self.is_there() {
            let seen = fs::read_to_string(self.ours.join(SEEN)).map_err(io)?;
            return Ok((BTreeSet::from([seen.trim_end().to_owned()]), logs));
        }
        self.follow(by)?;
        let mut names = BTreeSet::from([self.head()?]);
        let is_theirs = |name: &str| name.starts_with("refs/remotes/");
        let packed = self.text("packed-refs")?.unwrap_or_default();
        let packed = packed.lines().filter(|line| !line.starts_with(['#', '^']));
        for line in packed {
            let (id, name) = line.split_once(' ').unwrap_or((line, ""));
            let to = if is_theirs(name) {
                &mut logs
            } else {
                &mut names
            };
            to.insert(id.to_owned());
        }
        for name in self.below("refs").map_err(io)? {
            let id = self.text(&name)?.unwrap_or_default();
            if !id.starts_with("ref: ") {
                let to = if is_theirs(&name) {
                    &mut logs
                } else {
                    &mut names
                };
                to.insert(id.trim_end().to_owned());
            }
        }
        for name in self.below("logs").map_err(io)? {
            let log = self.read(&name)?.unwrap_or_default();
            let to = if name == "logs/refs/stash" {
                &mut names
            } else {
                &mut logs
            };
            for line in String::from_utf8_lossy(&log).lines() {
                let both = line
                    .split(' ')
                    .take(2)
                    .filter(|id| id.bytes().any(|one| one != b'0'));
                to.extend(both.map(str::to_owned));
            }
        }
        let theirs = fs::read_to_string(self.ours.join(STARTED_REFS)).map_err(io)?;
        let theirs = theirs
            .lines()
            .filter_map(|line| Some(line.split_once(' ')?.0));
        for id in theirs {
            names.remove(id);
            logs.remove(id);
        }
        if names.iter().chain(&logs).all(|id| Oid::is_valid(id)) {
            return Ok((names, logs));
        }
        Err(super::corrupt(
            "a ref or a log of an agent's folder cannot be read",
        ))
    }

    pub(crate) fn only_here(
        &self,
        ids: &BTreeSet<String>,
        by: Instant,
    ) -> Result<Vec<String>, GitError> {
        let ask: String = ids.iter().map(|id| format!("{id}\n")).collect();
        let said = self.git(&["cat-file", "--batch-check"], &[], super::fed(ask)?, by)?;
        let missing = said
            .lines()
            .filter_map(|line| line.strip_suffix(" missing"));
        Ok(missing.map(str::to_owned).collect())
    }

    fn text(&self, name: &str) -> Result<Option<String>, GitError> {
        let text = self.read(name)?.map(String::from_utf8).transpose();
        text.map_err(|_| super::corrupt("a ref of an agent's folder is not UTF-8"))
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        let there = |(at, last): (OwnedFd, &str)| {
            Ok(rustix::fs::statat(&at, last, AtFlags::SYMLINK_NOFOLLOW).map(drop)?)
        };
        let there = self.directory(name, false).and_then(there);
        !there.is_err_and(|error: io::Error| error.kind() == io::ErrorKind::NotFound)
    }

    pub(crate) fn write(
        &self,
        (name, part): (&str, &str),
        bytes: &[u8],
        dated: Option<SystemTime>,
        still: impl FnOnce() -> Result<bool, GitError>,
    ) -> Result<(), GitError> {
        let (at, last) = self.directory(name, true).map_err(io)?;
        let how = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let file = openat(&at, part, how, Mode::from_raw_mode(0o644));
        let mut file = File::from(file.map_err(|error| io(error.into()))?);
        let written = still().and_then(|still| {
            if !still {
                return Err(GitError::Io(format!("another Git has changed {name}")));
            }
            file.write_all(bytes).map_err(io)?;
            dated
                .map_or(Ok(()), |dated| file.set_modified(dated))
                .map_err(io)?;
            rustix::fs::renameat(&at, part, &at, last).map_err(|error| io(error.into()))
        });
        if written.is_err() {
            let _ = rustix::fs::unlinkat(&at, part, AtFlags::empty());
        }
        written
    }

    pub(crate) fn create(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let part = format!("{name}-langspan");
        self.remove(&part)?;
        let (at, last) = self.directory(name, false)?;
        let how = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let mode = Mode::from_raw_mode(0o600);
        File::from(openat(&at, &*part, how, mode)?).write_all(bytes)?;
        let made = rustix::fs::linkat(&at, &*part, &at, last, AtFlags::empty());
        self.remove(&part)?;
        Ok(made?)
    }

    pub(crate) fn remove(&self, name: &str) -> io::Result<()> {
        let (at, last) = self.directory(name, false)?;
        match rustix::fs::unlinkat(&at, last, AtFlags::empty()) {
            Err(rustix::io::Errno::NOENT) | Ok(()) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn head(&self) -> Result<String, GitError> {
        let text = |name: &str| self.text(name);
        let head = text("HEAD")?.unwrap_or_default();
        let mut found = head.trim_end().to_owned();
        if let Some(name) = head.trim_end().strip_prefix("ref: ") {
            found = match text(name)? {
                Some(loose) => loose.trim_end().to_owned(),
                None => {
                    let packed = text("packed-refs")?.unwrap_or_default();
                    let mut packed = packed.lines().filter_map(|line| line.split_once(' '));
                    let packed = packed.find(|(_, one)| *one == name);
                    packed.map_or(String::new(), |(id, _)| id.to_owned())
                }
            };
        }
        if Oid::is_valid(&found) {
            return Ok(found);
        }
        Err(super::corrupt(
            "an agent's folder does not say which commit it stands on",
        ))
    }

    pub(crate) fn commit(&self, name: &str, by: Instant) -> Result<Option<String>, GitError> {
        if name == "HEAD" {
            self.follow(by)?;
            return self.head().map(Some);
        }
        let ask = |name: &str| {
            let ask = [
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{name}^{{commit}}"),
            ];
            self.seeing(&ask, String::new(), by).ok()
        };
        let branch = || self.text(&format!("refs/heads/{name}")).ok()?;
        Ok(ask(name).or_else(|| ask(branch()?.trim_end())))
    }

    pub(crate) fn moves(&self, head: &str, tip: &str, why: &str) -> Result<(), GitError> {
        let still = || Ok(self.head()? == head);
        self.write(
            ("HEAD", "HEAD.lock"),
            format!("{tip}\n").as_bytes(),
            None,
            still,
        )?;
        let now = UnixMs::now().as_millis() / 1000;
        let line = format!("{head} {tip} LangSpan <langspan@localhost> {now} +0000\t{why}\n");
        let mut log = self
            .open(
                "logs/HEAD",
                OFlags::WRONLY | OFlags::APPEND | OFlags::CREATE,
            )
            .map_err(io)?;
        log.write_all(line.as_bytes()).map_err(io)
    }

    pub(crate) fn make(
        top: &Path,
        common: &Path,
        head: &str,
        deadline: Instant,
    ) -> Result<Self, GitError> {
        let no_place = || GitError::Invalid(format!("{} is no place for a folder", top.display()));
        let (top, ours) = (top.to_owned(), ours_of(top).ok_or_else(no_place)?);
        let git = common
            .join("worktrees")
            .join(format!("langspan-{}", id(&top)));
        let agents = Self { top, ours, git };
        agents.forget().map_err(io)?;
        fs::create_dir_all(&agents.ours).map_err(io)?;
        fs::create_dir_all(&agents.git).map_err(io)?;
        if common.join("reftable").is_dir() {
            fs::create_dir(agents.git.join("reftable")).map_err(io)?;
        }
        let files = agents.top.join(".git").into_os_string();
        for (name, text) in [
            ("commondir", OsStr::new("../..\n")),
            ("gitdir", &files),
            ("locked", OsStr::new("the folder of an agent of LangSpan\n")),
        ] {
            fs::write(agents.git.join(name), text.as_encoded_bytes()).map_err(io)?;
        }
        for name in ["info/sparse-checkout", "config.worktree"] {
            if common.join(name).exists() {
                fs::create_dir_all(agents.git.join("info")).map_err(io)?;
                fs::copy(common.join(name), agents.git.join(name)).map_err(io)?;
            }
        }
        agents.stands_on(head, deadline)?;
        let git = agents.git.as_os_str().as_encoded_bytes();
        fs::write(agents.ours.join(GIT), git).map_err(io)?;
        Ok(agents)
    }

    pub(crate) fn forget(&self) -> io::Result<()> {
        for one in [&self.ours, &self.git] {
            match fs::remove_dir_all(one) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    fn replace(&self, at: &Path, bytes: &[u8], dated: Option<SystemTime>) -> Result<(), GitError> {
        let part = self.part("part");
        let mut file = File::create(&part).map_err(io)?;
        file.write_all(bytes).map_err(io)?;
        dated
            .map_or(Ok(()), |dated| file.set_modified(dated))
            .map_err(io)?;
        fs::rename(part, at).map_err(io)
    }

    fn part(&self, name: &str) -> PathBuf {
        let number = NAMES.fetch_add(1, Relaxed);
        self.ours
            .join(format!("{name}.{}-{number}", std::process::id()))
    }

    pub(crate) fn stands_on(&self, head: &str, deadline: Instant) -> Result<(), GitError> {
        let at = self.git.join("HEAD");
        if self.git.join("reftable").is_dir() {
            self.replace(&at, b"ref: refs/heads/.invalid\n", None)?;
            let moves = ["update-ref", "--no-deref", "HEAD", head];
            self.git(&moves, &[], Stdio::null(), deadline)?;
        } else {
            self.replace(&at, format!("{head}\n").as_bytes(), None)?;
        }
        self.replace(&self.ours.join(SEEN), format!("{head}\n").as_bytes(), None)
    }

    fn locked(&self) -> Result<File, GitError> {
        let lock = File::create(self.ours.join("lock")).map_err(io)?;
        lock.lock().map_err(io)?;
        Ok(lock)
    }

    /// For a commit that the person's repository holds already.
    pub(crate) fn has_moved_to(&self, tip: &str, deadline: Instant) -> Result<(), GitError> {
        let _lock = self.locked()?;
        match self.head()? == tip {
            true => self.stands_on(tip, deadline),
            false => Ok(()),
        }
    }

    pub(crate) fn follow(&self, deadline: Instant) -> Result<(), GitError> {
        for name in BUSY {
            let (there, ours) = (self.has(name), self.ours.join(name));
            if there != ours.exists() {
                let _ = if there {
                    fs::write(ours, "")
                } else {
                    fs::remove_file(ours)
                };
            }
        }
        let is_seen = |head: &str| {
            fs::read_to_string(self.ours.join(SEEN)).is_ok_and(|seen| seen.trim_end() == head)
        };
        if is_seen(&self.head()?) && self.index()?.is_none() {
            return Ok(());
        }
        let _lock = self.locked()?;
        let head = self.head()?;
        if !is_seen(&head) {
            self.hand_over(&head, deadline)?;
            self.stands_on(&head, deadline)?;
        }
        let Some((mut theirs, dated)) = self.index()? else {
            return Ok(());
        };
        let mut index = Vec::new();
        theirs.read_to_end(&mut index).map_err(io)?;
        if !super::index_times::is_plain(&index, head.len() / 2) {
            return Err(GitError::Invalid(format!(
                "the index of {} holds a repository of its own, such as a submodule, or it is split. LangSpan runs no Git there. `git rm --cached PATH` takes that repository out; then commit again with `git commit --amend`",
                self.top.display()
            )));
        }
        self.replace(&self.ours.join(INDEX), &index, Some(dated))
    }

    fn index(&self) -> Result<Option<(File, SystemTime)>, GitError> {
        let ours = self.ours.join(INDEX);
        let theirs = match self.open("index", OFlags::RDONLY) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let _ = fs::remove_file(ours);
                return Ok(None);
            }
            theirs => theirs.map_err(io)?,
        };
        let told = theirs.metadata().map_err(io)?;
        let dated = told.modified().map_err(io)?;
        let same = |ours: fs::Metadata| {
            ours.len() == told.len() && ours.modified().is_ok_and(|ours| ours == dated)
        };
        Ok((!ours.metadata().is_ok_and(same)).then_some((theirs, dated)))
    }

    pub(crate) fn not_here(&self) -> GitError {
        GitError::Invalid(format!(
            "{} is an agent's own folder: run `git commit` there",
            self.top.display()
        ))
    }

    fn runs(
        &self,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &OsStr)],
        input: Stdio,
        limits: (Instant, usize),
        locks: Locks,
    ) -> Result<Ran, GitError> {
        self.follow(limits.0)?;
        let index = self.ours.join(INDEX);
        let own = [
            ("GIT_DIR", self.git.as_os_str()),
            ("GIT_WORK_TREE", self.top.as_os_str()),
            ("GIT_INDEX_FILE", index.as_os_str()),
        ];
        let args = [&RUN_NOTHING, args].concat();
        start(cwd, &args, &[&own, env].concat(), input, limits, locks)
    }

    /// Also for a folder that was put out of the way, where `of` finds none.
    pub(crate) fn looks(&self, args: &[&str], by: Instant) -> Result<Vec<u8>, GitError> {
        let limits = (by, LISTED);
        let (status, said, why) =
            self.runs(&self.top, args, &[], Stdio::null(), limits, Locks::None)?;
        if !status.success() {
            return Err(GitError::Failed(super::said(&why)));
        }
        Ok(said)
    }

    fn git(
        &self,
        args: &[&str],
        env: &[(&str, &OsStr)],
        input: Stdio,
        deadline: Instant,
    ) -> Result<String, GitError> {
        let env = [&[("GIT_DIR", self.git.as_os_str())], env].concat();
        let args = [&RUN_NOTHING, args].concat();
        let (status, said, why) = start(
            &self.git,
            &args,
            &env,
            input,
            (deadline, LISTED),
            Locks::None,
        )?;
        if !status.success() {
            return Err(GitError::Failed(super::said(&why)));
        }
        Ok(String::from_utf8_lossy(&said).trim_end().to_owned())
    }

    pub(crate) fn seeing(
        &self,
        args: &[&str],
        input: String,
        by: Instant,
    ) -> Result<String, GitError> {
        if !self.is_there() {
            return self.git(args, &[], super::fed(input)?, by);
        }
        let (at, _) = self.directory("objects/", false).map_err(io)?;
        drop(at);
        let objects = self.top.join(".git/objects");
        let env = [("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects.as_os_str())];
        self.git(args, &env, super::fed(input)?, by)
    }

    pub(crate) fn bring(&self, commits: &[&str], to: &str, by: Instant) -> Result<(), GitError> {
        let part = self.part("pack");
        let name = part
            .to_str()
            .ok_or_else(|| super::corrupt("the path is not UTF-8"))?;
        let mut asked: String = commits.iter().map(|one| format!("{one}\n")).collect();
        for known in [SEEN, STARTED] {
            if let Ok(known) = fs::read_to_string(self.ours.join(known)) {
                asked += &format!("^{}\n", known.trim_end());
            }
        }
        let packed = self.seeing(&["pack-objects", "--revs", "--quiet", name], asked, by)?;
        let file = |kind: &str| PathBuf::from(format!("{name}-{packed}.{kind}"));
        let pack = File::open(file("pack")).map_err(io);
        let brought = pack
            .and_then(|pack| self.git(&["unpack-objects", "--strict", "-q"], &[], pack.into(), by));
        for kind in ["pack", "idx", "rev"] {
            let _ = fs::remove_file(file(kind));
        }
        brought?;
        let refs = commits
            .iter()
            .map(|one| format!("update {to}/{one} {one}\n"));
        self.git(
            &["update-ref", "--stdin"],
            &[],
            super::fed(refs.collect())?,
            by,
        )?;
        Ok(())
    }

    pub(crate) fn hand_over(&self, commit: &str, by: Instant) -> Result<(), GitError> {
        let to = format!("{}/made", self.held());
        let ask = [
            "rev-parse",
            "--quiet",
            "--verify",
            &format!("{to}/{commit}"),
        ];
        if self.git(&ask, &[], Stdio::null(), by).is_ok() {
            return Ok(());
        }
        self.bring(&[commit], &to, by)
    }

    pub(crate) fn held(&self) -> String {
        format!("refs/langspan/folder/{}", id(&self.top))
    }
}

fn id(top: &Path) -> String {
    let path = top.as_os_str().as_encoded_bytes();
    let mut id = crate::ids::sha256::hex(&crate::ids::sha256::digest(path));
    id.truncate(16);
    id
}

pub(crate) const STARTED: &str = "started";
pub(crate) const STARTED_REFS: &str = "started-refs";

pub(crate) fn guarded(cwd: &Path) -> Result<Option<Agents>, GitError> {
    match AS_THE_AGENT.load(Relaxed) {
        true => Ok(None),
        false => of(cwd),
    }
}

pub(super) fn run(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    input: Stdio,
    limits: (Instant, usize),
    locks: Locks,
) -> Result<Ran, GitError> {
    let Some(agents) = guarded(cwd)? else {
        return start(cwd, args, env, input, limits, locks);
    };
    let settings = args
        .chunks(2)
        .take_while(|two| two.first() == Some(&"-c"))
        .count()
        * 2;
    if args.get(settings) == Some(&"update-ref") {
        return Err(agents.not_here());
    }
    agents.runs(cwd, args, env, input, limits, locks)
}
