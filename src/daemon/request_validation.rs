use crate::protocol::{self, Capabilities};
use langspan_core::{Command, ErrorCode, validate_request_id};

pub(super) fn validate(
    version: u16,
    granted: Capabilities,
    id: &str,
    command: &Command,
) -> Result<(), (String, String)> {
    if !protocol::answers(version) {
        return Err((
            ErrorCode::UnsupportedVersion.into(),
            super::unix::unsupported_version(),
        ));
    }
    if matches!(command, Command::StateSummary { .. }) && !protocol::fits_with(granted, command) {
        return Err((
            ErrorCode::InvalidRequest.into(),
            "state_summary capability required".into(),
        ));
    }
    validate_request_id(id).map_err(|e| (e.code, e.message))
}
