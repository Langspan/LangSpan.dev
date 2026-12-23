use crate::Error;
use crate::process::bounded::{self, BoundedOutput, Capture, Environment, RunError};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(crate) const CALL_LIMIT: Duration = Duration::from_secs(20);
const OUTPUT_LIMIT: usize = 8 << 20;

/// `gh` on `path`: the first executable file of that name.
pub(crate) fn find(path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let runnable =
        |gh: &PathBuf| std::fs::metadata(gh).is_ok_and(|m| crate::fs::local::is_executable(&m));
    (std::env::split_paths(path?))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("gh"))
        .find(runnable)
}

/// `OWNER/NAME` from a GitHub remote URL, or `None`. The URL itself may hold
/// a credential, so it is never kept or shown.
pub(crate) fn repository(url: &str) -> Option<String> {
    let path = match url.strip_prefix("git@github.com:") {
        Some(path) => path,
        None => {
            let rest = (url.strip_prefix("https://")).or_else(|| url.strip_prefix("ssh://"))?;
            let (host, path) = rest.split_once('/')?;
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            (host == "github.com").then_some(path)?
        }
    };
    let path = path.trim_end_matches('/');
    let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    let valid = |part: &str| {
        !part.is_empty() && (part.bytes()).all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    (valid(owner) && valid(name)).then(|| format!("{owner}/{name}"))
}

pub(crate) fn require_repository(remote: &str, url: &str, command: &str) -> Result<String, Error> {
    repository(url.trim()).ok_or_else(|| {
        format!(
            "{remote} is not a github.com remote; {command} opens its pull request on GitHub through gh"
        )
        .into()
    })
}

pub(crate) fn require_cli(command: &str) -> Result<PathBuf, Error> {
    find(std::env::var_os("PATH").as_deref()).ok_or_else(|| {
        format!(
            "{command} needs the GitHub CLI, gh, on PATH and signed in (`gh auth login`); nothing was opened or merged"
        )
        .into()
    })
}

pub(crate) fn call(gh: &Path, args: &[&str], deadline: Instant) -> Result<Vec<u8>, Error> {
    let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    match run(gh, args, deadline, true)? {
        (Some(0), out) => Ok(out),
        (code, _) => Err(format!(
            "gh {what} failed (exit {}); check that `gh auth status` passes and that this sign-in can write pull requests to the repository",
            code.map_or("none".into(), |c| c.to_string())
        )
        .into()),
    }
}

/// One `gh` run: its exit code and, when `answer` is set, its standard
/// output; otherwise that output goes nowhere, unread. Standard input is
/// closed, standard error is never read, and its process group is stopped at
/// `deadline` or once the output passes `OUTPUT_LIMIT`.
pub(crate) fn run(
    gh: &Path,
    args: &[&str],
    deadline: Instant,
    answer: bool,
) -> Result<(Option<i32>, Vec<u8>), Error> {
    let stdout = if answer {
        Capture::Complete(OUTPUT_LIMIT)
    } else {
        Capture::Prefix(0)
    };
    let given = deadline.saturating_duration_since(Instant::now());
    let environment = Environment {
        clear: false,
        set: &[
            ("GH_PROMPT_DISABLED", "1"),
            ("GH_NO_UPDATE_NOTIFIER", "1"),
            ("NO_COLOR", "1"),
        ],
    };
    match bounded::run_program(gh, args, environment, deadline, stdout, Capture::Prefix(0)) {
        Ok(BoundedOutput::Exited { status, stdout, .. }) => Ok((status.code(), stdout)),
        Ok(BoundedOutput::TimedOut { .. }) => {
            Err(format!("gh did not answer within {}", limit_text(given)).into())
        }
        Err(RunError::Spawn(error)) => {
            Err(format!("cannot start gh at {}: {error}", gh.display()).into())
        }
        Err(RunError::Read(error)) => Err(format!("cannot read gh's answer: {error}").into()),
        Err(RunError::Wait(error)) => Err(format!("cannot wait for gh: {error}").into()),
        Err(RunError::Overflow) => {
            Err(format!("gh's answer was over {} MiB", OUTPUT_LIMIT >> 20).into())
        }
    }
}

fn limit_text(limit: Duration) -> String {
    let ms = (limit.as_micros() + 500) / 1000;
    if ms < 10_000 {
        format!("{ms} ms")
    } else {
        format!("{} seconds", (ms + 500) / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_remote_names_its_repository_and_nothing_else_does() {
        for url in [
            "git@github.com:Langspan/LangSpan.dev.git",
            "https://github.com/Langspan/LangSpan.dev",
            "https://x-access:secret@github.com/Langspan/LangSpan.dev.git/",
            "ssh://git@github.com/Langspan/LangSpan.dev.git",
        ] {
            let named = repository(url);
            assert_eq!(named.as_deref(), Some("Langspan/LangSpan.dev"), "{url}");
        }
        for url in [
            "https://gitlab.com/o/r.git",
            "https://github.com.evil.example/o/r",
            "https://github.com/o",
            "https://github.com/o/r/extra",
            "git@github.com:o/r;rm -rf",
            "/srv/repo.git",
            "",
        ] {
            assert_eq!(repository(url), None, "{url}");
        }
    }

    #[test]
    fn a_timeout_names_the_time_it_was_given() {
        let named = |ms| limit_text(Duration::from_millis(ms));
        assert_eq!(named(1500), "1500 ms");
        assert_eq!(named(9_999), "9999 ms");
        assert_eq!(named(20_000), "20 seconds");
        assert_eq!(named(119_600), "120 seconds");
        assert_eq!(limit_text(Duration::from_micros(199_700)), "200 ms");
    }

    /// A process test: what is checked is that the runner stops a real
    /// process group at its output bound and at its deadline, and that
    /// without `answer` the output is never read. The program is the system
    /// shell, run by the runner, not a stand-in for `gh`.
    #[cfg(unix)]
    #[test]
    fn the_runner_stops_at_its_output_bound_and_its_deadline() {
        let sh = Path::new("/bin/sh");
        let soon = || Instant::now() + Duration::from_secs(10);
        let (code, out) = run(sh, &["-c", "printf ok; exit 3"], soon(), true).unwrap();
        assert_eq!((code, out.as_slice()), (Some(3), &b"ok"[..]));
        let (code, out) = run(sh, &["-c", "printf ok; exit 1"], soon(), false).unwrap();
        assert_eq!(
            (code, out.len()),
            (Some(1), 0),
            "an exit code alone is read"
        );
        let started = Instant::now();
        let error = run(sh, &["-c", "yes"], soon(), true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("over 8 MiB"), "{error}");
        let shortly = Instant::now() + Duration::from_millis(200);
        let error = run(sh, &["-c", "sleep 30"], shortly, false)
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("gh did not answer within ") && error.ends_with(" ms"),
            "the message names the deadline it was given, not CALL_LIMIT: {error}"
        );
        let waited = started.elapsed();
        assert!(waited < Duration::from_secs(9), "waited {waited:?}");
    }
}

#[cfg(all(test, unix))]
#[path = "../../tests/properties/landing_steps.rs"]
mod landing_properties;
