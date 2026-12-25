use crate::process::bounded::{Capture, run_configured};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const FIRST_START: Duration = Duration::from_secs(60);

pub(crate) fn shared(directory: &Path, name: &str, text: &str) -> Result<PathBuf, crate::Error> {
    let path = directory.join(name);
    if !fs::read_to_string(&path).is_ok_and(|there| there == text) {
        let part = path.with_extension(format!("langspan-{}", std::process::id()));
        let _ = fs::remove_file(&part);
        fs::write(&part, text)?;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o500))?;
        fs::rename(&part, &path)?;
        let (until, none) = (Instant::now() + FIRST_START, Capture::Prefix(0));
        let _ = run_configured(&path, until, none, none, |first| {
            first.current_dir("/");
        });
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_program_is_written_and_started_once() {
        let state = std::env::temp_dir().join(format!("ls-program-{}", std::process::id()));
        let started = state.join("started");
        let text = format!("#!/bin/sh\necho $# >> '{}'\n", started.display());
        fs::create_dir_all(&state).unwrap();
        let first = shared(&state, "one", &text).unwrap();
        assert_eq!(shared(&state, "one", &text).unwrap(), first);
        assert_eq!(fs::read_to_string(&started).unwrap(), "0\n");
        assert!(fs::write(&first, "").is_err(), "it is only for reading");
        fs::remove_dir_all(state).unwrap();
    }
}
