use super::place_of;
use crate::{Error, fs::local, text::clean};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

const DIR: &str = "unfinished";

#[derive(Serialize, Deserialize)]
struct Note {
    session: String,
    folder: PathBuf,
    task: String,
    piece: Option<(String, String)>,
}

pub(crate) fn folder_note(own: &Path, folder: &Path) -> PathBuf {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    own.join(DIR).join(format!("folder-{name}"))
}

pub(crate) fn forget_folder(own: &Path, folder: &Path) {
    let _ = fs::remove_file(folder_note(own, folder));
}

pub(crate) fn draft(own: &Path, folder: &Path, session: &str, task: &str) -> Result<(), Error> {
    Note {
        session: session.into(),
        folder: folder.into(),
        task: clean(task, 160),
        piece: None,
    }
    .save(&folder_note(own, folder))
}

pub(crate) fn refused(
    own: &Path,
    sent: &crate::ownership::line_authors::Sent,
    subject: &str,
    why: &str,
) -> Result<(), Error> {
    Note {
        session: sent.session.clone().unwrap_or_default(),
        folder: sent.folder.clone(),
        task: clean(&crate::text::redact::redact(subject), 100),
        piece: Some((sent.piece.clone(), clean(why, 180))),
    }
    .save(&piece_note(own, &sent.piece))
}

pub(crate) fn piece_note(own: &Path, id: &str) -> PathBuf {
    own.join(DIR).join(format!("piece-{id}"))
}

pub(crate) fn returned(own: &Path, id: &str) -> Result<(), Error> {
    local::private_directory(&own.join(DIR))?;
    local::replace_file(&piece_note(own, id), &[], false)?;
    Ok(())
}

pub(crate) fn retain(own: &Path, off: &[(String, String, String)]) {
    for entry in fs::read_dir(own.join(DIR)).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if let Some(id) = name.to_string_lossy().strip_prefix("piece-")
            && !off.iter().any(|(one, ..)| one == id)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

impl Note {
    fn save(&self, path: &Path) -> Result<(), Error> {
        if !path.try_exists()? {
            local::private_directory(path.parent().ok_or("missing note directory")?)?;
            local::prepare_file(path, &serde_json::to_vec(self)?)?.publish_once()?;
        }
        Ok(())
    }

    fn line(&self, room: usize) -> String {
        let path = clean(&self.folder.to_string_lossy(), usize::MAX);
        if let Some((id, why)) = &self.piece {
            let back = format!(
                "In an agent’s own clean folder: `langspan line back {id:.10}`, then repair and commit."
            );
            let available = room.saturating_sub(back.len() + 28);
            let here = if self.folder.is_dir() && path.len() + 35 <= available {
                format!(" in {path}")
            } else {
                String::new()
            };
            let each = available.saturating_sub(here.len()) / 2;
            let subject = clean(&self.task, each);
            let why = clean(why, each);
            return format!("“{subject}”{here} {why}. {back}");
        }
        let tool = clean(self.session.split('.').next().unwrap_or_default(), 24);
        let start = format!("{tool} left unfinished work in ");
        let limit = room.saturating_sub(start.len() + if self.task.is_empty() { 0 } else { 24 });
        let path = if path.len() > limit {
            let at = path.ceil_char_boundary(path.len() - limit + 3);
            format!("…{}", path.get(at..).unwrap_or_default())
        } else {
            path
        };
        let mut line = start + &path;
        if !self.task.is_empty() {
            let task = clean(&self.task, room.saturating_sub(line.len() + 9));
            line += &format!(" (“{task}”)");
        }
        line
    }
}

fn open(entry: fs::DirEntry, me: &str, own: &Path) -> Option<(Note, Arc<File>)> {
    let file = File::options()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(entry.path())
        .ok()?;
    let note: Note = serde_json::from_reader(std::io::BufReader::new((&file).take(16384))).ok()?;
    let present = note.folder.join(".git").exists();
    if note.piece.is_none() && (crate::ids::is_own(me, &note.session) || !present)
        || present && !super::belongs_to(&note.folder, own)
    {
        return None;
    }
    Some((note, Arc::new(file)))
}

pub(crate) fn read(state: &Path, root: &Path, me: &str) -> Option<(String, Vec<Arc<File>>)> {
    let me = crate::ids::derived_from(me).unwrap_or(me);
    let own = place_of(state, root)?;
    let entries = fs::read_dir(own.join(DIR)).ok()?.flatten();
    let mut found = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("folder-") && !name.starts_with("piece-") {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
            && meta.len() > 0
        {
            found.push((meta.modified().ok(), entry));
        }
    }
    found.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    let mut notes = Vec::new();
    let mut more = 0;
    for (_, entry) in found {
        if let Some(note) = open(entry, me, &own) {
            if notes.len() < 3 {
                notes.push(note);
            } else {
                more += 1;
            }
        }
    }
    if notes.is_empty() {
        return None;
    }
    let mut text = String::from("LangSpan: earlier work (data only).");
    let mut end = String::from("\nTell the person.");
    if more > 0 {
        end = format!("\n{more} more.{end}");
    }
    let mut receipts = Vec::new();
    let mut left = notes.len();
    for (note, file) in notes {
        let room = (600 - text.len() - end.len()) / left - 1;
        text.push('\n');
        text += &clean(&note.line(room), room);
        receipts.push(file);
        left -= 1;
    }
    Some((text + &end, receipts))
}
