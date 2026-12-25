use super::local;
use crate::Error;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const STORE: &str = "state.sqlite3";
const NOTE: &str = "store-set-aside.json";
const PARTS_WITH_THE_STORE_FIRST: [&str; 3] = ["", "-wal", "-shm"];

#[derive(Serialize, Deserialize)]
struct SetAside {
    to: String,
    is_done: bool,
    #[serde(default)]
    does_not_fit: bool,
}

fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

pub(crate) fn set_aside_or_finish(
    directory: &Path,
    earlier_format: Option<i64>,
    does_not_fit: bool,
) -> Result<Option<PathBuf>, Error> {
    let store_is_there = is_there(&directory.join(STORE));
    let mut aside = match read(directory)? {
        Some(aside) if !aside.is_done && !store_is_there => aside,
        _ => {
            let Some(format) = earlier_format else {
                return Ok(None);
            };
            let to = free_name(directory, format);
            SetAside {
                to,
                is_done: false,
                does_not_fit,
            }
        }
    };
    aside.write(directory)?;
    aside.rename(directory)?;
    aside.is_done = true;
    aside.write(directory)?;
    Ok(Some(aside.place(directory)))
}

fn free_name(directory: &Path, format: i64) -> String {
    let first = format!("{STORE}.format-{format}");
    let more = (2_u64..).map(|n| format!("{first}.{n}"));
    let is_free = |name: &String| {
        !(PARTS_WITH_THE_STORE_FIRST.iter())
            .any(|part| is_there(&directory.join(format!("{name}{part}"))))
    };
    (std::iter::once(first.clone()).chain(more))
        .find(is_free)
        .unwrap_or(first)
}

fn read(directory: &Path) -> Result<Option<SetAside>, Error> {
    let note = directory.join(NOTE);
    let Some(bytes) = local::read_private(&note, 4096)? else {
        return Ok(None);
    };
    let aside = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} cannot be read: {error}", note.display()))?;
    Ok(Some(aside))
}

impl SetAside {
    fn place(&self, directory: &Path) -> PathBuf {
        directory.join(&self.to)
    }

    fn write(&self, directory: &Path) -> Result<(), Error> {
        local::replace_private(directory, NOTE, &serde_json::to_vec(self)?)
    }

    fn rename(&self, directory: &Path) -> Result<(), Error> {
        let moves = PARTS_WITH_THE_STORE_FIRST.map(|part| {
            let from = directory.join(format!("{STORE}{part}"));
            (from, directory.join(format!("{}{part}", self.to)))
        });
        let moves = || moves.iter().filter(|(from, _)| is_there(from));
        if let Some((from, to)) = moves().find(|(_, to)| is_there(to)) {
            return Err(format!(
                "{} is to move to {}, which is there already; move one of them away yourself",
                from.display(),
                to.display()
            )
            .into());
        }
        for (from, to) in moves() {
            local::check_existing_file(from)?;
            fs::rename(from, to)
                .map_err(|error| format!("move {} aside: {error}", from.display()))?;
        }
        Ok(())
    }
}

pub(crate) fn news(directory: &Path) -> Option<String> {
    let aside = read(directory).ok()?.filter(|aside| aside.is_done)?;
    let to = aside.place(directory);
    is_there(&to).then(|| {
        let place = crate::text::literal(to.display());
        if aside.does_not_fit {
            return format!(
                "LangSpan started a new history, because the events of the earlier one do not fit together. Nothing was deleted: it is in {place}, and daemon.log says why."
            );
        }
        format!(
            "This version of LangSpan started a new history, because it cannot read the one an earlier version kept; the old one is in {place}, and you can delete it."
        )
    })
}

pub(crate) fn news_was_seen(directory: &Path) {
    if matches!(read(directory), Ok(Some(aside)) if aside.is_done) {
        let _ = fs::remove_file(directory.join(NOTE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use rusqlite::Connection;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ls-aside-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            local::private_directory(&path).unwrap();
            Self(path)
        }
        fn killed_with_all_in_the_wal(name: &str, format: i64) -> Self {
            let (scratch, live) = (Self::new(name), Self::new(&format!("{name}-live")));
            let store = Connection::open(live.0.join(STORE)).unwrap();
            store
                .execute_batch(&format!(
                    "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
                     CREATE TABLE events (seq INTEGER PRIMARY KEY, event_json TEXT);
                     INSERT INTO events VALUES (1, 'kept'); PRAGMA user_version = {format};"
                ))
                .unwrap();
            for part in PARTS_WITH_THE_STORE_FIRST {
                let file = format!("{STORE}{part}");
                let bytes = fs::read(live.0.join(&file)).unwrap();
                local::replace_private(&scratch.0, &file, &bytes).unwrap();
            }
            scratch
        }

        fn names(&self) -> Vec<String> {
            let entries = fs::read_dir(&self.0).unwrap();
            let mut names: Vec<String> = entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        fn bytes(&self, name: &str) -> Vec<u8> {
            fs::read(self.0.join(name)).unwrap()
        }

        fn starts(&self) -> Result<Store, Error> {
            crate::daemon::open_store::open_or_set_aside(&self.0)
        }

        fn kept_in(&self, name: &str) -> String {
            let store = Connection::open(self.0.join(name)).unwrap();
            let kept = "SELECT event_json FROM events WHERE seq = 1";
            store.query_row(kept, [], |row| row.get(0)).unwrap()
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_store_of_an_earlier_format_is_kept_whole_and_a_new_one_starts() {
        for format in [1, 4, 8, 9, 10] {
            let scratch = Scratch::killed_with_all_in_the_wal("older", format);
            for settings in ["config.json", "landing-agreed"] {
                local::replace_private(&scratch.0, settings, b"theirs").unwrap();
            }
            let store = scratch.starts().unwrap();
            assert_eq!(store.state().generation(), 1, "a new history");
            drop(store);
            let to = format!("state.sqlite3.format-{format}");
            assert_eq!(scratch.kept_in(&to), "kept", "what only the -wal held");
            let news = news(&scratch.0).unwrap();
            assert!(news.contains(&to) && news.lines().count() == 1, "{news}");
            let does_not_fit = format >= crate::store::OLDEST_FORMAT;
            assert_eq!(news.contains("delete it"), !does_not_fit, "{news}");
            assert_eq!(news.contains("daemon.log says why"), does_not_fit);
            assert_eq!(scratch.starts().unwrap().state().generation(), 2);
            news_was_seen(&scratch.0);
            assert_eq!(super::news(&scratch.0), None);
            for settings in ["config.json", "landing-agreed"] {
                assert_eq!(scratch.bytes(settings), b"theirs");
            }
        }
    }

    #[test]
    fn a_newer_a_damaged_or_an_unmarked_store_is_refused_as_it_is() {
        let newer = Scratch::killed_with_all_in_the_wal("newer", 99);
        let unmarked = Scratch::killed_with_all_in_the_wal("unmarked", 0);
        let damaged = Scratch::new("damaged");
        local::replace_private(&damaged.0, STORE, &[7; 8192]).unwrap();
        for scratch in [&newer, &unmarked, &damaged] {
            let before = (scratch.names(), scratch.bytes(STORE));
            assert!(scratch.starts().is_err());
            assert_eq!((scratch.names(), scratch.bytes(STORE)), before);
            assert_eq!(news(&scratch.0), None);
        }
    }

    #[test]
    fn a_name_that_is_taken_even_by_a_part_is_left_alone() {
        let scratch = Scratch::killed_with_all_in_the_wal("taken", 4);
        for taken in ["state.sqlite3.format-4", "state.sqlite3.format-4.2-wal"] {
            local::replace_private(&scratch.0, taken, b"theirs").unwrap();
        }
        drop(scratch.starts().unwrap());
        assert_eq!(scratch.kept_in("state.sqlite3.format-4.3"), "kept");
        assert_eq!(scratch.bytes("state.sqlite3.format-4"), b"theirs");
        assert_eq!(scratch.bytes("state.sqlite3.format-4.2-wal"), b"theirs");
    }

    #[test]
    fn a_start_killed_between_the_renames_is_finished_by_the_next() {
        for moved in 0..=PARTS_WITH_THE_STORE_FIRST.len() {
            let scratch = Scratch::killed_with_all_in_the_wal("killed", 4);
            let to = "state.sqlite3.format-4".to_owned();
            let aside = SetAside {
                to,
                is_done: false,
                does_not_fit: false,
            };
            aside.write(&scratch.0).unwrap();
            for part in &PARTS_WITH_THE_STORE_FIRST[..moved] {
                let file = |name: &str| scratch.0.join(format!("{name}{part}"));
                fs::rename(file(STORE), file(&aside.to)).unwrap();
            }
            let _as_doctor_reads_it = crate::store::earlier_format(&scratch.0.join(STORE));
            let store = scratch.starts().unwrap();
            assert_eq!(store.state().generation(), 1, "after {moved} renames");
            drop(store);
            assert_eq!(scratch.kept_in(&aside.to), "kept", "after {moved} renames");
        }
    }

    #[test]
    fn a_store_that_is_there_again_after_a_killed_start_gets_a_name_of_its_own() {
        let scratch = Scratch::killed_with_all_in_the_wal("again", 4);
        let to = "state.sqlite3.format-4".to_owned();
        let aside = SetAside {
            to,
            is_done: false,
            does_not_fit: false,
        };
        aside.write(&scratch.0).unwrap();
        let first = Connection::open(scratch.0.join(STORE)).unwrap();
        first
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        drop(first);
        fs::rename(scratch.0.join(STORE), scratch.0.join(&aside.to)).unwrap();
        let again = Scratch::killed_with_all_in_the_wal("again-later", 4);
        for part in PARTS_WITH_THE_STORE_FIRST {
            let file = format!("{STORE}{part}");
            local::replace_private(&scratch.0, &file, &again.bytes(&file)).unwrap();
        }
        let whole = scratch.bytes(&aside.to);
        assert_eq!(scratch.starts().unwrap().state().generation(), 1);
        assert_eq!(scratch.bytes(&aside.to), whole);
        assert!(!is_there(&scratch.0.join(format!("{}-wal", aside.to))));
        assert_eq!(scratch.kept_in(&aside.to), "kept");
        assert_eq!(scratch.kept_in("state.sqlite3.format-4.2"), "kept");
    }

    #[test]
    fn a_rest_whose_place_is_taken_is_left_whole() {
        let scratch = Scratch::killed_with_all_in_the_wal("rest", 4);
        let to = "state.sqlite3.format-4".to_owned();
        let aside = SetAside {
            to,
            is_done: false,
            does_not_fit: false,
        };
        aside.write(&scratch.0).unwrap();
        fs::rename(scratch.0.join(STORE), scratch.0.join(&aside.to)).unwrap();
        local::replace_private(&scratch.0, "state.sqlite3.format-4-shm", b"theirs").unwrap();
        let before = scratch.names();
        let error = scratch.starts().err().unwrap().to_string();
        assert!(error.contains("move one of them away yourself"), "{error}");
        assert_eq!(scratch.names(), before);
    }
}
