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
