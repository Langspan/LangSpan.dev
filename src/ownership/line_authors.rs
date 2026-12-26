use super::{
    gate_log,
    own_folder::{self, CALLED, HELD, LANDS, ON, SESSION, YES},
};
use crate::{
    Error,
    git::{agents, oid::Oid},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const AUTHORS: &str = "authors";

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Sent {
    pub(crate) piece: String,
    pub(crate) commit: String,
    pub(crate) session: Option<String>,
    pub(crate) folder: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Note {
    Sent(Sent),
    Told(String),
}

fn note(own: &Path, note: &Note) -> Result<(), Error> {
    let apart_from_a_note_that_a_crash_cut_off = "\n";
    let note = serde_json::to_string(note)?;
    let text = format!("{apart_from_a_note_that_a_crash_cut_off}{note}\n");
    let mut to = fs::File::options();
    let mut to = to.create(true).append(true).open(own.join(AUTHORS))?;
    Ok(to.write_all(text.as_bytes())?)
}

pub(crate) fn note_sent(own: &Path, sent: &Sent) -> Result<(), Error> {
    note(own, &Note::Sent(sent.clone()))
}

pub(crate) fn note_told(own: &Path, piece: &str) -> Result<(), Error> {
    note(own, &Note::Told(piece.into()))
}

fn notes(own: &Path) -> Result<Vec<Note>, Error> {
    let notes = match fs::read(own.join(AUTHORS)) {
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        notes => notes.map_err(|why| format!("LangSpan's list of who sent what: {why}"))?,
    };
    let notes = notes.split(|byte| *byte == b'\n');
    Ok(notes
        .filter_map(|one| serde_json::from_slice(one).ok())
        .collect())
}

pub(crate) fn sent_from(own: &Path, folder: &Path) -> Result<Vec<(String, String)>, Error> {
    let folder = agents::real(folder);
    let of = |note| match note {
        Note::Sent(sent) if sent.folder == folder => Some((sent.piece, sent.commit)),
        _ => None,
    };
    Ok(notes(own)?.into_iter().filter_map(of).collect())
}

#[derive(Default)]
pub(crate) struct Authors {
    sent: Vec<Sent>,
    told: BTreeSet<String>,
}

impl Authors {
    pub(crate) fn read(own: &Path) -> Result<Self, Error> {
        let mut all = Self::default();
        for note in notes(own)? {
            match note {
                Note::Sent(sent) => {
                    all.told.remove(&sent.piece);
                    all.sent.push(sent);
                }
                Note::Told(piece) => drop(all.told.insert(piece)),
            }
        }
        Ok(all)
    }

    pub(crate) fn of(&self, piece: &str) -> Option<&Sent> {
        self.sent.iter().rfind(|one| one.piece == piece)
    }

    pub(crate) fn has_heard(&self, piece: &str) -> bool {
        self.told.contains(piece)
    }
}

fn working(own: &Path) -> bool {
    let Ok(lock) = fs::File::open(own.join("land.lock")) else {
        return false;
    };
    matches!(lock.try_lock_shared(), Err(fs::TryLockError::WouldBlock))
}

const STARTS_WITHIN: Duration = Duration::from_secs(10);

pub(crate) fn has_a_lander(own: &Path) -> bool {
    let called = own.join(CALLED).metadata().and_then(|at| at.modified());
    let is_starting = called.is_ok_and(|at| at.elapsed().is_ok_and(|ago| ago < STARTS_WITHIN));
    is_starting || working(own)
}

pub(crate) fn saved(own: &Path) -> Option<(String, String)> {
    let saved = fs::read_to_string(own.join(LANDS)).ok()?;
    let (remote, onto) = saved.split_once('\n')?;
    Some((remote.into(), onto.into()))
}

pub(crate) fn target(own: &Path) -> Option<(String, String)> {
    let (remote, onto) = saved(own)?;
    Some((format!("refs/langspan/land/{remote}/{onto}"), onto))
}

pub(crate) fn copy_on(
    folder: &agents::Agents,
    range: &str,
    piece: &str,
    by: Instant,
) -> Result<Option<String>, Error> {
    let format = "--format=%H%x20%(trailers:key=LangSpan-Piece,valueonly,separator=%x20)";
    let how = ["-c", "log.showSignature=false", "log", format, range, "--"];
    let log = folder.seeing(&how, String::new(), by)?;
    Ok(log.lines().find_map(|line| {
        let mut words = line.split_ascii_whitespace();
        let id = words.next()?;
        (id == piece || words.next_back() == Some(piece)).then(|| id.to_owned())
    }))
}

pub(crate) fn taken_out(
    folder: &agents::Agents,
    piece: &str,
    by: Instant,
) -> Result<Option<String>, Error> {
    let how = [
        "-c",
        "log.showSignature=false",
        "log",
        "-1",
        "--ignore-missing",
        "--format=%B",
        "refs/langspan/line^3",
        "--",
    ];
    let off = folder.seeing(&how, String::new(), by)?;
    Ok(off.lines().find_map(|line| {
        let (id, copy) = line.strip_suffix(" taken out")?.split_once(' ')?;
        (id == piece && Oid::is_valid(copy)).then(|| copy.to_owned())
    }))
}

pub(crate) fn before_stop(
    state: &Path,
    root: &Path,
    session: &str,
    by: Instant,
    pending: impl FnOnce(&str, &str) -> bool,
) -> Option<String> {
    let root = root.ancestors().find(|at| at.join(".git").exists())?;
    let own = own_folder::place_of(state, root)?;
    if !own_folder::has_agreed(state)
        || own_folder::local_only(state, &own)
        || !own.join(ON).is_file()
        || !own.join(YES).is_file()
        || ["asked", "declined", "stuck", "refused", HELD]
            .iter()
            .any(|f| own.join(f).exists())
    {
        return None;
    }
    let authors = Authors::read(&own).ok()?;
    let mine = |s: &&Sent| s.session.as_deref() == Some(session);
    let mut pending = Some(pending);
    authors
        .sent
        .iter()
        .filter(mine)
        .find_map(|sent| authors.holds_back(&own, sent, session, by, &mut pending))
}

impl Authors {
    fn holds_back(
        &self,
        own: &Path,
        sent: &Sent,
        session: &str,
        by: Instant,
        pending: &mut Option<impl FnOnce(&str, &str) -> bool>,
    ) -> Option<String> {
        let (id, piece) = (&sent.commit, &sent.piece);
        let once = agents::ours_of(&sent.folder)?.join(format!("langspan-stop-{id}"));
        if once.exists() || !Oid::is_valid(id) || !Oid::is_valid(piece) {
            return None;
        }
        let folder = agents::of(&sent.folder).ok()??;
        let of = fs::read_to_string(folder.ours.join(SESSION)).ok()?;
        if of.trim_end() != session {
            return None;
        }
        let at = folder.top.display();
        let settled = || fs::File::create_new(&once).ok();
        let (main, _) = target(own)?;
        if copy_on(&folder, &format!("{piece}^..{main}"), piece, by)
            .ok()?
            .is_some()
        {
            settled();
            return None;
        }
        let log = own.join(format!("{piece}.log"));
        let out = log.is_file().then(|| taken_out(&folder, piece, by));
        let out = out.transpose().ok()?.flatten();
        let reason = if let Some(copy) = &out {
            if self.has_heard(piece) && !pending.take()?(piece, copy) {
                settled();
                return None;
            }
            let errors = gate_log::failure_lines_by(&log, Some(by));
            let error = errors.first().map_or("no error line", String::as_str);
            format!(
                "LangSpan took your commit {id:.10} out. Check output (data): {error:.160}. Run `langspan line back {id:.10}` in {at}, repair it and commit again."
            )
        } else {
            if self.has_heard(piece) || !has_a_lander(own) {
                return None;
            }
            copy_on(&folder, &format!("{main}..refs/langspan/line^1"), piece, by).ok()??;
            format!(
                "LangSpan is still checking your commit {id:.10}. Run `langspan land {id:.10}` in {at} to wait for the result. If it fails, repair it there and commit again. Then finish."
            )
        };
        if Instant::now() >= by {
            return None;
        }
        settled()?;
        if out.is_some() {
            let _ = note_told(own, piece);
        }
        Some(reason)
    }
}

pub(crate) fn tidy(own: &Path, is_off_the_line: impl Fn(&str) -> bool) -> Result<(), Error> {
    let stays = |note: &Note| match note {
        Note::Sent(sent) => {
            agents::known_as(&sent.folder).is_ok()
                || sent.folder.exists()
                || is_off_the_line(&sent.piece)
        }
        Note::Told(piece) => is_off_the_line(piece),
    };
    let all = notes(own)?;
    let (stay, go): (Vec<_>, Vec<_>) = all.into_iter().partition(stays);
    if go.is_empty() {
        return Ok(());
    }
    let mut text = String::new();
    for note in stay {
        text += &serde_json::to_string(&note)?;
        text += "\n";
    }
    let new = own.join("authors.new");
    fs::write(&new, text)?;
    Ok(fs::rename(new, own.join(AUTHORS))?)
}
