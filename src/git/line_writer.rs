//! The one writer of `refs/langspan/line`, a commit that holds the whole state, so
//! one move of one ref changes everything or nothing. Its parents:
//! - `line^1`, the last commit of the line: to stand on, and to push;
//! - `line^2`, the main commit under the line;
//! - `line^3`, if there are any, the list of the known pieces that are not on it.

pub(crate) mod signing;

use super::{Locks, MERGE_SETTINGS, agents, identity, network_env, oid::Oid, said};
use crate::process::bounded;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    io::{self, BufRead, BufReader, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime},
};

const LINE: &str = "refs/langspan/line";
const IMPORT: &str = "commit refs/langspan/import\nmark";
const MARK: &str = ":1";
const ID: &str = "LangSpan-Piece: ";
const HELD: &str = "main has it";
const OUTPUT_LIMIT: usize = 256 << 20;
const GIT_LIMIT: Duration = Duration::from_secs(120);
const START_LIMIT: Duration = Duration::from_secs(2);
const LEFT_BEHIND: &str = "a Git that an interrupted landing left behind still works on the line; it ends by itself: try again in a minute";
const POLL: Duration = Duration::from_millis(20);
/// On a Mac `fsync` empties the whole drive's memory: `update-ref` does it for all.
const FLUSH: &str = match cfg!(target_os = "macos") {
    true => "core.fsyncMethod=writeout-only",
    false => "core.fsyncMethod=fsync",
};
/// `fast-import` waits for the packed refs to clear a ref that was never there.
const SETTINGS: [&str; 6] = [
    "core.hooksPath=/dev/null",
    "core.fsync=all",
    FLUSH,
    "core.filesRefLockTimeout=2000",
    "core.packedRefsTimeout=0",
    "trailer.separators=:",
];

#[derive(Debug, Clone, Default)]
pub struct Piece {
    pub commit: String,
    /// What the author's folder stood on: what is part of it is not new work.
    pub base: Option<String>,
    /// The pieces that this one repairs or contains. The service fills it in, with
    /// pieces from the same folder only, and never an agent.
    pub replaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Landed(String),
    Already(String),
    Clash(Vec<String>),
    MainGaveUp,
    Refused(String),
    NotNow(String),
}

impl Answer {
    fn says(&self) -> String {
        let says = match self {
            Self::Clash(files) => format!("it clashes in {}", files.join(", ")),
            Self::Refused(why) | Self::NotNow(why) => why.clone(),
            _ => format!("{self:?}"),
        };
        says.replace('\n', " ")
    }
}

impl<E: std::error::Error> From<E> for Answer {
    fn from(error: E) -> Self {
        Self::NotNow(error.to_string())
    }
}

type Waiting = (Piece, mpsc::Sender<Answer>);
type Ids = Vec<Option<String>>;
type Log = HashMap<String, Seen>;
type Known = HashMap<String, String>;
type Kept = BTreeMap<String, (String, String)>;

#[derive(Default)]
struct Seen {
    commit: String,
    id: String,
    parents: Vec<String>,
    who: Vec<u8>,
    message: Vec<u8>,
    signed: bool,
}

pub struct Remade {
    pub main: String,
    pub pieces: Vec<(String, String)>,
    pub back: Vec<(String, Answer)>,
    pub off: Vec<(String, String, String)>,
}

#[derive(Clone, Default, PartialEq)]
struct Line {
    state: Option<String>,
    tip: String,
    base: String,
    kept: Kept,
}

pub struct LineWriter {
    root: PathBuf,
    git: PathBuf,
    main: String,
    /// Git runs here, and so writes nothing into the person's checkout.
    own: PathBuf,
    programs: PathBuf,
    unsigned: bool,
    waiting: Mutex<Vec<Waiting>>,
    /// Locked as long as the writer lives or a Git that has it as its input.
    turn: Mutex<File>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn sync(path: &Path) -> io::Result<()> {
    match File::open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        file => Ok(rustix::fs::fsync(file?)?),
    }
}

impl LineWriter {
    pub fn open(root: &Path, main: &str, state: &Path) -> Result<Self, crate::Error> {
        static IS_NEW_ENOUGH: AtomicBool = AtomicBool::new(false);
        let deadline = Instant::now() + GIT_LIMIT;
        if !IS_NEW_ENOUGH.load(Ordering::Relaxed) {
            let version = super::output(root, &["version"], deadline, 1024)?;
            let version = String::from_utf8_lossy(&version);
            let numbers = version.split(|sign: char| !sign.is_ascii_digit());
            let numbers = numbers.filter_map(|number| number.parse::<u32>().ok());
            if numbers.take(2).lt([2, 45]) {
                return Err(format!("this needs Git 2.45 or later, not {}", version.trim()).into());
            }
            IS_NEW_ENOUGH.store(true, Ordering::Relaxed);
        }
        let git = identity(root, deadline)?.common_dir;
        fs::create_dir_all(state)?;
        let state = state.canonicalize()?;
        if state.starts_with(root.canonicalize()?) {
            return Err("the folder of the writer cannot be inside the checkout".into());
        }
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        let turn = options.open(state.join("turn"))?;
        let free = || Ok(turn.try_lock().is_ok().then_some(()));
        bounded::poll_until(Instant::now() + START_LIMIT, POLL, free)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, LEFT_BEHIND))?;
        let own = state.join("own");
        let _ = fs::remove_dir_all(&own);
        fs::create_dir(&own)?;
        Ok(Self {
            root: root.to_owned(),
            git,
            main: main.to_owned(),
            programs: state,
            own,
            unsigned: false,
            waiting: Mutex::default(),
            turn: Mutex::new(turn),
        })
    }

    pub(crate) fn programs(mut self, directory: PathBuf) -> Self {
        self.programs = directory;
        self
    }

    pub fn waiting(&self) -> usize {
        lock(&self.waiting).len()
    }

    pub fn finish(&self, piece: Piece) -> Answer {
        let (tell, told) = mpsc::channel();
        lock(&self.waiting).push((piece, tell));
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
            let (group, twins) = all.partition(|(piece, _)| ids.insert(piece.commit.clone()));
            *waiting = twins;
            drop(waiting);
            self.write(&mut turn, &group);
        }
    }

    fn write(&self, turn: &mut File, group: &[Waiting]) {
        let answers = match self.land(turn, group) {
            Ok(answers) => answers,
            Err(Answer::Refused(_)) if group.len() > 1 => {
                let (first, later) = group.split_at(group.len() / 2);
                self.write(turn, first);
                return self.write(turn, later);
            }
            Err(answer) => vec![answer; group.len()],
        };
        for ((_, tell), answer) in group.iter().zip(answers) {
            let _ = tell.send(answer);
        }
    }

    fn land(&self, turn: &mut File, group: &[Waiting]) -> Result<Vec<Answer>, Answer> {
        let mut git = Git::new(self, turn)?;
        let (old, main, ids) = git.line(group)?;
        let tips = ids.iter().flatten().chain([&old.tip]);
        let (log, mut known) = git.look(tips, &main)?;
        if log.contains_key(&old.base) {
            let why = "main gave up a commit that is under the line, which has to be made again";
            return Err(Answer::NotNow(why.into()));
        }
        for seen in old.pieces(&log) {
            let ids = [&seen.id, &seen.commit];
            known.extend(ids.map(|id| (id.clone(), seen.commit.clone())));
        }
        git.wants_signed(group.iter().filter_map(|(piece, _)| log.get(&piece.commit)));
        let (mut line, mut answers) = (old.clone(), Vec::new());
        if line.tip == main {
            line.base = main;
        }
        for ((piece, _), ids) in group.iter().zip(ids.as_chunks().0) {
            let id = &piece.commit;
            let mut put = || {
                let (seen, base) = place(piece, ids, &log, &known, &line.kept)?;
                git.put(&mut line, seen, id, base)?;
                known.insert(id.clone(), id.clone());
                Ok(Answer::Landed(id.clone()))
            };
            let answer = put().unwrap_or_else(|answer| answer);
            if matches!(answer, Answer::Clash(_)) {
                line.keep(id, id, &answer.says());
            } else if matches!(answer, Answer::Landed(_) | Answer::Already(_)) {
                let done = |one: &String| one == id || piece.replaces.contains(one);
                line.kept.retain(|one, (_, why)| why == HELD || !done(one));
            }
            answers.push(answer);
        }
        let made = git.save(&old, line)?;
        for answer in &mut answers {
            if let Answer::Landed(at) | Answer::Already(at) = answer {
                *at = made.get(at).unwrap_or(at).clone();
            }
        }
        Ok(answers)
    }

    pub fn remake(&self, bad: &[String]) -> Result<Remade, Answer> {
        self.rebuild(bad, false)
    }

    pub(crate) fn remake_all(&self) -> Result<Remade, Answer> {
        self.rebuild(&[], true)
    }

    fn rebuild(&self, bad: &[String], keep_all: bool) -> Result<Remade, Answer> {
        let mut turn = lock(&self.turn);
        let mut git = Git::new(self, &mut turn)?;
        let (old, main, _) = git.line(&[])?;
        let (log, known) = git.look([&old.tip], &main)?;
        let mut gone = BTreeMap::new();
        for (commit, seen) in &log {
            if old.kept.get(commit).is_some_and(|(_, why)| why == HELD) {
                gone.insert(commit, commit);
            } else if seen.id != *commit {
                gone.insert(&seen.id, commit);
            }
        }
        git.wants_signed(old.pieces(&log));
        let (mut line, mut back, mut pieces) = (old.clone(), Vec::new(), Vec::new());
        (line.tip, line.base) = (main.clone(), main.clone());
        for seen in old.pieces(&log).into_iter().rev() {
            let (commit, id) = (&seen.commit, &seen.id);
            gone.remove(id);
            let base = seen.parents.first().unwrap_or(commit);
            if let Some(at) = known.get(id) {
                if at == id {
                    line.keep(id, id, HELD);
                }
            } else if bad.contains(id) {
                line.keep(id, commit, "taken out");
            } else if *base == line.tip && (seen.signed || !git.signing.wanted) {
                line.tip.clone_from(commit);
                pieces.push((id.clone(), commit.clone()));
            } else if let Err(answer) = git.put(&mut line, seen, id, base) {
                if matches!(answer, Answer::NotNow(_)) {
                    return Err(answer);
                }
                line.keep(id, commit, &answer.says());
                back.push((id.clone(), answer));
            } else {
                pieces.push((id.clone(), commit.clone()));
            }
        }
        gone.retain(|id, _| !known.contains_key(*id));
        for (id, commit) in gone {
            line.keep(id, commit, "main gave it up");
            back.push((id.clone(), Answer::MainGaveUp));
        }
        if keep_all && let Some((_, why)) = back.first() {
            return Err(why.clone());
        }
        let off = (line.kept.iter()).filter(|(_, (_, why))| why != HELD);
        let off = off.map(|(id, (commit, why))| (id.clone(), commit.clone(), why.clone()));
        let off = off.collect();
        let made = git.save(&old, line)?;
        for (_, commit) in &mut pieces {
            if let Some(new) = made.get(commit) {
                commit.clone_from(new);
            }
        }
        Ok(Remade {
            main,
            pieces,
            back,
            off,
        })
    }
}

impl Line {
    fn pieces<'a>(&'a self, log: &'a Log) -> Vec<&'a Seen> {
        let on = |commit| log.get(commit).filter(|_| *commit != self.base);
        std::iter::successors(on(&self.tip), |seen| on(seen.parents.first()?)).collect()
    }

    fn keep(&mut self, id: &str, commit: &str, why: &str) {
        let what = (commit.to_owned(), why.to_owned());
        self.kept.insert(id.to_owned(), what);
    }

    fn import(&self, stream: &mut Vec<u8>, old: &Self) -> io::Result<()> {
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
        let who = format!("committer LangSpan <> {} +0000", now.as_secs());
        let (tip, base, mut list) = (&self.tip, &self.base, String::new());
        if self.kept != old.kept && !self.kept.is_empty() {
            let (mut text, mut merges) = (String::new(), String::new());
            for (id, (commit, why)) in &self.kept {
                text += &format!("{id} {commit} {why}\n");
                merges += &format!("merge {commit}\n");
            }
            let size = text.len();
            write!(stream, "{IMPORT} :2\n{who}\ndata {size}\n{text}")?;
            write!(stream, "from {base}\n{merges}deleteall\n\nget-mark :2\n")?;
            list = "merge :2\n".into();
        } else if let (Some(state), false) = (&old.state, self.kept.is_empty()) {
            list = format!("merge {state}^3\n");
        }
        write!(stream, "{IMPORT} :3\n{who}\ndata 5\nline\nfrom {tip}\n")?;
        write!(stream, "merge {base}\n{list}\nget-mark :3\n")
    }
}

fn last_lines(message: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = message.trim_ascii_end().rsplit(|byte| *byte == b'\n');
    lines.take_while(|line| !line.is_empty())
}

/// Only under a given base does a name prove the content: `git commit --amend`
/// leaves the name of the old piece in the author's own commit.
fn place<'a>(
    piece: &Piece,
    [commit, given]: &'a [Option<String>; 2],
    log: &'a Log,
    known: &Known,
    kept: &Kept,
) -> Result<(&'a Seen, &'a String), Answer> {
    let refused = |why: &str| Err(Answer::Refused(why.into()));
    let commit = commit.as_ref().filter(|id| **id == piece.commit);
    let (Some(commit), Some(given)) = (commit, given) else {
        return refused(&format!("there is no commit {}", piece.commit));
    };
    let Some(seen) = log.get(commit).filter(|_| !known.contains_key(commit)) else {
        return Err(Answer::Already(known.get(commit).unwrap_or(commit).clone()));
    };
    let mut base = match &*seen.parents {
        _ if piece.base.is_some() => given,
        [parent] => parent,
        _ => return refused("a piece is a commit with one parent, not a merge"),
    };
    let (given, mut at) = (piece.base.is_some(), base);
    while let Some(Seen { id, parents, .. }) = log.get(at).filter(|_| known.get(at) != Some(at)) {
        let Some(parent) = parents.first() else {
            return refused("the piece has no commit in common with main");
        };
        if !known.contains_key(at) && !(given && known.contains_key(id)) {
            let left = given || kept.contains_key(at) || kept.contains_key(id);
            if left && !piece.replaces.iter().any(|one| one == at || one == id) {
                return Err(Answer::NotNow(format!(
                    "stands on {at} (piece {id}), which is no longer there; \
                     move the folder to the line first"
                )));
            }
            base = parent;
        }
        at = parent;
    }
    Ok((seen, base))
}

impl Seen {
    fn read(text: &[u8]) -> Self {
        let mut seen = Self::default();
        let mut lines = text.split_inclusive(|byte| *byte == b'\n');
        for line in lines.by_ref().take_while(|line| *line != b"\n") {
            let space = line.iter().position(|byte| *byte == b' ');
            let (name, value) = line.split_at(space.unwrap_or_default());
            let value = String::from_utf8_lossy(value);
            let value = value.trim().to_owned();
            match name {
                b"commit" => seen.commit = value,
                b"parent" => seen.parents.push(value),
                b"author" | b"committer" | b"encoding" => seen.who.extend_from_slice(line),
                _ => seen.signed |= name.starts_with(b"gpgsig"),
            }
        }
        let message = lines.flat_map(|line| line.get(4..).unwrap_or(b"\n"));
        seen.message = message.copied().collect();
        let mut message = seen.message.trim_ascii();
        seen.id.clone_from(&seen.commit);
        let last = last_lines(message).next().unwrap_or_default();
        let named = String::from_utf8_lossy(last);
        if let Some(id) = named.strip_prefix(ID).filter(|id| Oid::is_valid(id)) {
            seen.id = id.to_owned();
            let rest = message.strip_suffix(last).unwrap_or(message);
            message = rest.trim_ascii_end();
        }
        seen.message = message.to_vec();
        seen
    }

    fn named(&self, id: &str) -> Vec<u8> {
        let several = self.message.windows(2).any(|two| two == b"\n\n");
        let trailers = last_lines(&self.message).all(|line| {
            let name = line.split(|byte| *byte == b':').next().unwrap_or_default();
            let plain = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'-';
            line.first().is_some_and(u8::is_ascii_whitespace)
                || line.starts_with(b"(cherry picked from commit ")
                || name.len() < line.len() && name.iter().all(plain)
        });
        let gap = if several && trailers { "\n" } else { "\n\n" };
        [&self.message, format!("{gap}{ID}{id}\n").as_bytes()].concat()
    }

    fn import(&self, id: &str, stream: &mut Vec<u8>, from: &str, tree: &str) -> io::Result<()> {
        let message = self.named(id);
        writeln!(stream, "{IMPORT} :1")?;
        stream.extend_from_slice(&self.who);
        writeln!(stream, "data {}", message.len())?;
        stream.extend_from_slice(&message);
        write!(stream, "from {from}\nM 040000 {tree} \"\"\n\n")?;
        writeln!(stream, "get-mark :1")
    }
}

struct Git<'a> {
    settings: Vec<String>,
    environment: Vec<(String, OsString)>,
    partial: bool,
    writer: &'a LineWriter,
    turn: &'a mut File,
    stream: Vec<u8>,
    put: Vec<String>,
    ours: String,
    brought: Vec<String>,
    signing: signing::Signing,
    signed: Known,
}

impl<'a> Git<'a> {
    fn new(writer: &'a LineWriter, turn: &'a mut File) -> Result<Self, Answer> {
        let (dir, tree) = (writer.git.display(), writer.root.display());
        let mut settings = vec![format!("--git-dir={dir}"), format!("--work-tree={tree}")];
        let own = SETTINGS.iter().flat_map(|setting| ["-c", setting]);
        settings.extend(own.chain(MERGE_SETTINGS).map(str::to_owned));
        let mut git = Self {
            settings,
            environment: vec![("LC_ALL".into(), "C".into())],
            partial: false,
            writer,
            turn,
            stream: Vec::new(),
            put: Vec::new(),
            ours: String::new(),
            brought: Vec::new(),
            signing: signing::Signing::default(),
            signed: Known::new(),
        };
        let programs =
            r"^(hook\..*\.event|merge\..*\.driver|remote\..*\.promisor|commit\.gpgsign|gpg\..*)$";
        let (_, found, _) = git.run(&format!("config -z --get-regexp {programs}"), "")?;
        let mut set = |name: &str, value: String| {
            let at = format!("LANGSPAN_SETTING_{}", git.environment.len());
            git.settings.push(format!("--config-env={name}={at}"));
            git.environment.push((at, value.into()));
        };
        for one in String::from_utf8_lossy(&found).split_terminator('\0') {
            let (name, value) = match one.split_once('\n') {
                Some((name, value)) => (name, Some(value)),
                None => (one, None),
            };
            if name.starts_with("gpg.") || name == "commit.gpgsign" {
                git.signing.read(name, value);
                continue;
            }
            if let Some(hook) = name.strip_suffix(".event") {
                set(&format!("{hook}.enabled"), "false".into());
            } else if let Some(driver) = name.strip_suffix(".driver") {
                let word = |sign: &char| sign.is_alphanumeric() || ".-_".contains(*sign);
                let driver: String = driver.chars().skip(6).filter(word).collect();
                let says = format!("echo %P: needs the merge driver {driver} >&2; exit 1");
                set(name, says);
            } else {
                git.partial = true;
            }
        }
        git.signing.wanted &= !writer.unsigned;
        if !writer.unsigned {
            let scripts = git.signing.scripts_that_never_ask(&writer.programs);
            for (name, value) in scripts.map_err(|error| Answer::NotNow(error.to_string()))? {
                let at = format!("LANGSPAN_SETTING_{}", git.environment.len());
                git.settings.push(format!("--config-env={name}={at}"));
                git.environment.push((at, value.into()));
            }
            git.environment.extend(signing::never_asks());
        }
        if git.partial {
            for (name, value) in network_env(&writer.root, Instant::now() + GIT_LIMIT)? {
                git.environment.push((name.into(), value.into()));
            }
            let lazy = ("GIT_NO_LAZY_FETCH".into(), "0".into());
            git.environment.push(lazy);
        }
        Ok(git)
    }

    fn run(&mut self, ask: &str, input: impl AsRef<[u8]>) -> Result<super::Ran, Answer> {
        self.run_within(GIT_LIMIT, ask, input)
    }

    fn run_within(
        &mut self,
        limit: Duration,
        ask: &str,
        input: impl AsRef<[u8]>,
    ) -> Result<super::Ran, Answer> {
        self.turn.set_len(0)?;
        self.turn.rewind()?;
        self.turn.write_all(input.as_ref())?;
        self.turn.rewind()?;
        let settings = self.settings.iter().map(String::as_str);
        let all: Vec<&str> = settings.chain(ask.split(' ')).collect();
        let env = self.environment.iter();
        let env: Vec<_> = env.map(|(name, value)| (&**name, &**value)).collect();
        let limits = (Instant::now() + limit, OUTPUT_LIMIT);
        let input = self.turn.try_clone()?.into();
        let ran = agents::run(&self.writer.own, &all, &env, input, limits, Locks::None);
        ran.map_err(|error| Answer::NotNow(format!("git {ask:.40}: {error}")))
    }

    /// Git's words can come from a commit, so they do not decide whose fault it is.
    fn blame(&self, why: String) -> Answer {
        let probe = self.writer.git.join("objects/tmp_obj_langspan");
        let tried = fs::write(&probe, vec![1; 1 << 20]);
        let _ = fs::remove_file(&probe);
        match tried {
            Ok(()) => Answer::Refused(why),
            Err(error) => Answer::NotNow(format!("{}: {error}", probe.display())),
        }
    }

    fn output(&mut self, ask: &str, input: impl AsRef<[u8]>) -> Result<Vec<u8>, Answer> {
        let (status, output, errors) = self.run(ask, input)?;
        if status.success() {
            return Ok(output);
        }
        Err(self.blame(format!("git {ask:.40} failed: {}", said(&errors))))
    }

    fn lines(&mut self, ask: &str, input: impl AsRef<[u8]>) -> Result<Vec<String>, Answer> {
        let output = self.output(ask, input)?;
        let output = String::from_utf8_lossy(&output);
        Ok(output.lines().map(str::to_owned).collect())
    }

    fn line(&mut self, group: &[Waiting]) -> Result<(Line, String, Ids), Answer> {
        let [tip, base, list] = [1, 2, 3].map(|nth| format!("{LINE}^{nth}"));
        let line = [self.writer.main.as_str(), LINE, &tip, &base, &list];
        let pieces = group.iter().flat_map(|(piece, _)| {
            let base = piece.base.as_deref().unwrap_or(&piece.commit);
            [piece.commit.as_str(), base]
        });
        let names = line.into_iter().chain(pieces).map(|name| {
            let known = Oid::is_valid(name) || name.starts_with("refs/");
            format!("{}\n", if known { name } else { "-" })
        });
        let names: String = names.collect();
        let found = self.lines("cat-file --batch-check", names)?.into_iter();
        let id = |line: String| line.split_once(" commit ").map(|(id, _)| id.to_owned());
        let mut found: Ids = found.map(id).collect();
        if found.len() != line.len() + 2 * group.len() {
            return Err(Answer::NotNow(format!("there is no {}", self.writer.main)));
        }
        let ids = found.split_off(line.len());
        let [Some(main), state, tip, base, list] = &*found else {
            return Err(Answer::NotNow(format!("there is no {}", self.writer.main)));
        };
        let mut line = Line::default();
        [line.tip, line.base] = [tip, base].map(|one| one.as_ref().unwrap_or(main).clone());
        line.state.clone_from(state);
        if let Some(list) = list {
            let list = self.lines(&format!("cat-file commit {list}"), "")?;
            for one in list.iter().skip_while(|one| !one.is_empty()).skip(1) {
                let mut words = one.splitn(3, ' ').map(str::to_owned);
                let mut next = || words.next().unwrap_or_default();
                line.kept.insert(next(), (next(), next()));
            }
        }
        Ok((line, main.clone(), ids))
    }

    fn look<'b>(
        &mut self,
        tips: impl IntoIterator<Item = &'b String>,
        main: &str,
    ) -> Result<(Log, Known), Answer> {
        let how = "log --stdin --no-notes --no-show-signature --no-decorate --no-mailmap";
        let tips: String = tips.into_iter().map(|id| format!("{id}\n")).collect();
        let ask = format!("{how} --encoding=none --pretty=raw -z");
        let output = self.output(&ask, tips + "^" + main + "\n")?;
        let (mut log, mut known) = (Log::new(), Known::new());
        let commits = output.split(|byte| *byte == 0);
        for one in commits.filter(|one| !one.is_empty()) {
            let seen = Seen::read(one);
            log.insert(seen.commit.clone(), seen);
        }
        let parents = log.values().flat_map(|seen| &seen.parents);
        let since: BTreeSet<_> = parents.filter(|id| !log.contains_key(*id)).collect();
        if since.iter().all(|id| **id == main) {
            return Ok((log, known));
        }
        let since: String = since.iter().map(|id| format!(" {id}")).collect();
        let (_, since, _) = self.run(&format!("merge-base --octopus{since}"), "")?;
        let since = String::from_utf8_lossy(&since).replace('\n', " ");
        let format = "%H%x20%(trailers:key=LangSpan-Piece,valueonly,separator=%x20)";
        let ask = format!("{how} --encoding=UTF-8 --output=log --format={format}");
        let since = since.split_whitespace().map(|id| format!("^{id}\n"));
        self.lines(&ask, format!("{main}\n{}", since.collect::<String>()))?;
        let named: HashSet<_> = log.iter().flat_map(|(id, seen)| [id, &seen.id]).collect();
        for line in BufReader::new(File::open(self.writer.own.join("log"))?).split(b'\n') {
            let line = String::from_utf8_lossy(&line?).into_owned();
            let commit = line.split(' ').next().unwrap_or_default();
            let ids = line.split(' ').map(str::to_owned);
            let ids = ids.filter(|id| named.contains(id));
            known.extend(ids.map(|id| (id, commit.to_owned())));
        }
        Ok((log, known))
    }

    fn put(&mut self, to: &mut Line, one: &Seen, id: &str, base: &str) -> Result<(), Answer> {
        let ours = if to.tip == MARK { &self.ours } else { &to.tip };
        let tree = self.merge(ours.clone(), &one.commit, base);
        if matches!(tree, Err(Answer::Clash(_))) {
            self.brought.push(format!("{} {base}", one.commit));
        }
        self.ours = tree?;
        if self.signing.wanted {
            let ours = self.ours.clone();
            to.tip = self.sign(one, id, &to.tip, &ours)?;
            self.brought.push(format!("{} ", to.tip));
            self.signed.insert(one.commit.clone(), to.tip.clone());
            return Ok(());
        }
        one.import(id, &mut self.stream, &to.tip, &self.ours)?;
        to.tip = MARK.into();
        self.put.push(one.commit.clone());
        Ok(())
    }

    fn save(&mut self, old: &Line, line: Line) -> Result<Known, Answer> {
        if line == *old {
            return Ok(Known::new());
        }
        let none = "0".repeat(line.base.len());
        let mut stream = std::mem::take(&mut self.stream);
        line.import(&mut stream, old)?;
        write!(stream, "reset refs/langspan/import\nfrom {none}\n\ndone\n")?;
        let made = self.lines("fast-import --quiet --done --force", stream)?;
        let Some(state) = made.get(self.put.len()..).and_then(<[_]>::last) else {
            return Err(Answer::NotNow("git fast-import stopped early".into()));
        };
        for (nth, one) in made.iter().enumerate() {
            let own = if nth < self.put.len() { "" } else { one };
            self.brought.push(format!("{one} {own}"));
        }
        self.flush()?;
        self.move_line(state, old.state.as_ref().unwrap_or(&none))?;
        let put = std::mem::take(&mut self.put).into_iter();
        Ok(put.zip(made).chain(self.signed.drain()).collect())
    }

    /// Only the writer moves the line, so a lock that is left is from a Git that died.
    fn move_line(&mut self, to: &str, old: &str) -> Result<(), Answer> {
        let ask = format!("-c core.fsyncMethod=fsync update-ref {LINE} {to} {old}");
        if !self.run(&ask, "")?.0.success() {
            let _ = fs::remove_file(self.writer.git.join(LINE).with_extension("lock"));
            let (status, _, errors) = self.run(&ask, "")?;
            if !status.success() {
                let why = format!("the line did not move: {}", said(&errors));
                return Err(Answer::NotNow(why));
            }
        }
        sync(&self.writer.git.join("refs/langspan"))?;
        Ok(sync(&self.writer.git.join("refs"))?)
    }

    /// Git flushes no single object that an author's commit wrote unless told.
    fn flush(&mut self) -> Result<(), Answer> {
        let ask = "diff-tree --stdin --always -r -t --format=%H%n%T";
        let brought = self.lines(ask, self.brought.join("\n") + "\n")?;
        let ids = brought
            .iter()
            .filter_map(|line| match *line.split(' ').collect::<Vec<_>>() {
                [one] => Some(one),
                [_, mode, _, id, ..] if mode != "160000" => Some(id),
                _ => None,
            });
        let ids = ids.filter(|id| Oid::is_valid(id) && id.bytes().any(|digit| digit != b'0'));
        let ids: BTreeSet<&str> = ids.collect();
        let names = ids.iter().map(|id| format!("{id}\n")).collect::<String>();
        let there = self.lines("cat-file --batch-check", names)?;
        if let Some(lost) = there.iter().find(|line| line.ends_with(" missing")) {
            return Err(self.blame(format!("an object of the piece is not here: {lost}")));
        }
        let store = self.writer.git.join("objects");
        let mut folders = BTreeSet::from([store.join("pack"), store.clone()]);
        for (folder, file) in ids.iter().filter_map(|id| id.split_at_checked(2)) {
            let folder = store.join(folder);
            sync(&folder.join(file))?;
            folders.insert(folder);
        }
        Ok(folders.iter().try_for_each(|folder| sync(folder))?)
    }

    /// Again if Git fails: `git gc` may just have removed an empty objects folder.
    fn merge(&mut self, ours: String, theirs: &str, base: &str) -> Result<String, Answer> {
        let how = "merge-tree --write-tree -z --name-only --no-messages";
        let ask = format!("--attr-source={ours} {how} --merge-base={base} {ours} {theirs}");
        let mut ran = self.run(&ask, "")?;
        if !matches!(ran.0.code(), Some(0 | 1)) {
            ran = self.run(&ask, "")?;
        }
        let (output, errors) = (String::from_utf8_lossy(&ran.1), &ran.2);
        let mut fields = output.split_terminator('\0');
        match (ran.0.code(), fields.next()) {
            (Some(0), Some(tree)) => Ok(tree.to_owned()),
            (Some(1), Some(_)) => {
                let [one, two] = [&*ours, theirs].map(|side| format!("~{side}"));
                let named = |file: &str| file.replace(&one, "").replace(&two, "");
                let mut files: BTreeSet<_> = fields.map(named).collect();
                files.extend(String::from_utf8_lossy(errors).lines().map(str::to_owned));
                Err(Answer::Clash(files.into_iter().collect()))
            }
            _ => match format!("git merge-tree failed: {}", said(errors)) {
                why if self.partial => Err(Answer::NotNow(why)),
                why => Err(self.blame(why)),
            },
        }
    }
}
