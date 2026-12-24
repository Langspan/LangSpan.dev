//! The one writer of `refs/langspan/line`, the newest state of everybody's
//! finished pieces. Whoever waits while it is busy shares its next write: each
//! piece stays a commit of its own, the line moves once, and only then does
//! anybody hear that the work is done. It touches no branch, index, working
//! file or remote.
//!
//! Git writes into a folder of our own. What is whole moves into the
//! repository's store, so what a killed writer leaves is never in there. Git's
//! own tidying waits while the line is written, but only on this computer: that
//! of another one with the same folder is not seen.

use super::{Locks, MERGE_SETTINGS, identity, run_fed, said};
use crate::process::{bounded, group::RecordedGroup};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::{self, File},
    io::{self, BufRead, Seek, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};

const LINE: &str = "refs/langspan/line";
const CLASH: &str = "refs/langspan/clash";
/// Exists only inside one `fast-import`.
const IMPORT: &str = "refs/langspan/import";
/// The last line of each commit on the line, before the piece's ID.
const ID: &str = "LangSpan-Piece: ";
/// Our folder, and our mark in the locks of Git's that we hold.
const MARK: &str = "langspan-line-writer";
const PIECE_BYTES: usize = 10 << 20;
const SIGNED: &str = "not possible here: this repository signs its commits";
const OUTPUT_LIMIT: usize = 64 << 20;
const GIT_LIMIT: Duration = Duration::from_secs(120);
const BUSY_LIMIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);
/// On a Mac Git's `fsync` empties the whole drive's memory, which once is
/// enough: `update-ref` does it when all objects are out of ours, before it
/// moves a ref.
const FLUSH: &str = match cfg!(target_os = "macos") {
    true => "core.fsyncMethod=writeout-only",
    false => "core.fsyncMethod=fsync",
};

/// Finished work: `files` as they are now, without a blob if deleted, on top
/// of the commit `base`.
#[derive(Debug, Clone)]
pub struct Piece {
    /// The same whenever one call is repeated: letters, digits, `-` and `_`.
    pub id: String,
    pub base: String,
    /// `NAME <EMAIL>`, as is the committer.
    pub author: String,
    pub committer: String,
    /// Seconds since 1970 and the zone: `1700000000 +0100`.
    pub date: String,
    pub message: String,
    pub files: Vec<(String, Option<Blob>)>,
}

/// A file as `git hash-object -w --path` has stored it.
#[derive(Debug, Clone)]
pub struct Blob {
    /// `100644`, `100755`, `120000` or `160000`.
    pub mode: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// On the line as this commit.
    Landed(String),
    /// An earlier call had landed it as this commit.
    Already(String),
    /// It does not fit in `files`, and is kept under the ref `kept`.
    Clash { files: Vec<String>, kept: String },
    /// It can never land as it is.
    Refused(String),
    /// Git has removed one of its blobs: store its files again.
    WriteAgain(String),
    /// Nothing happened, and the same call may work later.
    NotNow(String),
}

struct Waiting {
    piece: Piece,
    tell: mpsc::Sender<Answer>,
}

/// Why nothing was written, and whether that is the piece's own fault if there
/// is only one.
struct Trouble {
    why: String,
    own: bool,
}

impl<E: ToString> From<E> for Trouble {
    fn from(error: E) -> Self {
        let (why, own) = (error.to_string(), false);
        Self { why, own }
    }
}

pub struct LineWriter {
    /// The repository's common Git directory.
    git: PathBuf,
    waiting: Mutex<Vec<Waiting>>,
    /// Whose turn it is to write. The file stays locked while the writer lives
    /// or a Git process that has it as its input.
    turn: Mutex<File>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LineWriter {
    /// Waits a moment for what is left of a killed writer, and clears it away.
    pub fn open(root: &Path) -> Result<Self, crate::Error> {
        let git = identity(root, Instant::now() + GIT_LIMIT)?.common_dir;
        fs::create_dir_all(git.join(MARK))?;
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        let turn = options.open(git.join(MARK).join("lock"))?;
        let free = || Ok(turn.try_lock().is_ok().then_some(()));
        bounded::poll_until(Instant::now() + BUSY_LIMIT, POLL, free)?
            .ok_or("another process writes the line of this repository")?;
        let upkeep = ["objects/maintenance.lock", "gc.pid.lock", "gc.pid"];
        let upkeep = upkeep.map(|name| git.join(name)).into_iter();
        let clashes = fs::read_dir(git.join(CLASH)).into_iter().flatten();
        let clashes = clashes.filter_map(|entry| Some(entry.ok()?.path()));
        let left = clashes.filter(|path| path.extension() == Some(OsStr::new("lock")));
        let left = left.chain([git.join(format!("{LINE}.lock"))]);
        for lock in upkeep.filter(|lock| is_ours(lock)).chain(left) {
            if lock.exists() {
                fs::remove_file(lock)?;
            }
        }
        let (waiting, turn) = (Mutex::default(), Mutex::new(turn));
        Ok(Self { git, waiting, turn })
    }

    /// How many pieces nobody has begun to write.
    pub fn waiting(&self) -> usize {
        lock(&self.waiting).len()
    }

    /// Puts `piece` on the line, with all others that wait when it is its turn.
    pub fn finish(&self, piece: Piece) -> Answer {
        if let Err(why) = check(&piece) {
            return Answer::Refused(why);
        }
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
            let (group, twins) = all.partition(|one| ids.insert(one.piece.id.clone()));
            *waiting = twins;
            drop(waiting);
            self.write(&mut turn, group);
        }
    }

    /// Answers everybody in `group`. One that fails is halved, unless nobody
    /// can write, so that a bad piece stops no other.
    fn write(&self, turn: &mut File, group: Vec<Waiting>) {
        let pause = self.pause_upkeep();
        let mut parts = vec![group];
        while let Some(mut part) = parts.pop() {
            let made = match &pause {
                Ok(_) => self.land(turn, &part),
                Err(why) => Err(why.into()),
            };
            let _ = fs::remove_dir_all(self.objects());
            let trouble = match made {
                Ok(mut answers) => {
                    for Waiting { piece, tell } in part {
                        let _ = answers.remove(&piece.id).map(|answer| tell.send(answer));
                    }
                    continue;
                }
                Err(trouble) => trouble,
            };
            self.forget_crashes();
            let nobody = pause.is_err() || trouble.why.contains("No space left");
            if nobody {
                part.extend(parts.drain(..).flatten());
            } else if part.len() > 1 {
                let later = part.split_off(part.len() / 2);
                parts.extend([later, part]);
                continue;
            }
            let gone = ["lob not found", "missing blob"];
            let answer = match trouble.why {
                why if nobody => Answer::NotNow(why),
                why if gone.iter().any(|gone| why.contains(gone)) => Answer::WriteAgain(why),
                why if trouble.own => Answer::Refused(why),
                why => Answer::NotNow(why),
            };
            for Waiting { tell, .. } in part {
                let _ = tell.send(answer.clone());
            }
        }
    }

    /// Writes `group` and moves the line: all of it, or nothing.
    fn land(
        &self,
        turn: &mut File,
        group: &[Waiting],
    ) -> Result<BTreeMap<String, Answer>, Trouble> {
        fs::create_dir_all(self.objects())?;
        let mut git = Git::new(self, turn)?;
        if git.signs {
            let answer = |one: &Waiting| (one.piece.id.clone(), Answer::Refused(SIGNED.into()));
            return Ok(group.iter().map(answer).collect());
        }
        let tip = git.lines(&["for-each-ref", "--format=%(objectname)", LINE], "")?;
        let tip = tip.into_iter().next();
        let mut answers = match &tip {
            Some(tip) => git.already(tip, group)?,
            None => BTreeMap::new(),
        };
        let pieces = group.iter().map(|waiting| &waiting.piece);
        let new: Vec<_> = pieces
            .filter(|one| !answers.contains_key(&one.id))
            .collect();
        let Some(first) = new.first() else {
            return Ok(answers);
        };
        let start = tip.clone().unwrap_or_else(|| first.base.clone());
        git.settings.push(format!("--attr-source={start}"));
        let made = git.alone(&new)?;
        let merged = git.merge(&start, &new, &made)?;
        let fits = new.iter().zip(&merged);
        let fits = fits.filter_map(|(piece, merged)| Some((*piece, merged.as_ref().ok()?)));
        let copies = git.commits(&start, fits.clone())?;
        self.flush(&new)?;
        self.keep()?;
        let mut moves = String::from("start\n");
        if let Some(new) = copies.last() {
            let old = tip.unwrap_or_else(|| "0".repeat(new.len()));
            moves += &format!("update {LINE} {new} {old}\n");
        }
        for ((piece, _), copy) in fits.zip(&copies) {
            answers.insert(piece.id.clone(), Answer::Landed(copy.clone()));
        }
        for ((piece, made), merged) in new.iter().zip(&made).zip(merged) {
            if let Err(files) = merged {
                let kept = format!("{CLASH}/{}", piece.id);
                moves += &format!("update {kept} {made}\n");
                answers.insert(piece.id.clone(), Answer::Clash { files, kept });
            }
        }
        let bases = new.iter().map(|piece| format!("^{}\n", piece.base));
        let tips = copies.last().into_iter().chain(&made);
        let tips: String = tips.map(|tip| format!("{tip}\n")).chain(bases).collect();
        let whole = ["rev-list", "--objects", "--quiet", "--stdin"];
        git.lines(&whole, format!("{tips}^{start}\n"))?;
        let update = ["-c", "core.fsyncMethod=fsync", "update-ref", "--stdin"];
        git.lines(&update, moves + "commit\n")?;
        if let Ok(refs) = File::open(self.git.join("refs/langspan")) {
            refs.sync_all()?;
        }
        Ok(answers)
    }

    fn objects(&self) -> PathBuf {
        self.git.join(MARK).join("objects")
    }

    /// The blobs of `pieces` are on the disk too. Git flushes only those that
    /// it packs, unless it is told.
    fn flush(&self, pieces: &[&Piece]) -> io::Result<()> {
        let mut folders = BTreeSet::new();
        let files = pieces.iter().flat_map(|piece| &piece.files);
        for blob in files.filter_map(|(_, blob)| blob.as_ref()) {
            let (folder, name) = blob.id.split_at(2);
            let folder = self.git.join("objects").join(folder);
            if let Ok(file) = File::open(folder.join(name)) {
                rustix::fs::fsync(file)?;
                folders.insert(folder);
            }
        }
        for folder in folders {
            rustix::fs::fsync(File::open(folder)?)?;
        }
        Ok(())
    }

    /// Moves what Git wrote into the repository's store and flushes the folders.
    /// A pack counts once its index is there, so that goes last.
    fn keep(&self) -> io::Result<()> {
        let store = self.git.join("objects");
        for folder in fs::read_dir(self.objects())? {
            let folder = folder?;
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
            rustix::fs::fsync(File::open(to)?)?;
        }
        fs::remove_dir_all(self.objects())?;
        Ok(rustix::fs::fsync(File::open(store)?)?)
    }

    /// Git's reports of our own failed imports.
    fn forget_crashes(&self) {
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
    fn pause_upkeep(&self) -> Result<Held, String> {
        let [mark, maintenance, draft, gc] = [
            &*format!("{MARK}/mark"),
            "objects/maintenance.lock",
            "gc.pid.lock",
            "gc.pid",
        ]
        .map(|name| self.git.join(name));
        let runs = || {
            let text = fs::read_to_string(&gc).unwrap_or_default();
            let process = text
                .split_whitespace()
                .next()
                .and_then(|pid| pid.parse().ok());
            process
                .and_then(RecordedGroup::from_pid)
                .is_some_and(RecordedGroup::has_leader)
        };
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
        fs::write(&mark, format!("{} langspan\n{MARK}\n", std::process::id()))
            .and_then(|()| bounded::poll_until(Instant::now() + BUSY_LIMIT, POLL, take))
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Git is busy tidying up this repository".into())
    }
}

/// Whether a writer made this lock. Only the writer that has just taken over
/// asks, so the one that made it is gone.
fn is_ours(lock: &Path) -> bool {
    fs::read_to_string(lock).is_ok_and(|text| text.lines().nth(1) == Some(MARK))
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

/// What Git would not say as well, or would take for something else.
fn check(piece: &Piece) -> Result<(), String> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let part = |part: &str| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git");
    let Piece {
        id,
        base,
        author,
        committer,
        date,
        message,
        files,
    } = piece;
    let bad_path = files
        .iter()
        .map(|(path, _)| path)
        .find(|path| path.len() > 4096 || path.contains('\0') || path.split('/').any(part));
    let sizes = files.iter().map(|(path, _)| path.len());
    let id_of_git =
        |id: &str| matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
    let modes = ["100644", "100755", "120000", "160000"];
    let known = |blob: &Blob| modes.contains(&&*blob.mode) && id_of_git(&blob.id);
    let bad_blob = files
        .iter()
        .filter_map(|(_, blob)| blob.as_ref())
        .find(|blob| !known(blob));
    let named = |who: &&String| who.contains(" <") && who.ends_with('>');
    let named = [author, committer].iter().all(named);
    Err(
        if id.is_empty() || id.len() > 128 || !id.chars().all(word) {
            format!("the piece's ID {id:?} is not 1 to 128 letters, digits, - and _")
        } else if !id_of_git(base) {
            format!("{base:?} is not a full commit ID")
        } else if !named || format!("{author}{committer}{date}").contains(char::is_control) {
            format!("{author:?}, {committer:?}, {date:?}: not NAME <EMAIL> twice, SECONDS ZONE")
        } else if files.is_empty() || message.trim().is_empty() {
            "the piece has no files or no message".into()
        } else if let Some(path) = bad_path {
            format!("{path:?} is not a path that Git can store")
        } else if let Some(blob) = bad_blob {
            format!("{blob:?} is not a file, a link or a submodule")
        } else if sizes.sum::<usize>() + message.len() > PIECE_BYTES {
            "the piece is larger than 10 MB".into()
        } else {
            return Ok(());
        },
    )
}

/// Runs Git for one group. New objects go into the writer's own folder for as
/// long as that is there.
struct Git<'a> {
    settings: Vec<String>,
    /// The person's commits here are signed, which asks for a password.
    signs: bool,
    writer: &'a LineWriter,
    turn: &'a mut File,
}

impl<'a> Git<'a> {
    /// None of the person's hooks run: those in the configuration do whatever
    /// `core.hooksPath` says, so each is switched off by name.
    fn new(writer: &'a LineWriter, turn: &'a mut File) -> Result<Self, Trouble> {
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
            signs: false,
            writer,
            turn,
        };
        let theirs = r"^(commit\.gpgsign|hook\..*\.event)$";
        let theirs = git.run(&["config", "-z", "--get-regexp", theirs], b"")?.1;
        for one in String::from_utf8_lossy(&theirs).split_terminator('\0') {
            let (name, value) = one.split_once('\n').unwrap_or((one, "true"));
            if let Some(hook) = name.strip_suffix(".event") {
                let off = format!("{hook}.enabled=false");
                git.settings.extend(["-c".into(), off]);
            } else {
                let value = value.to_ascii_lowercase();
                git.signs = !matches!(&*value, "false" | "no" | "off" | "0" | "");
            }
        }
        Ok(git)
    }

    fn environment(&self) -> [(&'static str, std::ffi::OsString); 3] {
        let store = self.writer.git.join("objects");
        let ours = Some(self.writer.objects()).filter(|ours| ours.exists());
        [
            ("LC_ALL", "C".into()),
            (
                "GIT_OBJECT_DIRECTORY",
                ours.unwrap_or_else(|| store.clone()).into(),
            ),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES", store.into()),
        ]
    }

    fn run(&mut self, args: &[&str], input: &[u8]) -> Result<super::Ran, Trouble> {
        self.turn.set_len(0)?;
        self.turn.rewind()?;
        self.turn.write_all(input)?;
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

    fn lines(&mut self, args: &[&str], input: impl AsRef<[u8]>) -> Result<Vec<String>, Trouble> {
        let (status, output, errors) = self.run(args, input.as_ref())?;
        if !status.success() {
            let own = matches!(args, ["fast-import" | "merge-base", ..]);
            let why = format!("Git could not {}: {}", args.join(" "), said(&errors));
            return Err(Trouble { why, own });
        }
        Ok(String::from_utf8_lossy(&output)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// Those of `group` that are on the line since any of them was begun.
    fn already(
        &mut self,
        tip: &str,
        group: &[Waiting],
    ) -> Result<BTreeMap<String, Answer>, Trouble> {
        let bases = group.iter().map(|waiting| &*waiting.piece.base);
        let bases: BTreeSet<&str> = bases.chain([tip]).collect();
        let args = ["merge-base", "--octopus"].into_iter().chain(bases);
        let args: Vec<&str> = args.collect();
        let (status, since, _) = self.run(&args, b"")?;
        let since = match status.code() {
            Some(1) => Vec::new(),
            _ if status.success() => vec![format!("^{}", String::from_utf8_lossy(&since).trim())],
            _ => self.lines(&args, "")?,
        };
        let log = ["log", "-z", "--format=%H%n%b", tip].into_iter();
        let log: Vec<&str> = log.chain(since.iter().map(String::as_str)).collect();
        let (status, log, errors) = self.run(&log, b"")?;
        if !status.success() {
            return Err(said(&errors).into());
        }
        let log = String::from_utf8_lossy(&log);
        let ids = log.split('\0').filter_map(|commit| {
            let (commit, message) = commit.split_once('\n')?;
            let id = message.trim_end().lines().last()?.strip_prefix(ID)?;
            Some((id.to_owned(), Answer::Already(commit.to_owned())))
        });
        let wanted = |id: &str| group.iter().any(|waiting| waiting.piece.id == id);
        Ok(ids.filter(|(id, _)| wanted(id)).collect())
    }

    /// Each piece as a commit on its own base.
    fn alone(&mut self, pieces: &[&Piece]) -> Result<Vec<String>, Trouble> {
        let mut stream = Vec::new();
        for piece in pieces {
            begin(&mut stream, piece, &piece.base)?;
            for (path, _) in piece.files.iter().filter(|(_, blob)| blob.is_none()) {
                writeln!(stream, "D {}", quoted(path))?;
            }
            for (path, blob) in &piece.files {
                if let Some(Blob { mode, id }) = blob {
                    writeln!(stream, "M {mode} {id} {}", quoted(path))?;
                }
            }
            stream.extend_from_slice(b"\nget-mark :1\n");
        }
        self.import(stream, pieces.first().map_or(0, |piece| piece.base.len()))
    }

    /// The pieces that fit, one on the other from `start`, each with its tree.
    fn commits<'p>(
        &mut self,
        start: &str,
        fits: impl Iterator<Item = (&'p Piece, &'p String)>,
    ) -> Result<Vec<String>, Trouble> {
        let (mut stream, mut from) = (Vec::new(), start);
        for (piece, tree) in fits {
            begin(&mut stream, piece, from)?;
            writeln!(stream, "M 040000 {tree} \"\"\n\nget-mark :1")?;
            from = ":1";
        }
        if stream.is_empty() {
            return Ok(Vec::new());
        }
        self.import(stream, start.len())
    }

    /// The commits that `stream` makes. No ref is left: an ID of zeros, as long
    /// as this repository's are, deletes it.
    fn import(&mut self, mut stream: Vec<u8>, id: usize) -> Result<Vec<String>, Trouble> {
        let none = "0".repeat(id);
        write!(stream, "reset {IMPORT}\nfrom {none}\n\ndone\n")?;
        self.lines(&["fast-import", "--quiet", "--done", "--force"], stream)
    }

    /// Whole trees merged one after the other: what the line is with each
    /// piece, or the files where that does not fit.
    fn merge(
        &self,
        start: &str,
        pieces: &[&Piece],
        made: &[String],
    ) -> Result<Vec<Result<String, Vec<String>>>, Trouble> {
        let settings = self.settings.iter().map(String::as_str);
        let merge = ["merge-tree", "--stdin", "--name-only", "--no-messages"];
        let pieces = pieces.iter().zip(made);
        let pieces = pieces.map(|(piece, made)| (piece.base.clone(), made.clone()));
        let (pieces, mut ours): (Vec<_>, _) = (pieces.collect(), start.to_owned());
        let configure = |command: &mut std::process::Command| {
            command
                .current_dir(&self.writer.git)
                .args(settings.chain(merge));
            command
                .envs(self.environment())
                .env("GIT_NO_LAZY_FETCH", "1");
        };
        let deadline = Instant::now() + GIT_LIMIT;
        Ok(bounded::exchange(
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
                        _ => Err(io::Error::other("Git stopped in the middle of a merge")),
                    }
                };
                let mut merged = Vec::new();
                for (base, theirs) in pieces {
                    writeln!(ask, "{base} -- {ours} {theirs}")?;
                    let (fits, tree) = (field()? == "1", field()?);
                    let mut files = BTreeSet::new();
                    for file in std::iter::from_fn(|| field().ok().filter(|file| !file.is_empty()))
                    {
                        let moved =
                            [&ours, &theirs].map(|side| file.strip_suffix(&format!("~{side}")));
                        files.insert(
                            moved
                                .into_iter()
                                .flatten()
                                .next()
                                .unwrap_or(&file)
                                .to_owned(),
                        );
                    }
                    merged.push(match fits {
                        true => Ok(tree.clone()),
                        false => Err(files.into_iter().collect()),
                    });
                    if fits {
                        ours = tree;
                    }
                }
                Ok(merged)
            },
        )?)
    }
}

/// The begin of `piece`'s commit on `from`: all but its files.
fn begin(stream: &mut Vec<u8>, piece: &Piece, from: &str) -> io::Result<()> {
    let Piece {
        id,
        author,
        committer,
        date,
        message,
        ..
    } = piece;
    let message = message.trim_end();
    let last = message
        .rsplit_once("\n\n")
        .and_then(|(_, last)| last.lines().last());
    let trailers = last.is_some_and(|line| {
        line.split_once(": ")
            .is_some_and(|(name, _)| !name.contains(' '))
    });
    let gap = if trailers { "\n" } else { "\n\n" };
    let message = format!("{message}{gap}{ID}{id}\n");
    let size = message.len();
    write!(
        stream,
        "commit {IMPORT}\nmark :1\nauthor {author} {date}\ncommitter {committer} {date}\ndata {size}\n{message}from {from}\n"
    )
}

fn quoted(path: &str) -> String {
    let path = path.replace('\\', r"\\").replace('"', "\\\"");
    format!("\"{}\"", path.replace('\n', "\\n"))
}
