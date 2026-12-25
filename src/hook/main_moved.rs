//! Upstream changes under a session's work (issue #558): at a prompt or a
//! start, when the target branch has commits the session's `HEAD` lacks and
//! they changed, moved or removed code the session edited, the hook says so
//! once per change, before the session merges. Deterministic, from Git and
//! the line journal: the session's files are those it journaled and those
//! the branch's commits since the merge base changed, and its code in them
//! is each symbol whose body differs from the merge base's.
mod known;

use crate::{
    fs::local,
    git::{GitError, output},
    ids::sha256,
    ownership::worktree,
    text::clean,
};
use known::{Known, Stamps, ref_stamps};
use langspan_graph::{FileGraph, Language, MAX_SOURCE_BYTES, Symbol, SymbolKind};
use std::{
    cell::{Cell, OnceCell},
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
    thread::ScopedJoinHandle,
    time::Instant,
};

/// The branch whose moves are told: the remote's default branch, else a
/// local `main`.
const TARGETS: [&str; 3] = [
    "refs/remotes/origin/HEAD",
    "refs/remotes/origin/main",
    "refs/heads/main",
];
/// Files compared per event, and other changed files searched for a move.
const MAX_FILES: usize = 20;
const MAX_ITEMS: usize = 8;
const NAME_LIMIT: usize = 120;
/// Bytes of Git's answer read, other than a blob.
const GIT_LIMIT: usize = 64 * 1024;
const NAMES_LIMIT: usize = 4 * 1024 * 1024;
/// Told changes kept, across sessions; the oldest are forgotten first.
const TOLD_KEYS: usize = 1024;
const TOLD_FILE: &str = "main-moved-told";

/// What a hook adds: the section's text and the keys of the changes it names.
#[derive(Debug)]
pub(super) struct Upstream {
    pub(super) text: String,
    keys: Vec<String>,
}

/// One upstream change under the session's work, before it is worded. A
/// change's own digest is part of its key, so a later change is told again.
#[derive(Debug, PartialEq, Eq)]
enum Item {
    /// The whole file moved on the target, to this path; the digest of the
    /// moved file, so a later change there is told too.
    FileMoved(String, String),
    /// Changed where no symbol tells more; the digest of its new version.
    FileChanged(String),
    /// A symbol's body changed; the digest of its new body.
    Changed(String, String),
    /// A symbol moved to another file; that file and the digest of the
    /// symbol's body there.
    MovedTo(String, String, String),
    Removed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeadlineExceeded;

/// Where on the target a symbol moved, by name and kind: the other file it
/// is in, and the digest of its body there.
type MovedTo<'a> =
    dyn Fn(&str, SymbolKind) -> Result<Option<(String, String)>, DeadlineExceeded> + 'a;

pub(super) struct Looked {
    answer: Answer,
    deadline: Instant,
}

enum Answer {
    Known(Known),
    Asked(std::thread::JoinHandle<Asked>),
}

type RefsBefore = Option<Stamps>;
type Asked = (RefsBefore, Vec<String>, Option<Target>);

enum Target {
    OutOfTime,
    NothingNew,
    Ahead(String, String, String),
}

pub(super) fn look(config: &super::Config, session_id: &str, deadline: Instant) -> Looked {
    let now = Instant::now();
    let deadline = now + deadline.saturating_duration_since(now) / 4;
    let (state_dir, root) = (config.state_dir.clone(), config.root.clone());
    let session = session_id.to_owned();
    let answer = match Known::read(&state_dir, &root, session_id) {
        Some(known) => Answer::Known(known),
        None => Answer::Asked(std::thread::spawn(move || {
            ask(&root, deadline, &|| {
                worktree::session_paths(&state_dir, &root, &session, deadline)
            })
        })),
    };
    Looked { answer, deadline }
}

fn ask(root: &Path, deadline: Instant, journaled: &dyn Fn() -> Vec<String>) -> Asked {
    let before = ref_stamps(root, &[]);
    let journaled = journaled();
    let asked = Questions::new(root, deadline);
    let target = upstream_base(&|args| asked.text(args, GIT_LIMIT));
    let late = target.is_none() && asked.out_of_time.get();
    (
        before,
        journaled,
        late.then_some(Target::OutOfTime).or(target),
    )
}

/// The section for `session_id`, within `room` bytes and a quarter of the
/// time left before `deadline`, and the room left after it; `None` when the
/// target has nothing new under its work or all of it was told before.
pub(super) fn section(
    config: &super::Config,
    session_id: &str,
    room: usize,
    looked: Looked,
) -> (Option<Upstream>, usize) {
    let upstream = section_before_deadline(config, session_id, room.saturating_sub(2), looked);
    let room = upstream.as_ref().map_or(room, |upstream| {
        room.saturating_sub(upstream.text.len() + 2)
    });
    (upstream, room)
}

fn section_before_deadline(
    config: &super::Config,
    session_id: &str,
    room: usize,
    Looked { answer, deadline }: Looked,
) -> Option<Upstream> {
    let (state_dir, root) = (config.state_dir.as_path(), config.root.as_path());
    let journaled = || worktree::session_paths(state_dir, root, session_id, deadline);
    let (before, journaled, target) = match answer {
        Answer::Known(known) if known.is_all(root, journaled) => return None,
        Answer::Known(_) => ask(root, deadline, &journaled),
        Answer::Asked(asked) => asked.join().unwrap_or_default(),
    };
    let remember = |told: &str, others: &[String], files: (BTreeSet<String>, &[String])| {
        let Some((before, now)) = before.as_ref().zip(ref_stamps(root, others)) else {
            return;
        };
        let known = (before
            .iter()
            .all(|(path, stamp)| now.get(path) == Some(stamp)))
        .then(|| Known::new(root, now, files, crate::shell::now_ms()));
        if let Some(known) = known.flatten() {
            known.write(state_dir, root, told);
        }
    };
    let late = |of: &str, slow: &str| {
        let files = journaled.iter().collect::<BTreeSet<_>>().len();
        let text = format!(
            "Not compared: {files} file(s) you edited, because there was no time to {slow}"
        );
        let key = digest(format!("{session_id}\0late\0{of}").as_bytes());
        let new = files > 0 && text.len() <= room && !read_told(state_dir).contains(&key);
        let keys = vec![key];
        new.then_some(Upstream { text, keys })
    };
    let (name, tip, base) = match target {
        Some(Target::Ahead(name, tip, base)) => (name, tip, base),
        Some(Target::NothingNew) => {
            remember(known::EVERY_SESSION, &[], Default::default());
            return None;
        }
        Some(Target::OutOfTime) => {
            return late(&format!("{before:?}"), "find what the target branch has");
        }
        _ => return None,
    };
    let news = news(
        config,
        session_id,
        (&name, &tip, &base),
        (&journaled, deadline),
    );
    let Some(news) = news else {
        return late(&tip, "list what changed");
    };
    if news.found.is_empty() {
        if news.git_answered_all {
            remember(session_id, &news.refs, (news.changed, &news.own));
        }
        return None;
    }
    let what = if news.touched_my_code {
        "moved under your work: it changed code you edited here"
    } else {
        "has commits your branch lacks"
    };
    let name = clean(&name, NAME_LIMIT);
    render(&format!("`{name}` {what}"), &name, news.found, room)
}

struct News {
    found: Vec<(String, String)>,
    touched_my_code: bool,
    changed: BTreeSet<String>,
    own: Vec<String>,
    refs: Vec<String>,
    git_answered_all: bool,
}

fn news(
    config: &super::Config,
    session_id: &str,
    (name, tip, base): (&str, &str, &str),
    (journaled, deadline): (&[String], Instant),
) -> Option<News> {
    let (state_dir, root) = (config.state_dir.as_path(), config.root.as_path());
    let asked = Questions::new(root, deadline);
    let git = |args: &[&str]| {
        let read = output(root, args, deadline, GIT_LIMIT);
        asked.timed(read).ok().map(|bytes| text_of(&bytes))
    };
    let [committed, there, missing] =
        lists(root, (base, tip), deadline).map(|list| asked.answered(list));
    let told = read_told(state_dir);
    let new = |of: &str, line: &dyn Fn() -> String| {
        let key = digest(format!("{session_id}\0{of}").as_bytes());
        (!told.contains(&key)).then(|| (key, line()))
    };
    if asked.out_of_time.get() {
        return None;
    }
    let mine: BTreeSet<&str> = (journaled.iter().map(String::as_str))
        .chain(committed.as_deref().unwrap_or_default().split('\0'))
        .filter(|path| !path.is_empty())
        .collect();
    let [there, missing] = [there, missing].map(|out| out.map(|out| name_status(&out)));
    let (own, mut unread) = shared(journaled, &mine, (there.as_deref(), missing.as_deref()));
    let left = deadline.saturating_duration_since(Instant::now());
    let search = Questions::new(root, Instant::now() + left / 2);
    let every = OnceCell::new();
    let every = || {
        let args = "diff --no-ext-diff --name-status -z -M".split(' ');
        let args: Vec<&str> = args.chain([base, tip]).collect();
        let read = every
            .get_or_init(|| search.text(&args, GIT_LIMIT).map(|out| name_status(&out)))
            .as_deref();
        match read {
            None if search.out_of_time.get() => Err(DeadlineExceeded),
            read => Ok(read),
        }
    };
    let (unsearched, searched) = (Cell::new(false), OnceCell::new());
    let moved_to = |from: &str, name: &str, kind: SymbolKind| {
        let others = every()?.unwrap_or_default().iter();
        let others = others.filter_map(|(_, to, _)| to.as_deref());
        let first = others.clone().take(MAX_FILES + 1);
        let read = searched.get_or_init(|| search.blobs(first.map(|to| at(tip, to)).collect()));
        let read = read.as_ref().ok_or(DeadlineExceeded)?;
        let mut others = others.filter(|to| *to != from);
        for to in others.by_ref().take(MAX_FILES) {
            let there = read.get(&at(tip, to));
            if let Some(moved) = there.and_then(|bytes| moved_body(to, bytes, name, kind)) {
                return Ok(Some((to.to_owned(), moved)));
            }
        }
        unsearched.set(unsearched.get() || every()?.is_none() || others.next().is_some());
        Ok(None)
    };
    let destination = |(old, to, _): &Change| match to {
        Some(to) => Ok(Some(to.clone())),
        None => Ok((every()?.unwrap_or_default().iter())
            .find(|(from, _, _)| from == old)
            .and_then(|(_, to, _)| to.clone())),
    };
    let placed: Vec<_> = own
        .iter()
        .map(|change| (change, destination(change)))
        .collect();
    let names = placed.iter().flat_map(|((old, _, added), to)| {
        let to = to.as_ref().ok().and_then(Option::as_ref);
        let before = !*added && to.is_none_or(|to| to == old);
        [before.then(|| at(base, old)), to.map(|to| at(tip, to))]
    });
    let read = asked.blobs(names.flatten().collect());
    let mut pending = Vec::new();
    for ((old, _, added), to) in &placed {
        let items = || {
            let to = to.as_ref().map_err(|late| *late)?.as_deref();
            let read = read.as_ref().ok_or(DeadlineExceeded)?;
            let there = |rev, exists| match exists {
                true => read.get(&at(rev, old)).map(Vec::as_slice),
                false => Some(Default::default()),
            };
            if let Some(to) = to.filter(|to| to != old) {
                let moved = read.get(&at(tip, to)).map(|bytes| digest(bytes));
                return Ok(vec![Item::FileMoved(
                    to.to_owned(),
                    moved.unwrap_or_default(),
                )]);
            }
            let Some((before, after)) = there(base, !*added).zip(there(tip, to.is_some())) else {
                return Ok(Vec::new());
            };
            let now = worktree::read_file(root, old).flatten().unwrap_or_default();
            compare(old, before, &now, after, &|name, kind| {
                moved_to(old, name, kind)
            })
        };
        match items() {
            Ok(items) if items.is_empty() => {}
            Ok(items) => pending.push((old.as_str(), items)),
            Err(DeadlineExceeded) => unread += 1,
        }
    }
    if let Some(missing) = &missing {
        retain_differences(&mut pending, missing);
    }
    let refs = retain_unlanded(&mut pending, &git, (root, deadline), (name, tip));
    let is_late = asked.out_of_time.get() || Instant::now() >= deadline && refs.is_empty();
    if is_late {
        unread += pending.len();
        pending.clear();
    }
    let commits = last_commits(&asked, &pending, (base, tip));
    let untold = pending.iter().flat_map(|(old, items)| {
        let commit = commits.get(*old).map_or("", String::as_str);
        items
            .iter()
            .filter_map(move |item| new(&format!("{old}\0{item:?}"), &|| words(old, item, commit)))
    });
    let mut found: Vec<_> = untold.take(MAX_ITEMS).collect();
    let touched_my_code = !found.is_empty();
    let shown = clean(name, NAME_LIMIT);
    let line = not_compared(&shown, committed.is_none(), unread, unsearched.get());
    let whole = asked.whole.get() && search.whole.get() && !is_late;
    found.extend(line.and_then(|line| {
        let (of_tip, _) = new(tip, &String::new)?;
        let (of_line, _) = new(if whole { &line } else { tip }, &String::new)?;
        Some((format!("{of_tip}\n{of_line}"), line))
    }));
    let changed: BTreeSet<String> = (there.unwrap_or_default().into_iter())
        .map(|(path, _, _)| path)
        .collect();
    Some(News {
        found,
        touched_my_code,
        own: (mine.iter().filter(|path| changed.contains(**path)))
            .map(|path| (*path).to_owned())
            .collect(),
        changed,
        refs,
        git_answered_all: whole,
    })
}

struct Questions<'a> {
    root: &'a Path,
    deadline: Instant,
    whole: Cell<bool>,
    out_of_time: Cell<bool>,
}

impl<'a> Questions<'a> {
    fn new(root: &'a Path, deadline: Instant) -> Self {
        let (whole, out_of_time) = (Cell::new(true), Cell::new(false));
        Self {
            root,
            deadline,
            whole,
            out_of_time,
        }
    }

    fn timed(&self, read: Result<Vec<u8>, GitError>) -> Result<Vec<u8>, GitError> {
        if read == Err(GitError::TimedOut) {
            self.out_of_time.set(true);
        }
        read
    }

    fn text(&self, args: &[&str], limit: usize) -> Option<String> {
        self.answered(output(self.root, args, self.deadline, limit))
    }

    fn answered(&self, read: Result<Vec<u8>, GitError>) -> Option<String> {
        if matches!(&read, Err(error) if !matches!(error, GitError::Corrupt(_))) {
            self.whole.set(false);
        }
        self.timed(read).ok().map(|bytes| text_of(&bytes))
    }

    fn blobs(&self, names: Vec<String>) -> Option<BTreeMap<String, Vec<u8>>> {
        let names = names.into_iter().map(|name| (name.clone(), name)).collect();
        let max = MAX_SOURCE_BYTES as u64;
        let read = worktree::read_blobs(self.root, names, max, self.deadline);
        if read.is_none() {
            self.whole.set(false);
        }
        read.map(BTreeMap::from_iter)
    }
}

fn at(rev: &str, path: &str) -> String {
    format!("{rev}:{path}")
}

fn last_commits(
    asked: &Questions,
    pending: &[(&str, Vec<Item>)],
    (base, tip): (&str, &str),
) -> BTreeMap<String, String> {
    if pending.is_empty() {
        return BTreeMap::new();
    }
    let range = format!("{base}..{tip}");
    let form = "--literal-pathspecs log -c --no-renames --no-show-signature --name-only -z";
    let mut args: Vec<&str> = form.split(' ').collect();
    args.extend(["--format=%x01%h", &range, "--"]);
    args.extend(pending.iter().map(|(path, _)| *path));
    let (mut commit, mut last) = ("", BTreeMap::new());
    let listed = asked.text(&args, NAMES_LIMIT).unwrap_or_default();
    for field in listed.split('\0') {
        match field.strip_prefix('\u{1}') {
            Some(next) => commit = next,
            None => {
                let path = field.strip_prefix('\n').unwrap_or(field).to_owned();
                last.entry(path).or_insert_with(|| commit.to_owned());
            }
        }
    }
    last
}

fn lists(
    root: &Path,
    (base, tip): (&str, &str),
    deadline: Instant,
) -> [Result<Vec<u8>, GitError>; 3] {
    let lists = [
        ("--name-only", base, "HEAD", GIT_LIMIT),
        ("--name-status", base, tip, NAMES_LIMIT),
        ("--name-status", "HEAD", tip, NAMES_LIMIT),
    ];
    std::thread::scope(|scope| {
        let list = |(form, from, to, limit)| {
            scope.spawn(move || output(root, &between(form, from, to), deadline, limit))
        };
        let read = |list: ScopedJoinHandle<_>| list.join().unwrap_or(Err(GitError::TimedOut));
        lists.map(list).map(read)
    })
}

fn between<'a>(form: &'a str, from: &'a str, to: &'a str) -> [&'a str; 8] {
    let (all, unread) = ("--no-renames", "--ignore-submodules=none");
    ["diff", "--no-ext-diff", all, unread, form, "-z", from, to]
}

fn retain_unlanded(
    pending: &mut Vec<(&str, Vec<Item>)>,
    git: &impl Fn(&[&str]) -> Option<String>,
    (root, deadline): (&Path, Instant),
    (name, tip): (&str, &str),
) -> Vec<String> {
    if pending.is_empty() {
        return Vec::new();
    }
    let Ok(policy) = crate::git::landing_policy::Policy::read(root, "HEAD", deadline) else {
        return Vec::new();
    };
    let landed = ["refs/remotes", "refs/langspan/land"]
        .map(|kind| format!("{kind}/{}/{}", policy.remote, policy.onto));
    if let Some(integration) = integration_ref(git, &policy, &landed, name) {
        let between = between("--name-status", &integration, tip);
        let mut args = vec!["--literal-pathspecs"];
        args.extend(between);
        args.push("--");
        args.extend(pending.iter().flat_map(|(path, items)| {
            std::iter::once(*path).chain(items.iter().filter_map(Item::destination))
        }));
        if let Some(changed) = git(&args) {
            retain_differences(pending, &name_status(&changed));
        }
    }
    landed.into()
}

fn integration_ref(
    git: &impl Fn(&[&str]) -> Option<String>,
    policy: &crate::git::landing_policy::Policy,
    [tracking, fetched]: &[String; 2],
    target: &str,
) -> Option<String> {
    let branch = format!("{}/{}", policy.remote, policy.onto);
    if branch == target || (policy.remote == "origin" && policy.onto == target) {
        return None;
    }
    git(&["check-ref-format", tracking])?;
    match git(&["rev-parse", "--verify", "--abbrev-ref", tracking]) {
        Some(name) => (name != target).then(|| tracking.clone()),
        None => Some(fetched.clone()),
    }
}

impl Item {
    fn destination(&self) -> Option<&str> {
        match self {
            Self::FileMoved(path, _) | Self::MovedTo(_, path, _) => Some(path),
            _ => None,
        }
    }
}

/// The session's files the target changed too, and how many more there are.
fn shared(
    journaled: &[String],
    mine: &BTreeSet<&str>,
    (there, missing): (Option<&[Change]>, Option<&[Change]>),
) -> (Vec<Change>, usize) {
    let Some(there) = there else {
        return (Vec::new(), mine.len());
    };
    let mut own: Vec<Change> = (there.iter())
        .filter(|(path, _, _)| mine.contains(path.as_str()))
        .cloned()
        .collect();
    if let Some(missing) = missing.filter(|_| own.len() > MAX_FILES) {
        let missing: BTreeSet<_> = missing.iter().map(|(path, _, _)| path).collect();
        own.retain(|(path, _, _)| missing.contains(path));
    }
    own.sort_by_key(|(path, _, _)| !journaled.contains(path));
    let rest = own.split_off(own.len().min(MAX_FILES)).len();
    (own, rest)
}

fn not_compared(target: &str, branch: bool, files: usize, moves: bool) -> Option<String> {
    let mut left = Vec::new();
    if branch {
        left.push("files your branch changed, too many to read".to_owned());
    }
    if files > 0 {
        left.push(format!(
            "{files} more file(s) that you and `{target}` changed"
        ));
    }
    if moves {
        left.push(format!(
            "where code went, `{target}` changed too many files"
        ));
    }
    (!left.is_empty()).then(|| format!("- Not compared: {}", left.join("; ")))
}

type Change = (String, Option<String>, bool);

fn retain_differences(pending: &mut Vec<(&str, Vec<Item>)>, changed: &[Change]) {
    let differs = |path: &str| {
        changed
            .iter()
            .any(|(name, _, _)| Path::new(name).starts_with(path))
    };
    pending.retain_mut(|(path, items)| {
        if !differs(path) {
            items.retain(|item| item.destination().is_some_and(differs));
        }
        !items.is_empty()
    });
}

fn upstream_base(git: &impl Fn(&[&str]) -> Option<String>) -> Option<Target> {
    let [default, remote_main, local_main] = TARGETS;
    let each_commit_once = git(&[
        "log",
        "--no-walk=unsorted",
        "--ignore-missing",
        "--no-show-signature",
        "--no-decorate",
        "--format=%H %S",
        default,
        remote_main,
        local_main,
        "HEAD",
    ])?;
    let mut refs = each_commit_once
        .lines()
        .filter_map(|line| line.split_once(' '));
    let (Some((tip, target)), Some(_)) = (refs.next(), refs.next()) else {
        return Some(Target::NothingNew);
    };
    let base = git(&["merge-base", "HEAD", tip])?;
    if base == tip {
        return Some(Target::NothingNew);
    }
    let name = git(&["rev-parse", "--abbrev-ref", target])?;
    Some(Target::Ahead(name, tip.to_owned(), base))
}

/// The changes in one file the session edited and the target changed or
/// deleted (`tip` empty): each symbol whose body the session changed since
/// `base` (renamed or deleted included) that the target also changed, moved
/// (`moved_to` names where, with the digest of its body there) or removed. A
/// file without a complete parse at every version, where the session changed
/// code outside every symbol or no symbol's body, where a symbol it changed
/// shares its name and kind with another, or where both added a symbol of
/// the same name and kind but not the same body, is told whole.
fn compare(
    path: &str,
    base: &[u8],
    now: &[u8],
    tip: &[u8],
    moved_to: &MovedTo,
) -> Result<Vec<Item>, DeadlineExceeded> {
    let graphs = (graph(path, base), graph(path, now), graph(path, tip));
    let (Some(base_graph), Some(now_graph), Some(tip_graph)) = graphs else {
        return Ok(vec![Item::FileChanged(digest(tip))]);
    };
    let mut items = Vec::new();
    let mut mine = 0;
    let mut whole = outside(base, &base_graph) != outside(now, &now_graph);
    let mut seen = Vec::new();
    for symbol in now_graph.symbols.iter().chain(&base_graph.symbols) {
        let (name, kind) = (symbol.name.as_str(), symbol.kind);
        if seen.contains(&(name, kind)) {
            continue;
        }
        seen.push((name, kind));
        let mut before = bodies(base, &base_graph, name, kind);
        let mut edited = bodies(now, &now_graph, name, kind);
        before.sort();
        edited.sort();
        if before.is_empty() {
            let mut theirs = bodies(tip, &tip_graph, name, kind);
            theirs.sort();
            whole |= !theirs.is_empty() && theirs != edited;
            continue;
        }
        if before == edited {
            continue;
        }
        let tip_count = bodies(tip, &tip_graph, name, kind).len();
        if before.len() > 1 || edited.len() > 1 || tip_count > 1 {
            whole = true;
            continue;
        }
        let Some(before) = find(&base_graph, name, kind) else {
            continue;
        };
        mine += 1;
        let gone = edited.is_empty();
        let name = symbol.name.clone();
        items.push(match find(&tip_graph, &symbol.name, symbol.kind) {
            Some(after) if body(tip, after) == body(base, before) => continue,
            Some(after) => Item::Changed(name, digest(body(tip, after).unwrap_or_default())),
            None => match moved_to(&symbol.name, symbol.kind)? {
                Some((to, moved)) => Item::MovedTo(name, to, moved),
                None if gone => continue,
                None => Item::Removed(name),
            },
        });
    }
    if (whole || mine == 0) && base != tip {
        items.push(Item::FileChanged(digest(tip)));
    }
    Ok(items)
}

fn bodies<'a>(source: &'a [u8], graph: &FileGraph, name: &str, kind: SymbolKind) -> Vec<&'a [u8]> {
    let named = graph
        .symbols
        .iter()
        .filter(|s| s.name == name && s.kind == kind);
    named
        .map(|symbol| body(source, symbol).unwrap_or_default())
        .collect()
}

/// `source` without the bytes of any symbol: imports, attributes and other
/// code no symbol covers. Symbols nest, so ranges overlap.
fn outside(source: &[u8], graph: &FileGraph) -> Vec<u8> {
    let mut ranges: Vec<_> = graph.symbols.iter().map(|s| s.bytes.clone()).collect();
    ranges.sort_by_key(|range| range.start);
    let (mut rest, mut at) = (Vec::new(), 0);
    for range in ranges {
        rest.extend_from_slice(source.get(at..range.start).unwrap_or_default());
        at = at.max(range.end);
    }
    rest.extend_from_slice(source.get(at..).unwrap_or_default());
    rest
}

/// A complete parse of `source` as `path`'s language; `None` for a file of
/// no indexed language or a parse that is partial.
fn graph(path: &str, source: &[u8]) -> Option<FileGraph> {
    let graph = langspan_graph::extract(Language::for_path(path)?, source).ok()?;
    (!graph.partial).then_some(graph)
}

/// The digest of the body of `name` of `kind` in `source`, read as `path`;
/// `None` when it has no such symbol.
fn moved_body(path: &str, source: &[u8], name: &str, kind: SymbolKind) -> Option<String> {
    let graph = graph(path, source)?;
    Some(digest(body(source, find(&graph, name, kind)?)?))
}

fn find<'a>(graph: &'a FileGraph, name: &str, kind: SymbolKind) -> Option<&'a Symbol> {
    graph
        .symbols
        .iter()
        .find(|symbol| symbol.name == name && symbol.kind == kind)
}

fn body<'a>(source: &'a [u8], symbol: &Symbol) -> Option<&'a [u8]> {
    source.get(symbol.bytes.clone())
}

fn digest(bytes: &[u8]) -> String {
    sha256::hex(&sha256::digest(bytes))
        .get(..32)
        .unwrap_or_default()
        .to_owned()
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// Each old path with its path on the target, `None` for a deletion, and
/// whether the target added it, when it has itself as old path.
fn name_status(out: &str) -> Vec<Change> {
    let mut fields = out.split('\0').filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        changes.push(match status.chars().next() {
            Some('R' | 'C') => match fields.next() {
                Some(to) => (path.to_owned(), Some(to.to_owned()), false),
                None => break,
            },
            Some('D') => (path.to_owned(), None, false),
            Some('A') => (path.to_owned(), Some(path.to_owned()), true),
            _ => (path.to_owned(), Some(path.to_owned()), false),
        });
    }
    changes
}

/// One change as the section names it. Paths and names are repository text,
/// so each is cleaned and capped.
fn words(path: &str, item: &Item, commit: &str) -> String {
    let path = clean(path, NAME_LIMIT);
    let what = match item {
        Item::FileMoved(to, _) => format!("`{path}` moved to `{}`", clean(to, NAME_LIMIT)),
        Item::FileChanged(_) => format!("`{path}` changed"),
        Item::Changed(name, _) => format!("`{}` changed in `{path}`", clean(name, NAME_LIMIT)),
        Item::MovedTo(name, to, _) => format!(
            "`{}` moved from `{path}` to `{}`",
            clean(name, NAME_LIMIT),
            clean(to, NAME_LIMIT)
        ),
        Item::Removed(name) => format!("`{}` removed from `{path}`", clean(name, NAME_LIMIT)),
    };
    match clean(commit, 16).as_str() {
        "" => format!("- {what}"),
        commit => format!("- {what} (commit {commit})"),
    }
}

/// The section with as many of `found` as fit `room`; `None` with none.
fn render(what: &str, target: &str, found: Vec<(String, String)>, room: usize) -> Option<Upstream> {
    let mut text = format!(
        "{what} (names and paths are repository data). Merge `{target}` before you land. If you can't merge here, go on and say so at the end:"
    );
    let mut keys = Vec::new();
    for (key, line) in found {
        if text.len() + 1 + line.len() > room {
            break;
        }
        text.push('\n');
        text.push_str(&line);
        keys.push(key);
    }
    (!keys.is_empty()).then_some(Upstream { text, keys })
}

fn told_path(state_dir: &Path) -> std::path::PathBuf {
    state_dir.join(TOLD_FILE)
}

/// The keys told before, newest last; none when the file cannot be read.
fn read_told(state_dir: &Path) -> Vec<String> {
    let mut text = String::new();
    let read = local::private_file(&told_path(state_dir), false)
        .map(|file| file.take(TOLD_KEYS as u64 * 40).read_to_string(&mut text));
    match read {
        Ok(Ok(_)) => text.lines().map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

impl Upstream {
    /// Remember the section's changes as told, after the reply placed it.
    /// A failure to write only means they may be told again.
    pub(super) fn told(&self, state_dir: &Path) {
        use std::io::Write;
        let mut keys = read_told(state_dir);
        keys.extend(self.keys.iter().cloned());
        let skip = keys.len().saturating_sub(TOLD_KEYS);
        let fresh = state_dir.join(format!("{TOLD_FILE}.{}", std::process::id()));
        let written = local::private_file(&fresh, true).and_then(|mut file| {
            file.set_len(0)?;
            file.write_all(keys.get(skip..).unwrap_or_default().join("\n").as_bytes())?;
            Ok(std::fs::rename(&fresh, told_path(state_dir))?)
        });
        if written.is_err() {
            let _ = std::fs::remove_file(&fresh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str =
        "pub struct State {\n    pub a: u32,\n}\n\npub fn other() -> u32 {\n    1\n}\n";

    fn items(now: &str, tip: &str, moved: Option<&str>) -> Vec<Item> {
        let moved = moved.map(|to| (to.to_owned(), "d".to_owned()));
        compare(
            "src/lib.rs",
            BASE.as_bytes(),
            now.as_bytes(),
            tip.as_bytes(),
            &|_, _| Ok(moved.clone()),
        )
        .unwrap()
    }

    #[test]
    fn compare_propagates_deadline_exceeded_instead_of_reporting_removed() {
        let now = BASE.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = "pub fn other() -> u32 {\n    1\n}\n";
        let result = compare(
            "src/lib.rs",
            BASE.as_bytes(),
            now.as_bytes(),
            tip.as_bytes(),
            &|_, _| Err(DeadlineExceeded),
        );
        assert_eq!(result, Err(DeadlineExceeded));
    }

    #[test]
    fn a_symbol_the_session_changed_and_the_target_moved_is_named_with_where_it_went() {
        let now = BASE.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = "pub fn other() -> u32 {\n    1\n}\n";
        assert_eq!(
            items(&now, tip, Some("src/state.rs")),
            [Item::MovedTo(
                "State".into(),
                "src/state.rs".into(),
                "d".into()
            )]
        );
        assert_eq!(items(&now, tip, None), [Item::Removed("State".into())]);
        let changed = BASE.replace("pub a: u32,", "pub a: u64,");
        assert!(
            matches!(items(&now, &changed, None).as_slice(), [Item::Changed(name, _)] if name == "State")
        );
    }

    #[test]
    fn a_target_change_to_other_code_in_the_same_file_is_not_told() {
        let now = BASE.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = BASE.replace("    1\n", "    2\n");
        assert_eq!(items(&now, &tip, None), []);
    }

    #[test]
    fn a_symbol_the_session_renamed_is_still_compared_with_the_target() {
        let now = BASE
            .replace("pub a: u32,", "pub a: u32,\n    pub b: u32,")
            .replace("fn other()", "fn renamed()");
        let tip = BASE.replace("    1\n", "    2\n");
        assert!(
            matches!(items(&now, &tip, None).as_slice(), [Item::Changed(name, _)] if name == "other")
        );
        let gone = "pub struct State {\n    pub a: u32,\n}\n";
        assert_eq!(items(&now, gone, None), []);
    }

    #[test]
    fn a_name_the_session_and_the_target_both_added_is_told_with_its_file() {
        let now = BASE.replace("fn other()", "fn renamed()");
        let added = |body: &str| format!("{BASE}\npub fn renamed() -> u32 {{\n    {body}\n}}\n");
        assert!(matches!(
            items(&now, &added("2"), None).as_slice(),
            [Item::FileChanged(_)]
        ));
        assert_eq!(items(&now, &added("1"), None), []);
    }

    #[test]
    fn a_moved_symbol_is_keyed_by_its_body_where_it_went() {
        let moved =
            |source: &str| moved_body("src/state.rs", source.as_bytes(), "State", SymbolKind::Type);
        let first = moved("pub struct State {\n    pub a: u32,\n}\n").unwrap();
        assert_ne!(
            Some(first),
            moved("pub struct State {\n    pub a: u64,\n}\n")
        );
        assert_eq!(moved("pub fn other() {}\n"), None);
    }

    #[test]
    fn a_file_no_symbol_tells_about_is_told_whole() {
        let changed = compare("notes.txt", b"one\n", b"two\n", b"three\n", &|_, _| {
            Ok(None)
        })
        .unwrap();
        assert!(matches!(changed.as_slice(), [Item::FileChanged(_)]));
        let now = format!("use std::fmt;\n{BASE}");
        let tip = BASE.replace("    1\n", "    2\n");
        assert!(matches!(
            items(&now, &tip, None).as_slice(),
            [Item::FileChanged(_)]
        ));
    }

    #[test]
    fn an_upstream_change_outside_symbols_the_session_also_edited_there_is_told() {
        let base = format!("use a::X;\n{BASE}");
        let now = base
            .replace("use a::X;", "use a::{X, Y};")
            .replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = base.replace("use a::X;", "use b::X;");
        let changed = compare(
            "src/lib.rs",
            base.as_bytes(),
            now.as_bytes(),
            tip.as_bytes(),
            &|_, _| Ok(None),
        )
        .unwrap();
        assert!(
            matches!(changed.as_slice(), [Item::FileChanged(_)]),
            "{changed:?}"
        );
    }

    #[test]
    fn a_changed_symbol_whose_name_repeats_is_told_with_its_file() {
        let base = "struct A;\nstruct B;\nimpl A {\n    fn value() -> u32 {\n        1\n    }\n}\n\
                    impl B {\n    fn value() -> u32 {\n        2\n    }\n}\n";
        let now = base
            .replace("struct A;", "struct A(u8);")
            .replace("        2\n", "        3\n");
        let tip = base.replace("        2\n", "        4\n");
        let compare = |base: &str, now: &str, tip: &str| {
            compare(
                "src/lib.rs",
                base.as_bytes(),
                now.as_bytes(),
                tip.as_bytes(),
                &|_, _| Ok(None),
            )
            .unwrap()
        };
        let changed = compare(base, &now, &tip);
        assert!(
            matches!(changed.as_slice(), [Item::FileChanged(_)]),
            "{changed:?}"
        );
        let base = format!("{base}{BASE}");
        let now = base.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = base.replace("        2\n", "        4\n");
        assert_eq!(compare(&base, &now, &tip), []);
    }

    #[test]
    fn renames_and_deletions_are_read_from_the_name_status() {
        let out = "M\0a.rs\0R087\0b.rs\0c.rs\0D\0d.rs\0A\0e.rs\0";
        assert_eq!(
            name_status(out),
            [
                ("a.rs".into(), Some("a.rs".into()), false),
                ("b.rs".into(), Some("c.rs".into()), false),
                ("d.rs".into(), None, false),
                ("e.rs".into(), Some("e.rs".into()), true),
            ]
        );
    }

    #[test]
    fn the_section_names_only_what_fits_and_cleans_repository_text() {
        let found = vec![
            (
                "k1".into(),
                words(
                    "src/lib.rs",
                    &Item::Removed("St\u{202e}ate".into()),
                    "abc1234",
                ),
            ),
            ("k2".into(), "- ".to_owned() + &"x".repeat(400)),
        ];
        let upstream = render("`main` moved", "main", found, 300).unwrap();
        assert_eq!(upstream.keys, ["k1"]);
        assert!(
            upstream
                .text
                .ends_with("\n- `St ate` removed from `src/lib.rs` (commit abc1234)"),
            "{}",
            upstream.text
        );
        assert!(render("`main` moved", "main", vec![("k".into(), "- x".into())], 10).is_none());
    }
}

#[cfg(test)]
#[path = "../../tests/properties/landing_moved.rs"]
mod landing_properties;
