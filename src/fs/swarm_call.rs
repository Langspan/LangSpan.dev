use super::local;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub(crate) enum Step {
    PreToolUse(Option<u64>),
    Admitted(u64),
    PostToolUse(u64),
    PreInvocation,
}

#[derive(Default, Serialize, Deserialize, PartialEq)]
enum Phase {
    Pending,
    Open,
    #[default]
    Retired,
}

#[derive(Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct Call {
    step: Option<u64>,
    phase: Phase,
}

impl Call {
    pub(crate) fn update(&mut self, event: Step) {
        match event {
            Step::PreToolUse(Some(step)) if Some(step) > self.step => {
                self.step = Some(step);
                self.phase = Phase::Pending;
            }
            Step::Admitted(step) if self.step == Some(step) && self.phase == Phase::Pending => {
                self.phase = Phase::Open;
            }
            Step::PostToolUse(step) if self.step == Some(step) => self.phase = Phase::Retired,
            Step::PreInvocation | Step::PreToolUse(None) => self.phase = Phase::Retired,
            _ => {}
        }
    }

    pub(crate) fn open(&self) -> Option<u64> {
        self.step.filter(|_| self.phase == Phase::Open)
    }
}

fn directory(state: &Path) -> PathBuf {
    state.join("swarm").join("calls")
}

fn path(state: &Path, swarm: &str, session: &str) -> PathBuf {
    directory(state).join(crate::ids::wire_id("call", &[swarm, session]))
}

fn read(path: &Path) -> Result<Call, crate::Error> {
    Ok(local::read_private(path, 256)?
        .map(|bytes| {
            serde_json::from_slice(&bytes).map_err(|error| {
                crate::text::newer_record(path, &error)
                    .map_or_else(|| crate::Error::from(error), crate::Error::from)
            })
        })
        .transpose()?
        .unwrap_or_default())
}

pub(crate) fn open(state: &Path, swarm: &str, session: &str) -> Result<Option<u64>, crate::Error> {
    Ok(read(&path(state, swarm, session))?.open())
}

pub(crate) fn record(
    state: &Path,
    swarm: &str,
    session: &str,
    event: Step,
) -> Result<(), crate::Error> {
    let path = path(state, swarm, session);
    local::private_directory(&directory(state))?;
    let lock = local::private_file(&path.with_extension("lock"), true)?;
    lock.try_lock().map_err(std::io::Error::from)?;
    let mut call = read(&path)?;
    call.update(event);
    local::replace_file(&path, &serde_json::to_vec(&call)?, false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_from_a_newer_build_is_refused_naming_the_file() {
        let state =
            std::env::temp_dir().join(format!("ls-swarm-call-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let file = path(&state, "s", "session");
        local::replace_private(
            &directory(&state),
            file.file_name().unwrap().to_str().unwrap(),
            br#"{"step":null,"phase":"FromTheFuture"}"#,
        )
        .unwrap();
        let (shown, unknown) = (file.display().to_string(), "FromTheFuture");
        assert_eq!(
            open(&state, "s", "session").unwrap_err().to_string(),
            format!(
                "{shown} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {shown} aside"
            )
        );
        std::fs::remove_dir_all(state).unwrap();
    }
}
