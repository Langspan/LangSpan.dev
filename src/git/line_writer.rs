//! The one writer of `refs/langspan/line`: main plus every finished piece that
//! waits to go there. A piece is the change that one commit makes to its
//! parent. Whoever waits while the writer is busy shares its next write: each
//! piece stays a commit, the line moves once, and only then is anybody told. A
//! bad piece leaves by making the line again without it.
//!
//! A crash can stop Git between two refs of one transaction, so the order is
//! fixed: first what waits for its author (`refs/langspan/out/ID`) and the main
//! commit that the line stands on (`refs/langspan/base/ID`), then the line, then
//! what nobody needs any more. The pieces are the commits of the line that no
//! recorded base reaches, which is right in between too.
//!
//! `git prune --expire=now` typed by hand can delete an object before the line
//! reaches it. Git's own tidying keeps what is younger than two weeks.

use super::{GitError, Locks, MERGE_SETTINGS, identity, network_env, oid::Oid, run_fed, said};
use crate::process::bounded;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, BufRead, Seek, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};

const LINE: &str = "refs/langspan/line";
const OUT: &str = "refs/langspan/out";
const BASE: &str = "refs/langspan/base";
const IMPORT: &str = "refs/langspan/import";
const ID: &str = "LangSpan-Piece: ";
const OUTPUT_LIMIT: usize = 256 << 20;
const GIT_LIMIT: Duration = Duration::from_secs(120);
const START_LIMIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);
/// On a Mac Git's `fsync` empties the whole drive's memory, so once is enough:
/// `update-ref` does it when all objects are in place, before it moves a ref.
const FLUSH: &str = match cfg!(target_os = "macos") {
    true => "core.fsyncMethod=writeout-only",
    false => "core.fsyncMethod=fsync",
};

#[derive(Debug, Clone, Default)]
pub struct Piece {
    pub commit: String,
    /// What the commit changes, if not its parent: after `git commit --amend`,
    /// the commit of the line that the author's folder stood on.
    pub base: Option<String>,
    /// The pieces that came back to the author and that this one repairs.
    pub replaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Landed(String),
    Already(String),
    Clash(Vec<String>),
    Refused(String),
    NotNow(String),
}

impl From<GitError> for Answer {
    fn from(error: GitError) -> Self {
        Self::NotNow(error.to_string())
    }
}

impl From<io::Error> for Answer {
    fn from(error: io::Error) -> Self {
        Self::NotNow(error.to_string())
    }
}

struct Waiting {
    piece: Piece,
    tell: mpsc::Sender<Answer>,
}

type Found = Option<(String, Vec<u8>)>;

struct Change {
    id: String,
    base: String,
    commit: String,
    who: Vec<u8>,
    message: Vec<u8>,
}

pub struct LineWriter {
    root: PathBuf,
    git: PathBuf,
    main: String,
    waiting: Mutex<Vec<Waiting>>,
    /// Locked while the writer lives or a Git process of its, which has it as
    /// its input.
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
        let deadline = Instant::now() + GIT_LIMIT;
        let version = super::output(root, &["version"], deadline, 1024)?;
        let version = String::from_utf8_lossy(&version);
        let numbers = version.split(|sign: char| !sign.is_ascii_digit());
        let numbers = numbers.filter_map(|number| number.parse::<u32>().ok());
        if numbers.take(2).lt([2, 45]) {
            return Err(format!("this needs Git 2.45 or later, not {}", version.trim()).into());
        }
        let git = identity(root, deadline)?.common_dir;
        fs::create_dir_all(state)?;
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        let turn = options.open(state.join("turn"))?;
        let free = || Ok(turn.try_lock().is_ok().then_some(()));
        bounded::poll_until(Instant::now() + START_LIMIT, POLL, free)?
            .ok_or("another process writes the line of this repository")?;
        for folder in ["refs/langspan", OUT, BASE] {
            for left in fs::read_dir(git.join(folder)).into_iter().flatten() {
                let left = left?.path();
                if left.extension() == Some(OsStr::new("lock")) {
                    fs::remove_file(left)?;
                }
            }
        }
        Ok(Self {
            root: root.to_owned(),
            git,
            main: main.to_owned(),
            waiting: Mutex::default(),
            turn: Mutex::new(turn),
        })
    }

    pub fn waiting(&self) -> usize {
        lock(&self.waiting).len()
    }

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
        for (Waiting { tell, .. }, answer) in group.iter().zip(answers) {
            let _ = tell.send(answer);
        }
    }

    fn land(&self, turn: &mut File, group: &[Waiting]) -> Result<Vec<Answer>, Answer> {
        let mut git = Git::new(self, turn)?;
        let mut names = vec![LINE, &self.main];
        for Waiting { piece, .. } in group {
            let base = piece.base.as_ref().unwrap_or(&piece.commit);
            let mut ids = [&piece.commit, base].into_iter().chain(&piece.replaces);
            let named = ids.all(|id| Oid::is_valid(id));
            names.extend([&piece.commit, base].map(|id| if named { &**id } else { "-" }));
        }
        let mut found = git.commits(&names)?.into_iter();
        let mut next = || found.next().flatten();
        let line = next().map(|(line, _)| line);
        let main = next().ok_or_else(|| Answer::NotNow(format!("there is no {}", self.main)))?;
        let (main, start) = (&*main.0, line.as_deref().unwrap_or(&main.0));
        let mut bases = git.bases()?;
        if line.is_some() && bases.len() > 1 {
            let why = format!("{BASE} names more than one commit until the line is made again");
            return Err(Answer::NotNow(why));
        }
        let mut changes = Vec::new();
        for Waiting { piece, .. } in group {
            let (commit, base) = (next(), next());
            let commit = commit.filter(|(id, _)| *id == piece.commit && base.is_some());
            let none = || Answer::Refused(format!("there is no commit {}", piece.commit));
            changes.push(commit.ok_or_else(none).and_then(|(commit, text)| {
                let change = Change::read(commit, &text, piece.base.as_deref())?;
                let id = piece.commit.clone();
                Ok(Change { id, ..change })
            }));
        }
        let known = git.known(changes.iter().flatten(), &[start, main])?;
        let mut new = Vec::new();
        let mut answers = Vec::new();
        for change in changes {
            let known = |change: &Change| known.get(&change.id).cloned().map(Answer::Already);
            answers.push(change.map_or_else(Some, |change| {
                known(&change).or_else(|| {
                    new.push(change);
                    None
                })
            }));
        }
        let mut records = Vec::new();
        if line.is_none() {
            records.push(format!("{BASE}/{main} {main}"));
            bases.retain(|base| base != main);
        } else {
            bases.clear();
        }
        let mut put = git.put(line.as_deref(), start, &new, records)?.into_iter();
        let answers = answers.into_iter();
        let answers: Vec<_> = answers
            .filter_map(|answer| answer.or_else(|| put.next()))
            .collect();
        let mut done: Vec<_> = bases.iter().map(|base| format!("{BASE}/{base}")).collect();
        for (Waiting { piece, .. }, answer) in group.iter().zip(&answers) {
            if matches!(answer, Answer::Landed(_) | Answer::Already(_)) {
                let ids = [&piece.commit].into_iter().chain(&piece.replaces);
                done.extend(ids.map(|id| format!("{OUT}/{id}")));
            }
        }
        git.forget(&done);
        Ok(answers)
    }

    /// Without the pieces in `bad`, and on main as it is now. Returns each other
    /// piece that could not stay, with the reason.
    pub fn remake(&self, bad: &[String]) -> Result<Vec<(String, Answer)>, Answer> {
        let mut turn = lock(&self.turn);
        let mut git = Git::new(self, &mut turn)?;
        let ends = git.commits(&[LINE, &self.main])?;
        let [Some((old, _)), Some((main, _))] = &*ends else {
            let why = format!("there is no {LINE} or no {}", self.main);
            return Err(Answer::NotNow(why));
        };
        let bases = git.bases()?;
        let mut ask = vec![
            "rev-list",
            "--reverse",
            "--first-parent",
            old,
            "--not",
            main,
        ];
        ask.extend(bases.iter().map(String::as_str));
        let line = git.lines(&ask, "")?;
        let line: Vec<_> = line.iter().map(String::as_str).collect();
        let mut pieces = Vec::new();
        for (commit, text) in git.commits(&line)?.into_iter().flatten() {
            pieces.push(Change::read(commit, &text, None)?);
        }
        let known = git.known(pieces.iter(), &[main])?;
        let mut records = vec![format!("{BASE}/{main} {main}")];
        let (mut start, mut again, mut stay) = (&**main, Vec::new(), Vec::new());
        for piece in &pieces {
            if known.contains_key(&piece.id) {
                stay.push(&piece.id);
            } else if bad.contains(&piece.id) {
                records.push(format!("{OUT}/{} {}", piece.id, piece.commit));
            } else if again.is_empty() && piece.base == start {
                start = &piece.commit;
                stay.push(&piece.id);
            } else {
                again.push(piece);
            }
        }
        let mut back = Vec::new();
        let put = git.put(Some(old), start, again.iter().copied(), records)?;
        for (piece, answer) in again.into_iter().zip(put) {
            match answer {
                Answer::Landed(_) => stay.push(&piece.id),
                answer => back.push((piece.id.clone(), answer)),
            }
        }
        let mut done: Vec<_> = stay.iter().map(|id| format!("{OUT}/{id}")).collect();
        let bases = bases.iter().filter(|base| *base != main);
        done.extend(bases.map(|base| format!("{BASE}/{base}")));
        git.forget(&done);
        Ok(back)
    }
}

fn last_lines(message: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = message.trim_ascii_end().rsplit(|byte| *byte == b'\n');
    lines.take_while(|line| !line.is_empty())
}

fn piece_id(message: &[u8]) -> Option<String> {
    let id = last_lines(message).find_map(|line| line.strip_prefix(ID.as_bytes()))?;
    Some(String::from_utf8_lossy(id).into_owned())
}

impl Change {
    fn read(commit: String, text: &[u8], base: Option<&str>) -> Result<Self, Answer> {
        let end = text.windows(2).position(|two| two == b"\n\n");
        let (head, message) = text.split_at(end.unwrap_or(text.len()));
        let (mut parents, mut who) = (Vec::new(), Vec::new());
        for line in head.split(|byte| *byte == b'\n') {
            if let Some(parent) = line.strip_prefix(b"parent ") {
                parents.push(String::from_utf8_lossy(parent).into_owned());
            } else if line.starts_with(b"gpgsig") {
                let why = "not possible here: this repository signs its commits";
                return Err(Answer::Refused(why.into()));
            } else if [b"author ".as_slice(), b"committer ", b"encoding "]
                .iter()
                .any(|name| line.starts_with(name))
            {
                who.extend_from_slice(line);
                who.push(b'\n');
            }
        }
        let why = "a piece is a commit with one parent, not a merge";
        let base = match (base, &*parents) {
            (Some(base), _) => base.to_owned(),
            (None, [parent]) => parent.clone(),
            _ => return Err(Answer::Refused(why.into())),
        };
        let id = piece_id(message).unwrap_or_else(|| commit.clone());
        let mut message = message.trim_ascii();
        while let Some(last) = last_lines(message).next()
            && last.starts_with(ID.as_bytes())
        {
            let before = message.len() - last.len();
            message = message.split_at(before).0.trim_ascii_end();
        }
        Ok(Self {
            id,
            base,
            commit,
            who,
            message: message.to_vec(),
        })
    }

    fn import(&self, stream: &mut Vec<u8>, from: &str, tree: &str) -> io::Result<()> {
        let several = self.message.windows(2).any(|two| two == b"\n\n");
        let trailers = last_lines(&self.message).all(|line| {
            let name = line.split(|byte| *byte == b':').next().unwrap_or_default();
            line.starts_with(b" ")
                || line.starts_with(b"\t")
                || line.starts_with(b"(cherry picked from commit ")
                || name.len() < line.len() && !name.contains(&b' ')
        });
        let gap = if several && trailers { "\n" } else { "\n\n" };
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

struct Git<'a> {
    settings: Vec<&'static str>,
    environment: Vec<(String, OsString)>,
    partial: bool,
    writer: &'a LineWriter,
    turn: &'a mut File,
}

impl<'a> Git<'a> {
    fn new(writer: &'a LineWriter, turn: &'a mut File) -> Result<Self, Answer> {
        let settings = [
            "core.hooksPath=/dev/null",
            "core.fsync=all",
            FLUSH,
            "core.filesRefLockTimeout=2000",
            "core.packedRefsTimeout=2000",
            "fastimport.unpackLimit=1",
        ];
        let settings = settings.into_iter().flat_map(|setting| ["-c", setting]);
        let mut git = Self {
            settings: settings.chain(MERGE_SETTINGS).collect(),
            environment: vec![("LC_ALL".into(), "C".into())],
            partial: false,
            writer,
            turn,
        };
        let programs = r"^(hook\..*\.event|merge\..*\.driver|remote\..*\.promisor)$";
        let (_, found, _) = git.run(&["config", "-z", "--get-regexp", programs], "")?;
        let count = std::env::var("GIT_CONFIG_COUNT").unwrap_or_default();
        let mut count = count.parse::<usize>().unwrap_or_default();
        let mut set = |name: &str, value: String| {
            let one = [("KEY", name.to_owned()), ("VALUE", value)];
            let one = one.map(|(kind, text)| (format!("GIT_CONFIG_{kind}_{count}"), text.into()));
            git.environment.extend(one);
            count += 1;
        };
        for found in String::from_utf8_lossy(&found).split_terminator('\0') {
            let (name, value) = found.split_once('\n').unwrap_or((found, ""));
            if let Some(hook) = name.strip_suffix(".event") {
                set(&format!("{hook}.enabled"), "false".into());
            } else if name.ends_with(".driver") {
                set(name, format!("{{ {value}\n}} </dev/null >&2"));
            } else {
                git.partial = true;
            }
        }
        let count = ("GIT_CONFIG_COUNT".into(), count.to_string().into());
        git.environment.push(count);
        if git.partial {
            let network = network_env(&writer.root, Instant::now() + GIT_LIMIT)?;
            let fetch = ("GIT_NO_LAZY_FETCH", OsStr::new("0"));
            let network = network.into_iter().chain([fetch]);
            let network = network.map(|(name, value)| (name.to_owned(), value.to_owned()));
            git.environment.extend(network);
        }
        Ok(git)
    }

    fn run(&mut self, args: &[&str], input: impl AsRef<[u8]>) -> Result<super::Ran, Answer> {
        self.turn.set_len(0)?;
        self.turn.rewind()?;
        self.turn.write_all(input.as_ref())?;
        self.turn.rewind()?;
        let all: Vec<&str> = self.settings.iter().chain(args).copied().collect();
        let env = self.environment.iter();
        let env: Vec<_> = env.map(|(name, value)| (&**name, &**value)).collect();
        let limits = (Instant::now() + GIT_LIMIT, OUTPUT_LIMIT);
        let input = self.turn.try_clone()?.into();
        let ran = run_fed(&self.writer.root, &all, &env, input, limits, Locks::None);
        ran.map_err(|error| {
            let what = args.iter().take(3).copied().collect::<Vec<_>>();
            Answer::NotNow(format!("git {}: {error}", what.join(" ")))
        })
    }

    /// Git's words can come from a commit, so they do not decide whose fault it
    /// is. A repository that takes no file is not the piece's.
    fn blame(&self, why: String) -> Answer {
        let probe = self.writer.git.join("objects/tmp_obj_langspan");
        let tried = fs::write(&probe, vec![1; 1 << 20]);
        let _ = fs::remove_file(&probe);
        match tried {
            Ok(()) => Answer::Refused(why),
            Err(error) => Answer::NotNow(format!("{}: {error}", probe.display())),
        }
    }

    fn lines(&mut self, args: &[&str], input: impl AsRef<[u8]>) -> Result<Vec<String>, Answer> {
        let (status, output, errors) = self.run(args, input)?;
        if !status.success() {
            let what = args.first().copied().unwrap_or_default();
            return Err(self.blame(format!("git {what} failed: {}", said(&errors))));
        }
        let output = String::from_utf8_lossy(&output);
        Ok(output.lines().map(str::to_owned).collect())
    }

    fn bases(&mut self) -> Result<Vec<String>, Answer> {
        self.lines(&["for-each-ref", "--format=%(objectname)", BASE], "")
    }

    fn commits(&mut self, names: &[&str]) -> Result<Vec<Found>, Answer> {
        let (_, output, _) = self.run(&["cat-file", "--batch"], names.join("\n") + "\n")?;
        let half = || Answer::NotNow("git cat-file stopped in the middle".into());
        let mut rest = &*output;
        let mut found = Vec::new();
        for _ in names {
            let mut head = String::new();
            rest.read_line(&mut head)?;
            let words: Vec<_> = head.split_whitespace().collect();
            let [id, kind, size] = *words else {
                words.last().ok_or_else(half)?;
                found.push(None);
                continue;
            };
            let size = size.parse().ok();
            let split = size.and_then(|size| rest.split_at_checked(size));
            let (text, next) = split.ok_or_else(half)?;
            rest = next.strip_prefix(b"\n").unwrap_or(next);
            found.push((kind == "commit").then(|| (id.to_owned(), text.to_vec())));
        }
        Ok(found)
    }

    /// Every commit in `tips` since the changes began, by its own ID and by
    /// that of the piece it holds.
    fn known<'b>(
        &mut self,
        changes: impl Iterator<Item = &'b Change>,
        tips: &[&str],
    ) -> Result<BTreeMap<String, String>, Answer> {
        let bases: BTreeSet<&str> = changes.map(|change| &*change.base).collect();
        let mut known = BTreeMap::new();
        if bases.is_empty() {
            return Ok(known);
        }
        let ask = ["merge-base", "--octopus"].into_iter().chain(bases);
        let ask: Vec<_> = ask.chain(tips.iter().copied()).collect();
        let (_, since, _) = self.run(&ask, "")?;
        let since = String::from_utf8_lossy(&since).trim().to_owned();
        let mut ask = vec!["log", "--no-show-signature", "-z", "--format=%H%n%B"];
        ask.extend(tips);
        if !since.is_empty() {
            ask.extend(["--not", &since]);
        }
        let (status, log, errors) = self.run(&ask, "")?;
        if !status.success() {
            return Err(Answer::NotNow(format!("git log: {}", said(&errors))));
        }
        for one in log.split(|byte| *byte == 0) {
            let end = one.iter().position(|byte| *byte == b'\n');
            let (commit, message) = one.split_at(end.unwrap_or(one.len()));
            let commit = String::from_utf8_lossy(commit).into_owned();
            known.extend(piece_id(message).map(|id| (id, commit.clone())));
            known.insert(commit.clone(), commit);
        }
        Ok(known)
    }

    fn put<'b>(
        &mut self,
        old: Option<&str>,
        start: &str,
        changes: impl IntoIterator<Item = &'b Change>,
        mut records: Vec<String>,
    ) -> Result<Vec<Answer>, Answer> {
        let (mut stream, mut from, mut ours) = (Vec::new(), start, start.to_owned());
        let (mut merged, mut brought) = (Vec::new(), Vec::new());
        for change in changes {
            let tree = self.merge(&ours, change);
            if let Ok(tree) = &tree {
                change.import(&mut stream, from, tree)?;
                (from, ours) = (":1", tree.clone());
            } else if change.id != change.commit || matches!(tree, Err(Answer::Clash(_))) {
                records.push(format!("{OUT}/{} {}", change.id, change.commit));
                brought.push(format!("{} {}", change.commit, change.base));
            }
            merged.push(tree);
        }
        let none = "0".repeat(start.len());
        let mut made = Vec::new();
        if !stream.is_empty() {
            write!(stream, "reset {IMPORT}\nfrom {none}\n\ndone\n")?;
            made = self.lines(&["fast-import", "--quiet", "--done", "--force"], stream)?;
        }
        brought.extend_from_slice(&made);
        self.flush(&brought)?;
        let tip = made.last().map_or(start, String::as_str).to_owned();
        self.move_refs("update", &records)?;
        if tip != old.unwrap_or(start) {
            let old = old.unwrap_or(&none);
            self.move_refs("update", &[format!("{LINE} {tip} {old}")])?;
        }
        let mut made = made.into_iter();
        let answers = merged.into_iter().map(|tree| match tree {
            Ok(_) => Answer::Landed(made.next().unwrap_or_default()),
            Err(answer) => answer,
        });
        Ok(answers.collect())
    }

    fn move_refs(&mut self, how: &str, refs: &[String]) -> Result<(), Answer> {
        if refs.is_empty() {
            return Ok(());
        }
        let moves: String = refs.iter().map(|one| format!("{how} {one}\n")).collect();
        let ask = ["-c", "core.fsyncMethod=fsync", "update-ref", "--stdin"];
        let (status, _, errors) = self.run(&ask, moves)?;
        if !status.success() {
            return Err(Answer::NotNow(format!("no ref moved: {}", said(&errors))));
        }
        for folder in [OUT, BASE, "refs"] {
            sync(&self.writer.git.join(folder))?;
        }
        match File::open(self.writer.git.join("refs/langspan")) {
            Ok(folder) => Ok(folder.sync_all()?),
            Err(_) => Ok(()),
        }
    }

    /// A record that stays costs nothing: it goes when the piece is asked for
    /// again. Only what exists is deleted, as Git locks all packed refs for it.
    fn forget(&mut self, refs: &[String]) {
        let names: Vec<_> = refs.iter().map(String::as_str).collect();
        let found = self.commits(&names).unwrap_or_default();
        let found = refs.iter().zip(found).filter(|(_, found)| found.is_some());
        let found: Vec<_> = found.map(|(name, _)| name.clone()).collect();
        let _ = self.move_refs("delete", &found);
    }

    /// Git flushes no single object that an author's commit wrote unless told.
    fn flush(&mut self, commits: &[String]) -> Result<(), Answer> {
        if commits.is_empty() {
            return Ok(());
        }
        let ask = [
            "diff-tree",
            "--stdin",
            "--always",
            "-r",
            "-t",
            "--format=%H%n%T",
        ];
        let brought = self.lines(&ask, commits.join("\n") + "\n")?;
        let ids = brought
            .iter()
            .filter_map(|line| match line.strip_prefix(':') {
                Some(raw) if raw.contains(" 160000 ") => None,
                Some(raw) => raw.split(' ').nth(3),
                None => Some(&**line),
            });
        let ids = ids.filter(|id| Oid::is_valid(id) && id.bytes().any(|digit| digit != b'0'));
        let ids: BTreeSet<&str> = ids.collect();
        let names = ids.iter().map(|id| format!("{id}\n")).collect::<String>();
        let there = self.lines(&["cat-file", "--batch-check"], names)?;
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
        for folder in folders {
            sync(&folder)?;
        }
        Ok(())
    }

    /// Twice if Git fails: `git gc` can remove an empty folder of objects just
    /// when Git wants to write there.
    fn merge(&mut self, ours: &str, change: &Change) -> Result<String, Answer> {
        let attributes = format!("--attr-source={ours}");
        let base = format!("--merge-base={}", change.base);
        let ask = [
            "merge-tree",
            "--write-tree",
            "-z",
            "--name-only",
            "--no-messages",
        ];
        let ask = [&[&*attributes], &ask[..], &[&base, ours, &change.commit]].concat();
        let (mut status, mut output, mut errors) = self.run(&ask, "")?;
        if !matches!(status.code(), Some(0 | 1)) {
            (status, output, errors) = self.run(&ask, "")?;
        }
        let output = String::from_utf8_lossy(&output);
        let mut fields = output.split_terminator('\0');
        match (status.code(), fields.next()) {
            (Some(0), Some(tree)) => Ok(tree.to_owned()),
            (Some(1), Some(_)) => {
                let sides = [ours, &change.commit].map(|side| format!("~{side}"));
                let moved = |file| {
                    sides
                        .iter()
                        .find_map(|side| str::strip_suffix(file, &**side))
                };
                let files = fields.map(|file| moved(file).unwrap_or(file).to_owned());
                let files: BTreeSet<_> = files.collect();
                Err(Answer::Clash(files.into_iter().collect()))
            }
            _ => {
                let why = format!("git merge-tree failed: {}", said(&errors));
                Err(if self.partial {
                    Answer::NotNow(why)
                } else {
                    self.blame(why)
                })
            }
        }
    }
}
