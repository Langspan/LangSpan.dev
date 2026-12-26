//! Nothing deletes an agent's folder without asking here; what cannot be read is not safe.

use super::{
    line_authors::sent_from,
    own_folder::{GIVEN, PLAN, RETURNED, SETTLED, all_folders, below, own_place},
};
use crate::{
    Error,
    git::agents::{self, Agents, BUSY, SEEN},
    time::clock::UnixMs,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const CACHE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
pub(super) const IGNORED: [&str; 6] = [
    "ls-files",
    "-z",
    "-o",
    "-i",
    "--exclude-standard",
    "--directory",
];
const LEFT: &str = "refs/langspan/left";
const DAY: u64 = 24 * 60 * 60;

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

pub(crate) struct Left {
    pub(crate) unsaved: bool,
    pub(crate) files: bool,
    pub(crate) named: Vec<String>,
    pub(crate) logged: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Safe {
    OnMain,
    OnTheLineToo,
}

struct Commit {
    id: String,
    parents: String,
    piece: String,
}

fn commits(agents: &Agents, ids: &[String], how: &[&str]) -> Result<Vec<Commit>, Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let format = "--format=%H%x09%P%x09%(trailers:key=LangSpan-Piece,valueonly,separator=%x20)";
    let log = ["-c", "log.showSignature=false", "log", format, "--stdin"];
    let said = agents.seeing(&[&log, how].concat(), ids.join("\n") + "\n", soon())?;
    let read = |line: &str| {
        let mut parts = line.split('\t').map(str::to_owned);
        let (id, parents) = (parts.next()?, parts.next()?);
        let pieces = parts.next().unwrap_or_default();
        let piece = pieces.split(' ').next_back().filter(|one| !one.is_empty());
        let piece = piece.unwrap_or(&id).to_owned();
        Some(Commit { id, parents, piece })
    };
    Ok(said.lines().filter_map(read).collect())
}

pub(crate) fn left(agents: &Agents, safe: Safe) -> Result<Left, Error> {
    let noted = |file| fs::read_to_string(agents.ours.join(file)).unwrap_or_default();
    let was_never_finished = !agents.is_there() && !agents.ours.join(GIVEN).exists();
    let given = noted(if was_never_finished { SEEN } else { GIVEN });
    let settled = noted(SETTLED);
    let settled: BTreeSet<_> = settled.lines().collect();
    let state = agents.ours.ancestors().nth(3).ok_or("no state folder")?;
    let line = own_place(state, &agents.identity()?.common_dir);
    let sent = sent_from(&line, &agents.top)?;
    let is_sent = |id: &str| sent.iter().any(|(copy, own)| copy == id || own == id);
    let (pieces, tips): (Vec<&str>, Vec<&str>) = given.lines().partition(|one| is_sent(one));
    let first = tips
        .first()
        .ok_or("LangSpan does not know where this folder began")?;

    let line = ["rev-parse", "--verify", "--quiet", "refs/langspan/line^1"];
    let line = (safe == Safe::OnTheLineToo).then(|| agents.seeing(&line, String::new(), soon()));
    let line = line.and_then(Result::ok);
    let outlives = [
        "--branches",
        "--tags",
        "--remotes",
        "--glob=refs/langspan/land",
    ];
    let outlives: Vec<_> = outlives.into_iter().chain(line.as_deref()).collect();
    let elsewhere = [&["--not"], &*outlives].concat();
    let not = |id: &&str| format!("^{id}");
    let not_ours: Vec<_> = tips.iter().map(not).collect();

    let there = commits(agents, &[not(first)], &outlives)?;
    let there: BTreeSet<_> = there
        .into_iter()
        .flat_map(|one| [one.id, one.piece])
        .collect();
    let copies: Vec<_> = sent.iter().map(|(copy, _)| copy.clone()).collect();
    let copies = commits(agents, &copies, &["--no-walk=unsorted", "--ignore-missing"])?;
    let copies: BTreeMap<_, _> = copies.into_iter().map(|one| (one.id, one.piece)).collect();
    let is_there = |copy: &str| {
        let piece = copies.get(copy).is_some_and(|piece| there.contains(piece));
        piece || there.contains(copy) || settled.contains(copy)
    };
    let landed = |own: &str| {
        let mut all = sent.iter().filter(|(_, of)| of == own);
        settled.contains(own) || all.any(|(copy, _)| is_there(copy))
    };

    let (names, logs) = agents.known(soon())?;
    let all: Vec<_> = names.iter().chain(&not_ours).cloned().collect();
    let made = commits(agents, &all, &elsewhere)?
        .into_iter()
        .map(|one| one.id);
    let made = made.chain(pieces.iter().map(|&own| own.to_owned()));
    let mut named: BTreeSet<_> = made.filter(|own| !landed(own)).collect();
    named.extend(agents.only_here(&names, soon())?);

    let not_named = names.iter().map(|id| format!("^{id}"));
    let all: Vec<_> = logs.into_iter().chain(not_named).chain(not_ours).collect();
    let how = [&["--ignore-missing"], &*elsewhere].concat();
    let mut logged = commits(agents, &all, &how)?;
    logged.retain(|one| !landed(&one.id));
    let dropped = settled.iter().filter(|id| !there.contains(**id));
    let dropped: Vec<_> = dropped.map(|id| (*id).to_owned()).collect();
    let dropped = commits(
        agents,
        &dropped,
        &["--no-walk=unsorted", "--ignore-missing"],
    )?;
    let below: BTreeSet<_> = logged
        .iter()
        .flat_map(|one| one.parents.split(' '))
        .collect();
    let logged = logged.iter().filter(|one| !below.contains(&*one.id));
    let there = agents.is_there();
    let unsaved = there && unsaved_files(agents)?;
    Ok(Left {
        unsaved,
        files: unsaved || there && still_busy(agents)?,
        named: named.into_iter().collect(),
        logged: logged.chain(&dropped).map(|one| one.id.clone()).collect(),
    })
}

pub(super) const OVERLOOKED: [&str; 3] = ["ls-files", "-v", "-z"];

pub(super) fn is_overlooked(top: &Path, all: &[u8]) -> bool {
    all.split(|byte| *byte == 0).any(|line| match line {
        [b'S', b' ', file @ ..] => {
            let file = std::str::from_utf8(file).map(|file| top.join(file));
            !file.is_ok_and(|file| file.symlink_metadata().is_err())
        }
        [tag, ..] => tag.is_ascii_lowercase(),
        [] => false,
    })
}

pub(crate) fn has_files(agents: &Agents) -> Result<bool, Error> {
    Ok(still_busy(agents)? || unsaved_files(agents)?)
}

pub(crate) fn unsaved_files(agents: &Agents) -> Result<bool, Error> {
    let status = ["status", "--porcelain", "--untracked-files=all"];
    Ok(!agents.looks(&status, soon())?.is_empty())
}

fn still_busy(agents: &Agents) -> Result<bool, Error> {
    let overlooked = agents.looks(&OVERLOOKED, soon())?;
    let more = ["worktrees", "modules"];
    Ok(agents.ours.join(PLAN).exists()
        || fs::read_to_string(agents.ours.join(RETURNED)).is_ok_and(|ids| !ids.is_empty())
        || BUSY.into_iter().chain(more).any(|name| agents.has(name))
        || is_overlooked(&agents.top, &overlooked))
}

pub(crate) fn save(agents: &Agents, ids: &[String]) -> Result<(), Error> {
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    let below = format!("{LEFT}/{}", today());
    Ok(agents.bring(&ids, &below, soon())?)
}

fn today() -> u64 {
    UnixMs::now().as_millis() / 1000 / DAY
}

pub(crate) fn let_go(agents: &Agents, days: Option<u32>) -> Result<(), Error> {
    let is_old = |name: &str| {
        let day = name.strip_prefix(LEFT)?.split('/').nth(1)?;
        let day = day.parse::<u64>().ok()?;
        Some(day + u64::from(days?) < today())
    };
    let ask = ["for-each-ref", "--format=%(refname)", &agents.held(), LEFT];
    let refs = agents.seeing(&ask, String::new(), soon())?;
    let goes = |name: &&str| !name.starts_with(LEFT) || is_old(name) == Some(true);
    let refs = refs
        .lines()
        .filter(goes)
        .map(|name| format!("delete {name}\n"));
    agents.seeing(&["update-ref", "--stdin"], refs.collect(), soon())?;
    Ok(agents.forget()?)
}

/// Whether nobody can lose a file there any more. One that was moved away to go comes back first.
fn is_gone(folder: &Path) -> bool {
    let given = agents::ours_of(folder).map(|ours| ours.join(GIVEN));
    if let (Some(going), true) = (agents::hidden(folder), given.is_some_and(|at| at.exists())) {
        let _ = put_back(&going, folder);
    }
    folder.symlink_metadata().is_err()
}

pub(crate) fn put_back(going: &Path, folder: &Path) -> std::io::Result<()> {
    match folder.symlink_metadata().is_err() && going.exists() {
        true => fs::rename(going, folder),
        false => Ok(()),
    }
}

pub(crate) fn let_all_go(state_dir: &Path) -> Result<(), Error> {
    let mut proven = Vec::new();
    for folder in all_folders(state_dir) {
        let look = || -> Result<_, Error> {
            let agents = agents::known_as(&folder)?;
            let left = left(&agents, Safe::OnTheLineToo)?;
            Ok((agents, left))
        };
        let is_gone = is_gone(&folder);
        let (agents, left) = match look() {
            Err(_) if is_gone => continue,
            looked => looked?,
        };
        if !is_gone && (left.files || !left.named.is_empty()) {
            return Err(format!("{} has work again that is not on main", folder.display()).into());
        }
        proven.push((agents, [left.named, left.logged].concat()));
    }
    for (agents, ids) in proven {
        save(&agents, &ids)?;
        let_go(&agents, None)?;
    }
    Ok(())
}

/// Put aside, let go by a purge that then stopped, or a file beside the folders.
pub(crate) fn without_notes(state_dir: &Path) -> Vec<PathBuf> {
    let kinds = [agents::FOLDERS, agents::CODEX_FOLDERS].map(|kind| state_dir.join(kind));
    let all = kinds.iter().flat_map(|kind| below(kind));
    let all = all.flat_map(|one| fs::read_dir(one).into_iter().flatten());
    let all = all.filter_map(|one| Some(one.ok()?.path()));
    let all = all.filter(|one| !one.ends_with(".DS_Store"));
    let known = all_folders(state_dir);
    let is_strange = |one: &PathBuf| {
        let is_empty = fs::read_dir(one).is_ok_and(|mut all| all.next().is_none());
        !is_empty && !known.contains(one) && !agents::is_from_0_71(one)
    };
    all.filter(is_strange).collect()
}

pub(crate) fn unfinished(folders: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let is_nothing = |folder: &PathBuf| -> Result<bool, Error> {
        let agents = agents::known_as(folder)?;
        let left = left(&agents, Safe::OnTheLineToo)?;
        Ok(!left.files && left.named.is_empty() && !outside_git(&agents)?.1)
    };
    let folders = folders.into_iter();
    folders
        .filter(|folder| !is_gone(folder) && !is_nothing(folder).unwrap_or(false))
        .collect()
}

fn is_cache(place: &Path) -> bool {
    let is_dir = place.symlink_metadata().is_ok_and(|place| place.is_dir());
    let tag = || fs::read(place.join("CACHEDIR.TAG")).unwrap_or_default();
    is_dir && (place.ends_with("node_modules") || tag().starts_with(CACHE))
}

fn is_the_persons(person: &Path, folder: &Path, file: &Path) -> bool {
    let same = || {
        let theirs = person.join(file.strip_prefix(folder).ok()?);
        let regular = |file: &Path| file.symlink_metadata().ok().filter(|file| file.is_file());
        let same = regular(&theirs)?.len() == regular(file)?.len();
        Some(same && fs::read(theirs).ok()? == fs::read(file).ok()?)
    };
    same().unwrap_or(false)
}

fn holds_files(place: &Path, is_known: &dyn Fn(&Path) -> bool) -> bool {
    if !place.symlink_metadata().is_ok_and(|place| place.is_dir()) {
        return !is_known(place);
    }
    fs::read_dir(place).map_or(true, |mut all| {
        all.any(|one| {
            one.is_ok_and(|one| !is_cache(&one.path()) && holds_files(&one.path(), is_known))
        })
    })
}

pub(crate) fn outside_git(agents: &Agents) -> Result<(Vec<PathBuf>, bool), Error> {
    let (folder, common) = (&agents.top, agents.identity()?.common_dir);
    let all = String::from_utf8(agents.looks(&IGNORED, soon())?)?;
    let person = common.parent().ok_or("a repository without a checkout")?;
    Ok(only_here(person, folder, &all))
}

pub(super) fn only_here(person: &Path, folder: &Path, all: &str) -> (Vec<PathBuf>, bool) {
    let all = all.split_terminator('\0').map(|one| folder.join(one));
    let (caches, others): (Vec<_>, Vec<_>) = all.partition(|place| is_cache(place));
    let known = |file: &Path| is_the_persons(person, folder, file);
    let mut others = others.iter();
    (caches, others.any(|place| holds_files(place, &known)))
}
