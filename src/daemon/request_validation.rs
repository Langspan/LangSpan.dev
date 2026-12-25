use crate::protocol::PROTOCOL_VERSION;
use langspan_core::{ErrorCode, validate_request_id};

pub(super) fn validate(version: u16, id: &str) -> Result<(), (String, String)> {
    if version != PROTOCOL_VERSION {
        return Err((
            ErrorCode::UnsupportedVersion.into(),
            super::unix::unsupported_version(version),
        ));
    }
    validate_request_id(id).map_err(|e| (e.code, e.message))
}
