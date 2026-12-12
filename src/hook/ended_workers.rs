use super::{Failure, Session};
use langspan_core::{Command, Outcome, Response};
use std::path::{Path, PathBuf};

const MAX_SETTLED: usize = 20;
const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join("subagent-stops")
}

fn valid_name(plain: &str) -> bool {
    !plain.is_empty()
        && plain.len() <= 200
        && !plain.starts_with('.')
        && plain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

pub(super) fn owe(state_dir: &Path, plain: &str) {
    if !valid_name(plain) {
        return;
    }
    let dir = directory(state_dir);
    if crate::fs::local::private_directory(&dir).is_ok() {
        let _unrecorded = std::fs::write(dir.join(plain), b"");
    }
}

pub(super) fn settled(state_dir: &Path, plain: &str) {
    if valid_name(plain) {
        let _already_gone = std::fs::remove_file(directory(state_dir).join(plain));
    }
}

fn owed(state_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory(state_dir)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age > MAX_AGE);
            if stale {
                let _already_gone = std::fs::remove_file(entry.path());
            }
            !stale
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| valid_name(name))
        .collect();
    names.sort();
    names.truncate(MAX_SETTLED);
    names
}

pub(super) fn end_worker(session: &Session<'_>, plain: &str) -> bool {
    let Some((source, host)) = plain.split_once('.') else {
        return false;
    };
    let Ok(Response {
        outcome: Outcome::Status { state, .. },
        ..
    }) = session.call(
        super::wire_id("worker-end-status", &[source, host]),
        Command::Status,
    )
    else {
        return false;
    };
    let gone = |result: Result<Response, Failure>| !matches!(result, Err(Failure::Transport(..)));
    let mut all = true;
    for id in super::workspace::sessions_of_host(&state, source, host) {
        let stopped = gone(session.call(
            super::wire_id("worker-end-stop", &[source, &id]),
            Command::SessionStop {
                session_id: id.clone(),
                failure: None,
                prompt_id: None,
            },
        ));
        let ended = gone(session.call(
            super::wire_id("worker-end", &[source, &id]),
            Command::SessionEnd {
                session_id: id,
                trail: None,
            },
        ));
        all &= stopped && ended;
    }
    all
}

pub(super) fn settle(session: &Session<'_>, state_dir: &Path) -> String {
    let owed = owed(state_dir);
    if owed.is_empty() || !crate::ipc::client::accepts(state_dir, session.deadline) {
        return String::new();
    }
    let mut ended = 0;
    for plain in &owed {
        if std::time::Instant::now() >= session.deadline {
            break;
        }
        if end_worker(session, plain) {
            settled(state_dir, plain);
            ended += 1;
        }
    }
    if ended == 0 {
        format!("; {} finished worker(s) still owed an end", owed.len())
    } else {
        format!("; {ended} finished worker(s) whose stop was dropped ended")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ls-ended-workers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_name_that_could_leave_the_directory_is_never_kept() {
        let dir = state();
        for name in ["../escape", "a/b", ".hidden", "", "a b", &"x".repeat(201)] {
            owe(&dir, name);
            assert!(!valid_name(name), "{name}");
        }
        assert!(owed(&dir).is_empty());
        assert!(!dir.join("escape").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_worker_stays_owed_until_it_is_settled_and_one_run_takes_twenty() {
        let dir = state();
        let plain = "claude-code.00000000-0000-4000-8000-0000000000c1.ae030de32d44f1ae5";
        owe(&dir, plain);
        owe(&dir, plain);
        assert_eq!(owed(&dir), vec![plain.to_owned()]);
        settled(&dir, plain);
        assert!(owed(&dir).is_empty());
        for n in 0..25 {
            owe(&dir, &format!("claude-code.lead.a{n:02}"));
        }
        let first = owed(&dir);
        assert_eq!(first.len(), MAX_SETTLED);
        assert_eq!(first[0], "claude-code.lead.a00");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_worker_owed_for_over_a_day_is_dropped_unsent() {
        let dir = state();
        owe(&dir, "claude-code.lead.aold");
        owe(&dir, "claude-code.lead.anew");
        let day_old = std::time::SystemTime::now() - MAX_AGE - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(directory(&dir).join("claude-code.lead.aold"))
            .unwrap()
            .set_modified(day_old)
            .unwrap();
        assert_eq!(owed(&dir), vec!["claude-code.lead.anew".to_owned()]);
        assert!(!directory(&dir).join("claude-code.lead.aold").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
