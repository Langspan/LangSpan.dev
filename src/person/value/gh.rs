//! GitHub through the person's own `gh` (issue #670), off by default. The
//! switch is Git configuration, `langspan.dashboardGithub`, read as the push
//! route reads its setting. When on, `gh` is run by its path on `PATH`, never
//! through a shell, with fixed `gh auth status` and `gh api --method GET`
//! argument lists: sign-in is its exit code alone, and `gh` keeps every
//! credential. Each call is bounded in time and output, a whole reading is
//! bounded too, and an answer is kept for 10 minutes.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use super::github::Github;
use crate::git::github::CALL_LIMIT;
pub(crate) use crate::git::github::{find, repository, run};
use crate::{Error, git};

/// The Git configuration key that turns GitHub data on.
pub(super) const SETTING: &str = "langspan.dashboardGithub";
const READ_LIMIT: Duration = Duration::from_secs(60);
const PER_PAGE: usize = 100;
/// The most items read of each kind.
const MAX_ITEMS: usize = 1000;
const FRESH: Duration = Duration::from_secs(600);
/// How long a failure or a missing sign-in is kept before `gh` is asked again.
const RETRY: Duration = Duration::from_secs(60);

/// Where the GitHub figures stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum State {
    Off,
    NoCli,
    SignedOut,
    On {
        repository: String,
        github: Github,
        /// A kind had more than `MAX_ITEMS` items; the oldest are not read.
        truncated: bool,
    },
    Error(String),
}

/// The last reading and the lock one refresh holds.
#[derive(Default)]
pub(crate) struct Cache {
    last: Mutex<Option<(Instant, State)>>,
    refresh: Mutex<()>,
}

/// `text` as one POSIX shell word, quoted only when it needs to be.
fn shell_word(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/._-+:@".contains(&b);
    if !text.is_empty() && text.bytes().all(plain) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The command that turns GitHub data on for `root`.
pub(super) fn command(root: &Path) -> String {
    let root = shell_word(&root.to_string_lossy());
    format!("git -C {root} config {SETTING} true")
}

/// The setting in `root`: unset is off.
fn setting(root: &Path) -> Result<bool, Error> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let args = ["config", "--type=bool", "--get", SETTING];
    let (status, value) = git::run_with_env(root, &args, &[], deadline, 64)?;
    match status.code() {
        Some(0) => Ok(value.trim_ascii() == b"true"),
        Some(1) => Ok(false),
        _ => Err(format!(
            "{SETTING} in {} is not true or false; set it with {}",
            root.display(),
            command(root)
        )
        .into()),
    }
}

/// `gh api --method GET ENDPOINT`, logged to standard error by endpoint,
/// exit code and duration, never by its answer.
fn api(gh: &Path, endpoint: &str, until: Instant) -> Result<Vec<u8>, Error> {
    let started = Instant::now();
    let deadline = until.min(started + CALL_LIMIT);
    let ran = run(gh, &["api", "--method", "GET", endpoint], deadline, true);
    let code = ran.as_ref().ok().and_then(|(code, _)| *code);
    crate::text::log_line::log_json(
        &serde_json::json!({"level": "info", "event": "dashboard_gh_api", "endpoint": endpoint,
            "exit": code, "ms": started.elapsed().as_millis() as u64}),
    );
    match ran? {
        (Some(0), out) => Ok(out),
        _ => Err(format!(
            "gh api {endpoint} failed; check that gh auth status passes and that this sign-in can read the repository"
        )
        .into()),
    }
}

/// Up to `MAX_ITEMS` items of `endpoint`, a page at a time, while `add`
/// says to go on; whether items were left unread.
fn pages(
    gh: &Path,
    endpoint: &str,
    until: Instant,
    mut add: impl FnMut(&[u8]) -> Result<(usize, bool), Error>,
) -> Result<bool, Error> {
    for page in 1..=MAX_ITEMS / PER_PAGE {
        let joiner = if endpoint.contains('?') { '&' } else { '?' };
        let paged = format!("{endpoint}{joiner}per_page={PER_PAGE}&page={page}");
        let (items, more) = add(&api(gh, &paged, until)?)?;
        if items < PER_PAGE || !more {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Main's completed runs since `since_ms`, the issues filed, closed or
/// changed since then and every open one, and the pull requests closed
/// since then.
fn fetch(gh: &Path, root: &Path, branch: Option<&str>, since_ms: u64) -> State {
    let deadline = Instant::now() + READ_LIMIT;
    let args = ["config", "--get", "remote.origin.url"];
    let origin = git::output(root, &args, deadline, 4096).unwrap_or_default();
    let Some(repository) = repository(String::from_utf8_lossy(&origin).trim()) else {
        return State::Error(format!(
            "the origin remote of {} is not a GitHub repository; GitHub data reads the repository origin names",
            root.display()
        ));
    };
    let ok = |b: u8| b.is_ascii_alphanumeric() || b"._/-".contains(&b);
    let branch = match branch {
        Some(branch) if !branch.is_empty() && branch.bytes().all(ok) => branch,
        Some(branch) => {
            return State::Error(format!(
                "{branch:?} is not a branch name GitHub data can ask for; pass --onto BRANCH"
            ));
        }
        None => {
            return State::Error(format!(
                "{} has no origin/HEAD to name main's branch; pass --onto BRANCH",
                root.display()
            ));
        }
    };
    let signed_in = ["auth", "status", "--hostname", "github.com"];
    match run(
        gh,
        &signed_in,
        deadline.min(Instant::now() + CALL_LIMIT),
        false,
    ) {
        Ok((Some(0), _)) => {}
        Ok(_) => return State::SignedOut,
        Err(error) => return State::Error(error.to_string()),
    }
    let since = super::windows::minute(since_ms).replace('Z', ":00Z");
    let mut github = Github::default();
    let read = (|| -> Result<bool, Error> {
        let base = format!("repos/{repository}");
        let runs =
            format!("{base}/actions/runs?branch={branch}&status=completed&created=%3E%3D{since}");
        let mut truncated = pages(gh, &runs, deadline, |p| Ok((github.add_runs(p)?, true)))?;
        let issues = format!("{base}/issues?state=all&since={since}&sort=updated&direction=desc");
        truncated |= pages(gh, &issues, deadline, |p| Ok((github.add_issues(p)?, true)))?;
        let open = format!("{base}/issues?state=open");
        truncated |= pages(gh, &open, deadline, |p| Ok((github.add_issues(p)?, true)))?;
        let pulls = format!("{base}/pulls?state=closed&sort=updated&direction=desc");
        truncated |= pages(gh, &pulls, deadline, |page| {
            let (items, oldest) = github.add_pulls(page)?;
            Ok((items, oldest.is_none_or(|at| at >= since_ms)))
        })?;
        Ok(truncated)
    })();
    match read {
        Ok(truncated) => State::On {
            repository,
            github,
            truncated,
        },
        Err(error) => State::Error(error.to_string()),
    }
}

/// The order the Connect GitHub steps go in: a setting that cannot be read,
/// then no `gh`, then off; only then is `gh` run.
fn decide(setting: Result<bool, Error>, gh: Option<PathBuf>) -> Result<PathBuf, State> {
    match (setting, gh) {
        (Err(error), _) => Err(State::Error(error.to_string())),
        (_, None) => Err(State::NoCli),
        (Ok(false), _) => Err(State::Off),
        (Ok(true), Some(gh)) => Ok(gh),
    }
}

/// The GitHub state for `root`, whose changes merge onto `branch`, read
/// back to `since_ms`. While one refresh runs, others get the last answer.
pub(super) fn read(root: &Path, branch: Option<&str>, cache: &Cache, since_ms: u64) -> State {
    let path = std::env::var_os("PATH");
    let gh = match decide(setting(root), find(path.as_deref())) {
        Ok(gh) => gh,
        Err(state) => return state,
    };
    let last = || cache.last.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let kept = |(at, state): &(Instant, State)| {
        let on = matches!(state, State::On { .. });
        at.elapsed() < if on { FRESH } else { RETRY }
    };
    if let Some((_, state)) = last().filter(kept) {
        return state;
    }
    let Ok(_refreshing) = cache.refresh.try_lock() else {
        let reading = State::Error("GitHub data is being read; reload in a moment".into());
        return last().map_or(reading, |(_, state)| state);
    };
    let state = fetch(&gh, root, branch, since_ms);
    *cache.last.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), state.clone()));
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_are_decided_in_order_and_gh_runs_only_when_on() {
        let gh = || Some(PathBuf::from("/bin/gh"));
        let unread = || Err::<bool, Error>("bad".into());
        assert_eq!(decide(unread(), gh()), Err(State::Error("bad".into())));
        assert_eq!(decide(Ok(true), None), Err(State::NoCli));
        assert_eq!(decide(Ok(false), None), Err(State::NoCli));
        assert_eq!(decide(Ok(false), gh()), Err(State::Off));
        assert_eq!(decide(Ok(true), gh()), Ok(PathBuf::from("/bin/gh")));
        assert_eq!(
            command(Path::new("/w/it's")),
            r"git -C '/w/it'\''s' config langspan.dashboardGithub true"
        );
        assert_eq!(
            command(Path::new("/w/r")),
            "git -C /w/r config langspan.dashboardGithub true"
        );
    }
}
