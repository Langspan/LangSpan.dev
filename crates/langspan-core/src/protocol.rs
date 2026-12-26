use crate::{Command, Outcome};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u16 = 12;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub request_id: String,
    pub command: Command,
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub chained: bool,
}

impl Request {
    pub fn new(request_id: impl Into<String>, command: Command) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            command,
            chained: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Response {
    pub version: u16,
    pub request_id: String,
    pub replayed: bool,
    pub generation: u64,
    pub lease_valid: Option<bool>,
    pub outcome: Outcome,
}
