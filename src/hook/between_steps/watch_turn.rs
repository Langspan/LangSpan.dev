use crate::{Error, fs::local, ids::wire_id, process::bounded::poll_until};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Deserialize, Serialize, PartialEq, Eq)]
enum Boundary {
    Prompt(String),
    Stop(String),
}

fn directory(state: &Path, host: &str) -> Result<PathBuf, Error> {
    local::private_directory(state)?;
    let watchers = state.join("watchers");
    local::private_directory(&watchers)?;
    let dir = watchers.join(wire_id("session", &[host]));
    local::private_directory(&dir)?;
    Ok(dir)
}

pub(crate) fn record(
    state: &Path,
    host: &str,
    opened: bool,
    id: Option<&str>,
) -> Result<(), Error> {
    if opened && id.is_none() {
        return Ok(());
    }
    let dir = directory(state, host)?;
    let token = id.map(str::to_owned).unwrap_or_else(instance);
    let mark = if opened {
        Boundary::Prompt(token)
    } else {
        Boundary::Stop(token)
    };
    mark.write(&dir)
}

impl Boundary {
    fn write(&self, dir: &Path) -> Result<(), Error> {
        Ok(local::replace_file(
            &dir.join("turn"),
            &serde_json::to_vec(self)?,
            false,
        )?)
    }
}

pub(crate) fn instance() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}:{nanos}", std::process::id())
}

fn boundary(dir: &Path) -> Result<Option<Boundary>, Error> {
    let path = dir.join("turn");
    local::read_private(&path, 128)?
        .map(|bytes| {
            serde_json::from_slice(&bytes).map_err(|error| {
                crate::text::newer_record(&path, &error)
                    .map_or_else(|| Error::from(error), Error::from)
            })
        })
        .transpose()
}

pub(crate) struct WatchTurn {
    dir: PathBuf,
    mark: Option<Boundary>,
    _owner: File,
}

impl WatchTurn {
    pub(crate) fn acquire(
        state: &Path,
        host: &str,
        id: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Self>, Error> {
        let dir = directory(state, host)?;
        let mark = if id.is_none() {
            let own = Boundary::Prompt(instance());
            own.write(&dir)?;
            Some(own)
        } else {
            boundary(&dir)?
        };
        if matches!(&mark, Some(Boundary::Stop(stopped)) if Some(stopped.as_str()) == id) {
            return Ok(None);
        }
        let owner = local::private_file(&dir.join("poll.lock"), true)?;
        let polling = dir.join("polling");
        let acquired = poll_until(deadline, Duration::from_millis(40), || {
            match owner.try_lock() {
                Ok(()) => Ok(Some(true)),
                Err(TryLockError::WouldBlock) => {
                    if id.is_none() && boundary(&dir).map_err(io::Error::other)? != mark {
                        return Ok(Some(false));
                    }
                    let current = local::read_private(&polling, 128).map_err(io::Error::other)?;
                    let duplicate = id.is_some_and(|id| Some(id.as_bytes()) == current.as_deref());
                    Ok(duplicate.then_some(false))
                }
                Err(TryLockError::Error(e)) => Err(e),
            }
        })?;
        if acquired != Some(true) {
            return Ok(None);
        }
        local::replace_file(&polling, id.unwrap_or("").as_bytes(), false)?;
        Ok(Some(Self {
            dir,
            mark,
            _owner: owner,
        }))
    }

    pub(crate) fn open(&mut self, id: Option<&str>) -> Result<bool, Error> {
        let current = boundary(&self.dir)?;
        if current != self.mark {
            let own_prompt =
                matches!(&current, Some(Boundary::Prompt(prompt)) if Some(prompt.as_str()) == id);
            if !own_prompt {
                return Ok(false);
            }
            self.mark = current;
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "../../../tests/properties/terminal/watch.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_mark_from_a_newer_build_is_refused_naming_the_file() {
        let state = std::env::temp_dir().join(format!("ls-turn-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let dir = directory(&state, "host").unwrap();
        local::replace_private(&dir, "turn", br#"{"FromTheFuture":"x"}"#).unwrap();
        let (shown, unknown) = (dir.join("turn").display().to_string(), "FromTheFuture");
        assert_eq!(
            boundary(&dir).err().unwrap().to_string(),
            format!(
                "{shown} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {shown} aside"
            )
        );
        std::fs::remove_dir_all(state).unwrap();
    }
}
