use crate::{Command, Outcome};
use serde::{Deserialize, Serialize};

/// The version changes only for a breaking change: a field removed or
/// redefined. The coordinator answers no other.
pub const PROTOCOL_VERSION: u16 = 10;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub request_id: String,
    pub command: Command,
    /// Give each event of a page its link in the log's chain (ADR 0043,
    /// "The audit log"). A page then holds fewer events.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub chained: bool,
}

impl Request {
    /// A request at the current protocol version. Build every request through
    /// this, so a new field is added here and not at each call site.
    pub fn new(request_id: impl Into<String>, command: Command) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            command,
            chained: false,
        }
    }
}

/// An answer. A client ignores the fields it does not know in a response, its
/// outcome and the objects only responses carry (ADR 0015).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Response {
    pub version: u16,
    pub request_id: String,
    pub replayed: bool,
    pub generation: u64,
    pub lease_valid: Option<bool>,
    pub outcome: Outcome,
}
