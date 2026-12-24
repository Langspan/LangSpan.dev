use std::{env::VarError, ffi::OsString, time::Duration};

pub(crate) fn var_os(name: &str) -> Option<OsString> {
    if cfg!(debug_assertions) {
        std::env::var_os(name)
    } else {
        None
    }
}

pub(crate) fn var(name: &str) -> Result<String, VarError> {
    var_os(name)
        .ok_or(VarError::NotPresent)?
        .into_string()
        .map_err(VarError::NotUnicode)
}

/// `real`, or for tests the milliseconds in `name` when they are fewer.
pub(crate) fn at_most(name: &str, real: Duration) -> Duration {
    var(name)
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map_or(real, |ms| Duration::from_millis(ms).min(real))
}
