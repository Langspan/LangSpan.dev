//! The one writer of `refs/langspan/line`: main plus every finished piece that
//! waits to go there. A piece is the change that one commit makes to its
//! parent, merged as whole trees with that parent as the base, so nothing else
//! from an agent's branch comes along. Whoever waits while the writer is busy
//! shares its next write: each piece stays a commit of its own, the line moves
//! once, and only then does anybody hear that the work is done.
//!
//! A bad piece leaves by making the line again without it. What is not on the
//! line and waits for its author is under `refs/langspan/out`, moved in the
//! same step as the line. No branch, index, working file or remote is touched.
//!
//! Git writes into a temporary folder of its own kind. What is whole moves into
//! the repository's store, so what a killed writer leaves is never in there.
//! Git's own tidying waits meanwhile, but only on this computer: that of
//! another one with the same folder is not seen.

use super::{Locks, MERGE_SETTINGS, identity, run_fed, said};
use crate::process::{bounded, group::RecordedGroup};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::{self, File},
    io::{self, BufRead, Read, Seek, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};

const LINE: &str = "refs/langspan/line";
const OUT: &str = "refs/langspan/out";
/// Exists only inside one `fast-import`.
const IMPORT: &str = "refs/langspan/import";
/// The last line of each commit on the line, before the ID of the commit that
/// its author made.
const ID: &str = "LangSpan-Piece: ";
const OUTPUT_LIMIT: usize = 256 << 20;
const GIT_LIMIT: Duration = Duration::from_secs(120);
const BUSY_LIMIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);
/// On a Mac Git's `fsync` empties the whole drive's memory, which once is
/// enough: `update-ref` does it when all objects are out of ours, before it
/// moves a ref.
const FLUSH: &str = match cfg!(target_os = "macos") {
    true => "core.fsyncMethod=writeout-only",
    false => "core.fsyncMethod=fsync",
};

/// Finished work: what `commit` changes.
#[derive(Debug, Clone)]
pub struct Piece {
    /// Its full ID is the piece's name.
    pub commit: String,
    /// What it changes, if not its parent: after `git commit --amend` that is
    /// the commit of the line that the author's folder stood on.
    pub base: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// On the line as this commit.
    Landed(String),
    /// It was on the line already, as this commit.
    Already(String),
    /// It does not fit in these files, and is kept for its author.
    Clash(Vec<String>),
    /// It is not on the line, and this is what is wrong with it.
    Refused(String),
    /// Nobody can write at the moment. The same call may work later.
    NotNow(String),
}

struct Waiting {
    piece: Piece,
    tell: mpsc::Sender<Answer>,
}

/// One commit to put on the line.
struct Change {
    id: String,
    base: String,
    commit: String,
    /// Its author, committer and encoding, as Git keeps them.
    who: Vec<u8>,
    message: Vec<u8>,
}

/// A change's new commit, or the files where it does not fit.
type Put = Result<String, Vec<String>>;

pub struct LineWriter {
    /// The repository's common Git directory.
    git: PathBuf,
    /// The ref of the branch that the line is on top of.
    main: String,
    /// What is in our locks of Git's: the folder of this writer.
    mark: String,
    /// Where Git writes new objects. It prunes such a folder if we never do.
    objects: PathBuf,
    waiting: Mutex<Vec<Waiting>>,
    /// Whose turn it is to write. The file stays locked while the writer lives
    /// or a Git process of its, which has it as its input or for its errors.
    turn: Mutex<File>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LineWriter {
    /// The writer for the repository at `root`, whose line is on top of the ref
    /// `main`. `state` is a folder of its own, always the same. Waits a moment
    /// for what is left of a killed writer, and clears it away.
    pub fn open(root: &Path, main: &str, state: &Path) -> Result<Self, crate::Error> {
        let git = identity(root, Instant::now() + GIT_LIMIT)?.common_dir;
        fs::create_dir_all(state)?;
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        let turn = options.open(state.join("turn"))?;
        let free = || Ok(turn.try_lock().is_ok().then_some(()));
        bounded::poll_until(Instant::now() + BUSY_LIMIT, POLL, free)?
            .ok_or("another process writes the line of this repository")?;
        let own = format!("tmp_objdir-langspan-{}", fs::metadata(state)?.ino());
        let writer = Self {
            objects: git.join("objects").join(own),
            git,
            main: main.to_owned(),
            mark: fs::canonicalize(state)?.display().to_string(),
            waiting: Mutex::default(),
            turn: Mutex::new(turn),
        };
        let ours = |lock: &PathBuf| {
            fs::read_to_string(lock).is_ok_and(|text| text.lines().nth(1) == Some(&*writer.mark))
        };
        let upkeep = ["objects/maintenance.lock", "gc.pid.lock", "gc.pid"];
        let upkeep = upkeep.map(|name| writer.git.join(name));
        let refs = fs::read_dir(writer.git.join(OUT)).into_iter().flatten();
        let refs = refs.filter_map(|entry| Some(entry.ok()?.path()));
        let refs = refs.filter(|path| path.extension() == Some(OsStr::new("lock")));
        let refs = refs.chain([writer.git.join(format!("{LINE}.lock"))]);
        for left in upkeep.into_iter().filter(ours).chain(refs) {
            if left.exists() {
                fs::remove_file(left)?;
            }
        }
        writer.tidy();
        Ok(writer)
    }

    /// How many pieces nobody has begun to write.
    pub fn waiting(&self) -> usize {
        lock(&self.waiting).len()
    }

    /// Puts `piece` on the line, with all others that wait when it is its turn.
    pub fn finish(&self, piece: Piece) -> Answer {
        let (tell, told) = mpsc::channel();
        lock(&self.waiting).push(Waiting { piece, tell });
        loop {
            let mut turn = lock(&self.turn);
            match told.try_recv() {
                Ok(answer) => return answer,
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => return Answer::NotNow("the writer of the line stopped".into()),
            }
            let mut ids = BTreeSet::new();
            let mut waiting = lock(&self.waiting);
            let all = std::mem::take(&mut *waiting).into_iter();
            let (group, twins) = all.partition(|one| ids.insert(one.piece.commit.clone()));
            *waiting = twins;
            drop(waiting);
            match self.pause_upkeep() {
                Ok(_held) => self.write(&mut turn, &group),
                Err(why) => tell_all(&group, &Answer::NotNow(why.to_string())),
            }
        }
    }

    /// Makes the line again from main and its pieces, without those in `bad`:
    /// also what to do when main has moved. Returns each other piece that no
    /// longer fits, with the files. If the caller dies before it hears that,
    /// all of them are still under `refs/langspan/out`.
    pub fn remake(&self, bad: &[String]) -> Result<Vec<(String, Vec<String>)>, crate::Error> {
        let mut turn = lock(&self.turn);
        let _held = self.pause_upkeep()?;
        let done = self.make_again(&mut turn, bad);
        self.tidy();
        done
    }

    fn make_again(
        &self,
        turn: &mut File,
        bad: &[String],
    ) -> Result<Vec<(String, Vec<String>)>, crate::Error> {
        let mut git = Git::new(self, turn)?;
        let ends = git.commits(&[LINE.into(), self.main.clone()])?;
        let [Some((old, _)), Some((main, _))] = &*ends else {
            return Err(format!("there is no {LINE} or no {}", self.main).into());
        };
        let since = [
            "rev-list",
            "--reverse",
            "--first-parent",
            old,
            "--not",
            main,
        ];
        let line = git.lines(&since, "")?;
        let (mut start, mut moves) = (main.clone(), String::new());
        let mut again = Vec::new();
        for (commit, text) in git.commits(&line)?.into_iter().flatten() {
            let change = Change::read(commit, &text, None)?;
            if bad.contains(&change.id) {
                moves += &format!("update {OUT}/{} {}\n", change.id, change.commit);
            } else if again.is_empty() && change.base == start {
                start = change.commit;
            } else {
                again.push(change);
            }
        }
        let put = git.put(Some(old), start, &again, moves)?;
        let back = again.into_iter().zip(put);
        Ok(back
            .filter_map(|(change, put)| Some((change.id, put.err()?)))
            .collect())
    }

    /// Answers everybody in `group`. One that fails is halved, unless nobody
    /// can write, so that a bad piece stops no other.
    fn write(&self, turn: &mut File, group: &[Waiting]) {
        let made = self.land(turn, group);
        self.tidy();
        match made {
            Ok(mut answers) => {
                for Waiting { piece, tell } in group {
                    let _ = answers
                        .remove(&piece.commit)
                        .map(|answer| tell.send(answer));
                }
            }
            Err(why) if why.to_string().contains("No space left") => {
                tell_all(group, &Answer::NotNow(why.to_string()));
            }
            Err(why) if group.len() < 2 => tell_all(group, &Answer::Refused(why.to_string())),
            Err(_) => {
                let (first, later) = group.split_at(group.len() / 2);
                self.write(turn, first);
                self.write(turn, later);
            }
        }
    }

    fn land(
        &self,
        turn: &mut File,
        group: &[Waiting],
    ) -> Result<BTreeMap<String, Answer>, crate::Error> {
        let mut answers = BTreeMap::new();
        let mut git = Git::new(self, turn)?;
        let is_id = |id: &String| {
            matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
        };
        let (asked, odd): (Vec<_>, Vec<_>) = group
            .iter()
            .map(|waiting| &waiting.piece)
            .partition(|piece| is_id(&piece.commit) && piece.base.iter().all(is_id));
        for piece in odd {
            let why = "a piece is named by the full ID of a commit";
            answers.insert(piece.commit.clone(), Answer::Refused(why.into()));
        }
        let mut names = vec![LINE.to_owned(), self.main.clone()];
        names.extend(asked.iter().map(|piece| piece.commit.clone()));
        let mut found = git.commits(&names)?.into_iter();
        let (line, main) = (found.next().flatten(), found.next().flatten());
        let mut new = Vec::new();
        for (piece, found) in asked.into_iter().zip(found) {
            let base = piece.base.as_deref();
            let read = found.ok_or_else(|| format!("there is no commit {}", piece.commit).into());
            match read.and_then(|(commit, text)| Change::new(commit, &text, base)) {
                Ok(change) => new.push(change),
                Err(why) => {
                    answers.insert(piece.commit.clone(), Answer::Refused(why.to_string()));
                }
            }
        }
        let old = line.map(|(line, _)| line);
        if let (Some(line), false) = (&old, new.is_empty()) {
            for (id, commit) in git.on_the_line(line, &new)? {
                new.retain(|change| change.id != id);
                answers.insert(id, Answer::Already(commit));
            }
        }
        if new.is_empty() {
            return Ok(answers);
        }
        let main = main.map(|(main, _)| main);
        let start = old.clone().or(main).ok_or("there is no main branch")?;
        let put = git.put(old.as_deref(), start, &new, String::new())?;
        for (change, put) in new.into_iter().zip(put) {
            let answer = put.map_or_else(Answer::Clash, Answer::Landed);
            answers.insert(change.id, answer);
        }
        Ok(answers)
    }

    /// Moves what Git wrote into the repository's store. A pack counts once its
    /// index is there, so that goes last.
    fn keep(&self) -> io::Result<()> {
        let store = self.git.join("objects");
        for folder in fs::read_dir(&self.objects)? {
            let folder = folder?;
            if !folder.file_type()?.is_dir() {
                continue;
            }
            let to = store.join(folder.file_name());
            fs::create_dir_all(&to)?;
            let files = fs::read_dir(folder.path())?;
            let mut files = files.collect::<io::Result<Vec<_>>>()?;
            files.sort_by_key(|file| file.path().extension() == Some(OsStr::new("idx")));
            for file in files {
                let to = to.join(file.file_name());
                if !to.exists() {
                    fs::rename(file.path(), to)?;
                }
            }
        }
        fs::remove_dir_all(&self.objects)
    }

    /// Everything that `objects` names is on the disk, also what the author's
    /// Git wrote: that flushes no single object unless it is told.
    fn flush(&self, objects: &[String]) -> io::Result<()> {
        let store = self.git.join("objects");
        let mut folders = BTreeSet::from([store.join("pack"), store.clone()]);
        for id in objects {
            let folder = store.join(id.get(..2).unwrap_or_default());
            if let Ok(file) = File::open(folder.join(id.get(2..).unwrap_or_default())) {
                rustix::fs::fsync(file)?;
                folders.insert(folder);
            }
        }
        for folder in folders {
            rustix::fs::fsync(File::open(folder)?)?;
        }
        Ok(())
    }

    /// Clears away what an attempt has left: objects, and Git's reports of our
    /// own failed imports.
    fn tidy(&self) {
        let _ = fs::remove_dir_all(&self.objects);
        for entry in fs::read_dir(&self.git).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b"fast_import_crash_")
                && fs::read_to_string(entry.path()).is_ok_and(|text| text.contains(IMPORT))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Keeps Git from deleting objects until the result is dropped. `git gc`
    /// asks for the process in `gc.pid`; since 2.54 `git maintenance` deletes
    /// without that, but not beside its own lock.
    fn pause_upkeep(&self) -> Result<Held, crate::Error> {
        let [maintenance, draft, gc] =
            ["objects/maintenance.lock", "gc.pid.lock", "gc.pid"].map(|name| self.git.join(name));
        let runs = || {
            let text = fs::read_to_string(&gc).unwrap_or_default();
            let process = text.split_whitespace().next();
            let process = process.and_then(|pid| pid.parse().ok());
            process
                .and_then(RecordedGroup::from_pid)
                .is_some_and(RecordedGroup::has_leader)
        };
        let mark = self.objects.join("mark");
        let take = || {
            let mut held = Held(Vec::new());
            for lock in [&maintenance, &draft] {
                match fs::hard_link(&mark, lock) {
                    Ok(()) => held.0.push(lock.clone()),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(None),
                    Err(error) => return Err(error),
                }
            }
            if runs() {
                return Ok(None);
            }
            fs::rename(&draft, &gc)?;
            held.0.push(gc.clone());
            Ok(Some(held))
        };
        fs::create_dir_all(&self.objects)?;
        fs::write(
            &mark,
            format!("{} langspan\n{}\n", std::process::id(), self.mark),
        )?;
        let held = bounded::poll_until(Instant::now() + BUSY_LIMIT, POLL, take)?;
        held.ok_or_else(|| "Git is busy tidying up this repository".into())
    }
}

fn tell_all(group: &[Waiting], answer: &Answer) {
    for Waiting { tell, .. } in group {
        let _ = tell.send(answer.clone());
    }
}

/// Locks of Git's, removed when dropped.
struct Held(Vec<PathBuf>);

impl Drop for Held {
    fn drop(&mut self) {
        for lock in &self.0 {
            let _ = fs::remove_file(lock);
        }
    }
}

/// The piece that a commit of the line is, from its message.
fn piece_id(message: &[u8]) -> Option<String> {
    let last = message
        .trim_ascii_end()
        .rsplit(|byte| *byte == b'\n')
        .next()?;
    let id = last.strip_prefix(ID.as_bytes())?;
    Some(String::from_utf8_lossy(id).into_owned())
}

impl Change {
    /// An author's `commit`, whose own ID names the piece. An ID in its message
    /// comes from a commit of the line that was amended.
    fn new(commit: String, text: &[u8], base: Option<&str>) -> Result<Self, crate::Error> {
        let id = commit.clone();
        Ok(Self {
            id,
            ..Self::read(commit, text, base)?
        })
    }

    /// A commit of the line, whose message names the piece.
    fn read(commit: String, text: &[u8], base: Option<&str>) -> Result<Self, crate::Error> {
        let end = text.windows(2).position(|two| two == b"\n\n");
        let (head, message) = text.split_at(end.unwrap_or(text.len()));
        let (mut parents, mut who) = (Vec::new(), Vec::new());
        for line in head.split(|byte| *byte == b'\n') {
            if let Some(parent) = line.strip_prefix(b"parent ") {
                parents.push(String::from_utf8_lossy(parent).into_owned());
            } else if line.starts_with(b"gpgsig") {
                return Err("not possible here: this repository signs its commits".into());
            } else if [&b"author "[..], b"committer ", b"encoding "]
                .iter()
                .any(|name| line.starts_with(name))
            {
                who.extend_from_slice(line);
                who.push(b'\n');
            }
        }
        let parent = match (base, &*parents) {
            (Some(base), _) => base.to_owned(),
            (None, [parent]) => parent.clone(),
            _ => return Err("a piece is a commit with one parent, not a merge".into()),
        };
        let mut message = message.trim_ascii();
        let id = piece_id(message).unwrap_or_else(|| commit.clone());
        while piece_id(message).is_some() {
            let before = message.iter().rposition(|byte| *byte == b'\n');
            message = message.split_at(before.unwrap_or(0)).0.trim_ascii_end();
        }
        Ok(Self {
            id,
            base: parent,
            commit,
            who,
            message: message.to_vec(),
        })
    }

    /// Its commit on `from` for `fast-import`, with the whole `tree`.
    fn import(&self, stream: &mut Vec<u8>, from: &str, tree: &str) -> io::Result<()> {
        let last = self.message.rsplit(|byte| *byte == b'\n').next();
        let last = String::from_utf8_lossy(last.unwrap_or_default());
        let several = self.message.windows(2).any(|two| two == b"\n\n");
        let name = last.split_once(": ").map(|(name, _)| name);
        let trailers = several && name.is_some_and(|name| !name.contains(' '));
        let gap = if trailers { "\n" } else { "\n\n" };
        let id = format!("{gap}{ID}{}\n", self.id);
        write!(stream, "commit {IMPORT}\nmark :1\n")?;
        stream.extend_from_slice(&self.who);
        writeln!(stream, "data {}", self.message.len() + id.len())?;
        stream.extend_from_slice(&self.message);
        write!(
            stream,
            "{id}from {from}\nM 040000 {tree} \"\"\n\nget-mark :1\n"
        )
    }
}

/// Runs Git for one group. New objects go into the writer's own folder for as
/// long as that is there.
struct Git<'a> {
    settings: Vec<String>,
    writer: &'a LineWriter,
    turn: &'a mut File,
}

impl<'a> Git<'a> {
    /// None of the person's hooks run: those in the configuration do whatever
    /// `core.hooksPath` says, so each is switched off by name.
    fn new(writer: &'a LineWriter, turn: &'a mut File) -> Result<Self, crate::Error> {
        fs::create_dir_all(&writer.objects)?;
        let settings = [
            "core.ignorecase=false",
            "core.hooksPath=/dev/null",
            "core.fsync=all",
            FLUSH,
            "fastimport.unpackLimit=1",
        ];
        let settings = settings.iter().flat_map(|setting| ["-c", *setting]);
        let settings = settings.chain(MERGE_SETTINGS).map(str::to_owned).collect();
        let mut git = Self {
            settings,
            writer,
            turn,
        };
        let hooks = [
            "config",
            "-z",
            "--name-only",
            "--get-regexp",
            r"^hook\..*\.event$",
        ];
        let (_, hooks, _) = git.run(&hooks, "")?;
        for hook in String::from_utf8_lossy(&hooks).split('\0') {
            if let Some(hook) = hook.strip_suffix(".event") {
                let off = format!("{hook}.enabled=false");
                git.settings.extend(["-c".into(), off]);
            }
        }
        Ok(git)
    }

    fn environment(&self) -> [(&'static str, std::ffi::OsString); 3] {
        let store = self.writer.git.join("objects");
        let ours = Some(&self.writer.objects).filter(|ours| ours.exists());
        [
            ("LC_ALL", "C".into()),
            ("GIT_OBJECT_DIRECTORY", ours.unwrap_or(&store).into()),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES", store.into()),
        ]
    }

    fn run(&mut self, args: &[&str], input: impl AsRef<[u8]>) -> Result<super::Ran, crate::Error> {
        self.turn.set_len(0)?;
        self.turn.rewind()?;
        self.turn.write_all(input.as_ref())?;
        self.turn.rewind()?;
        let settings = self.settings.iter().map(String::as_str);
        let args: Vec<&str> = settings.chain(args.iter().copied()).collect();
        let env = self.environment();
        let env = env
            .each_ref()
            .map(|(name, value)| (*name, value.as_os_str()));
        let limits = (Instant::now() + GIT_LIMIT, OUTPUT_LIMIT);
        let input = self.turn.try_clone()?.into();
        Ok(run_fed(
            &self.writer.git,
            &args,
            &env,
            input,
            limits,
            Locks::None,
        )?)
    }

    fn output(&mut self, args: &[&str], input: impl AsRef<[u8]>) -> Result<Vec<u8>, crate::Error> {
        let (status, output, errors) = self.run(args, input)?;
        if status.success() {
            return Ok(output);
        }
        let what = args.first().copied().unwrap_or_default();
        Err(format!("git {what} failed: {}", said(&errors)).into())
    }

    fn lines(
        &mut self,
        args: &[&str],
        input: impl AsRef<[u8]>,
    ) -> Result<Vec<String>, crate::Error> {
        let output = self.output(args, input)?;
        let output = String::from_utf8_lossy(&output);
        Ok(output.lines().map(str::to_owned).collect())
    }

    /// The ID and text of each commit in `names`, if there is one.
    fn commits(
        &mut self,
        names: &[String],
    ) -> Result<Vec<Option<(String, Vec<u8>)>>, crate::Error> {
        let output = self.output(&["cat-file", "--batch"], names.join("\n") + "\n")?;
        let mut rest = &*output;
        let mut found = Vec::new();
        for _ in names {
            let mut head = String::new();
            rest.read_line(&mut head)?;
            let words: Vec<_> = head.split_whitespace().collect();
            let [id, kind, size] = *words else {
                found.push(None);
                continue;
            };
            let (text, next) = rest
                .split_at_checked(size.parse()?)
                .ok_or("half an answer")?;
            rest = next.strip_prefix(b"\n").unwrap_or(next);
            found.push((kind == "commit").then(|| (id.to_owned(), text.to_vec())));
        }
        Ok(found)
    }

    /// Those of `new` that are on `line` since any of them was begun, each with
    /// its commit there.
    fn on_the_line(
        &mut self,
        line: &str,
        new: &[Change],
    ) -> Result<Vec<(String, String)>, crate::Error> {
        let bases = new.iter().map(|change| &*change.base);
        let bases: BTreeSet<&str> = bases.chain([line]).collect();
        let ask = ["merge-base", "--octopus"].into_iter().chain(bases);
        let (_, since, _) = self.run(&ask.collect::<Vec<_>>(), "")?;
        let since = String::from_utf8_lossy(&since).trim().to_owned();
        let mut log = vec!["log", "-z", "--format=%H%n%B", line];
        if !since.is_empty() {
            log.extend(["--not", &since]);
        }
        let log = self.output(&log, "")?;
        let ids: BTreeSet<&str> = new.iter().map(|change| &*change.id).collect();
        let found = log.split(|byte| *byte == 0).filter_map(|one| {
            let end = one.iter().position(|byte| *byte == b'\n')?;
            let (commit, message) = one.split_at(end);
            let commit = String::from_utf8_lossy(commit).into_owned();
            let id = piece_id(message).unwrap_or_else(|| commit.clone());
            ids.contains(&*id).then_some((id, commit))
        });
        Ok(found.collect())
    }

    /// Puts `changes` on `start`, one on the other, and moves the line there
    /// from `old`, with the `moves` of other refs: all of it, or nothing. An ID
    /// of zeros, as long as this repository's are, stands for no ref.
    fn put(
        &mut self,
        old: Option<&str>,
        start: String,
        changes: &[Change],
        mut moves: String,
    ) -> Result<Vec<Put>, crate::Error> {
        self.settings.push(format!("--attr-source={start}"));
        let trees = self.merge(&start, changes)?;
        let (mut stream, mut from) = (Vec::new(), &*start);
        for (change, tree) in changes.iter().zip(&trees) {
            if let Ok(tree) = tree {
                change.import(&mut stream, from, tree)?;
                from = ":1";
            }
        }
        let none = "0".repeat(start.len());
        write!(stream, "reset {IMPORT}\nfrom {none}\n\ndone\n")?;
        let made = self.lines(&["fast-import", "--quiet", "--done", "--force"], stream)?;
        self.writer.keep()?;
        let tip = made.last().unwrap_or(&start).clone();
        let mut made = made.into_iter();
        let mut put = Vec::new();
        for (change, tree) in changes.iter().zip(trees) {
            let commit = tree.map(|_| made.next().unwrap_or_default());
            moves += &match &commit {
                Ok(_) => format!("delete {OUT}/{}\n", change.id),
                Err(_) => format!("update {OUT}/{} {}\n", change.id, change.commit),
            };
            put.push(commit);
        }
        let all = [
            "rev-list",
            "--objects",
            "--no-object-names",
            &tip,
            "--not",
            &start,
        ];
        let all = self.lines(&all, "")?;
        self.writer.flush(&all)?;
        let old = old.unwrap_or(&none);
        let moves = format!("start\nupdate {LINE} {tip} {old}\n{moves}commit\n");
        let update = ["-c", "core.fsyncMethod=fsync", "update-ref", "--stdin"];
        self.output(&update, moves)?;
        for folder in [Path::new(LINE).parent(), Some(Path::new(OUT))] {
            if let Ok(refs) = File::open(self.writer.git.join(folder.unwrap_or(Path::new("")))) {
                refs.sync_all()?;
            }
        }
        Ok(put)
    }

    /// Whole trees merged one after the other: what the line is with each
    /// change, or the files where that does not fit.
    fn merge(&mut self, start: &str, changes: &[Change]) -> Result<Vec<Put>, crate::Error> {
        self.turn.set_len(0)?;
        self.turn.rewind()?;
        let errors = self.turn.try_clone()?;
        let settings = self.settings.iter().map(String::as_str);
        let merge = ["merge-tree", "--stdin", "--name-only", "--no-messages"];
        let configure = |command: &mut std::process::Command| {
            command
                .current_dir(&self.writer.git)
                .stderr(errors)
                .args(settings.chain(merge));
            command
                .envs(self.environment())
                .env("GIT_NO_LAZY_FETCH", "1");
        };
        let changes = changes.iter();
        let changes = changes.map(|change| (change.base.clone(), change.commit.clone()));
        let (changes, mut ours): (Vec<_>, _) = (changes.collect(), start.to_owned());
        let deadline = Instant::now() + GIT_LIMIT;
        let merged = bounded::exchange(
            Path::new("git"),
            configure,
            deadline,
            move |mut ask, answer| {
                let mut answer = io::BufReader::new(answer);
                let mut field = || -> io::Result<String> {
                    let mut bytes = Vec::new();
                    answer.read_until(0, &mut bytes)?;
                    match bytes.pop() {
                        Some(0) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
                        _ => Err(io::Error::other("git merge-tree stopped in the middle")),
                    }
                };
                let mut merged = Vec::new();
                for (base, theirs) in changes {
                    writeln!(ask, "{base} -- {ours} {theirs}")?;
                    let (fits, tree) = (field()? == "1", field()?);
                    let mut files = BTreeSet::new();
                    loop {
                        let file = field()?;
                        if file.is_empty() {
                            break;
                        }
                        let side = [&ours, &theirs].map(|side| format!("~{side}"));
                        let moved = side.iter().find_map(|side| file.strip_suffix(side));
                        files.insert(moved.unwrap_or(&file).to_owned());
                    }
                    if fits {
                        ours.clone_from(&tree);
                        merged.push(Ok(tree));
                    } else {
                        merged.push(Err(files.into_iter().collect()));
                    }
                }
                Ok(merged)
            },
        );
        merged.map_err(|error| {
            let mut errors = Vec::new();
            let _ = self.turn.rewind();
            let _ = self.turn.read_to_end(&mut errors);
            format!("{error}: {}", said(&errors)).into()
        })
    }
}
