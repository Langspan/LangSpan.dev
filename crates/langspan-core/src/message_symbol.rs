//! A message addressed to the sessions working on a name (roadmap E4): the
//! recipient it becomes. The daemon fills in the files its index finds the
//! name in before the core decides; the core only holds and checks them.

use crate::{
    CoreError, Recipient, State,
    anchors::validate_symbol,
    validate::{error, normalized_paths},
};
use serde::{Deserialize, Serialize};

/// A message addressed to the sessions working on a name. A client gives
/// `name`; the daemon fills `files` from its index before the core decides.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ToSymbol {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

impl ToSymbol {
    /// The most files a message to a name is held for.
    pub const MAX_FILES: usize = 32;

    /// What a client sends: the name alone.
    pub fn named(name: String) -> Self {
        Self {
            name,
            files: Vec::new(),
        }
    }

    /// The paths recipient this becomes, held for the briefing horizon.
    pub(crate) fn recipient(&self, state: &State, now_ms: u64) -> Result<Recipient, CoreError> {
        validate_symbol(&self.name)?;
        if self.files.len() > Self::MAX_FILES {
            return Err(error(
                "invalid_message",
                "A message to a name is held for at most 32 files",
            ));
        }
        Ok(Recipient::Paths {
            paths: normalized_paths(&self.files)?,
            at_ms: now_ms,
            generation: state.generation,
            symbol: Some(self.name.clone()),
        })
    }
}
