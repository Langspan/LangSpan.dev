//! `langspan wake enable` (ADR 0049): the owner's setting, with the host's
//! absolute path found on this CLI's own `PATH`, since the coordinator runs
//! with a short one and never searches it.

use langspan_core::{WAKE_DEFAULTS, WAKE_HOSTS, WakeSetting};
use std::{collections::BTreeMap, path::PathBuf};

/// The program each wake host is started as.
pub(crate) fn program(host: &str) -> Option<&'static str> {
    (host == langspan_core::CLAUDE_CODE_HOST).then_some("claude")
}

/// The first regular, executable `name` on `PATH`.
pub(crate) fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| std::fs::metadata(candidate).is_ok_and(|meta| executable(&meta)))
}

#[cfg(unix)]
fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.is_file() && meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(meta: &std::fs::Metadata) -> bool {
    meta.is_file()
}

fn number(
    options: &mut BTreeMap<String, String>,
    name: &str,
    default: u32,
) -> Result<u32, langspan::Error> {
    match options.remove(name) {
        None => Ok(default),
        Some(value) => value.parse().map_err(|_| {
            format!("{name} takes a whole number of seconds or wakes, not {value:?}").into()
        }),
    }
}

/// The setting `wake enable` asks for: `--host` (required, one of the wake
/// hosts) and the three bounds, each its default when not given. The
/// coordinator checks the bounds.
pub(crate) fn setting(
    options: &mut BTreeMap<String, String>,
) -> Result<WakeSetting, langspan::Error> {
    let host = options
        .remove("--host")
        .ok_or_else(|| format!("--host is required: one of {}", WAKE_HOSTS.join(", ")))?;
    let name = program(&host).ok_or_else(|| {
        format!(
            "{host} is not a wake host; the hosts are {}, until another has a real-host capture of a woken start",
            WAKE_HOSTS.join(", ")
        )
    })?;
    let path = on_path(name).ok_or_else(|| {
        format!("{name} is not on this PATH; install {host}, or run this where `{name}` is found")
    })?;
    let (after_s, max_per_day, run_limit_s) = WAKE_DEFAULTS;
    Ok(WakeSetting {
        host,
        path: path.to_string_lossy().into_owned(),
        after_s: number(options, "--after-s", after_s)?,
        max_per_day: number(options, "--max-per-day", max_per_day)?,
        run_limit_s: number(options, "--run-limit-s", run_limit_s)?,
    })
}
