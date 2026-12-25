use crate::{Error, git::agents};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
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
