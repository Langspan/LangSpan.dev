//! Carrying landed work to the default branch without another command. With
//! `"promote": true`, a landing starts one follower in the background. The
//! follower runs `promote --merge`, and while GitHub checks or merges that
//! pull request it waits and runs it again. Each run first merges the default
//! branch back into the integration branch, under the gate when the merge
//! makes a new tree, then opens one pull request for whatever landed in the
//! meantime. `stopped` and `next` say why it stopped and what to do (#1179);
//! the next landing starts it again.
//!
//! One follower runs for each checkout. A second one marks that more work
//! landed and exits. The holder reads that mark after it releases the lock
//! and runs again, so work that lands just as the holder stops still gets
//! promoted, and two starts still open only one pull request.

use super::promote::{self, Promoted, Promotion};
use crate::fs::local;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const DIR: &str = "promote-follow";
/// How long a follower waits between runs while a pull request is checked.
const POLL: Duration = Duration::from_secs(60);
const FIRST_RECHECK: Duration = Duration::from_secs(5);
/// The longest one follower keeps going, and the most runs it makes.
const LIMIT: Duration = Duration::from_secs(4 * 3600);
const RUNS: usize = 240;

/// What one `promote --merge` run leaves for the follower to do.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Run again at once: the pull request merged, so more may be waiting.
    Now,
    /// Wait, then run again: GitHub is still checking or merging it.
    Later,
    /// Nothing more to do: nothing waits, a check failed, or it needs review.
    Stop,
}

const RESTART: &str =
    "the next landing starts a follower again; to start one now, run `langspan promote --follow`";

fn ended(runs: Vec<Promotion>, failed: Option<&crate::Error>, out_of_time: bool) -> Followed {
    let last = runs.last();
    let name = |result: &Promoted| {
        serde_json::to_value(result)
            .ok()
            .and_then(|v| v["result"].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let (reason, next) = match (failed, last.map(|p| &p.result)) {
        (Some(error), _) => (
            format!("a promote run failed: {error}"),
            format!("fix what it names; {RESTART}"),
        ),
        (None, None | Some(Promoted::NothingToPromote)) => (
            "nothing waits to be promoted".into(),
            "nothing; the next landing starts a follower again".into(),
        ),
        (None, Some(Promoted::ChecksFailed { url, checks })) => (
            format!("check(s) failed on {url}: {}", checks.join(", ")),
            "land a fix; its landing starts a follower again".into(),
        ),
        (None, Some(result)) if out_of_time => (
            format!(
                "it reached its limit of {} h or {RUNS} runs; the last run ended with {}",
                LIMIT.as_secs() / 3600,
                name(result)
            ),
            format!("see the pull request; {RESTART}"),
        ),
        (None, Some(result)) => (
            format!("the last run ended with {}", name(result)),
            RESTART.into(),
        ),
    };
    Followed {
        runs,
        handed_over: false,
        stopped: Some(reason),
        next: Some(next),
        failed: failed.is_some(),
    }
}

/// How a follower ended.
#[derive(Debug, serde::Serialize)]
pub struct Followed {
    /// Each run's result, in order.
    pub runs: Vec<Promotion>,
    /// True when another follower held the lock: it was told, and runs again.
    pub handed_over: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    pub failed: bool,
}

/// The directory of the follower for the checkout at `root`.
fn directory(state_dir: &Path, root: &Path) -> PathBuf {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let key: String = root
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    state_dir.join(DIR).join(key)
}

/// Follow promotions for the checkout at `root` until nothing waits.
pub fn follow(state_dir: &Path, root: &Path) -> Result<Followed, crate::Error> {
    follow_with(
        &directory(state_dir, root),
        || {
            promote::promote(state_dir, root, true, false).map_err(|error| {
                if error.is::<promote::admission::Held>()
                    || !promote::admission::enrolled(
                        root,
                        "HEAD",
                        Instant::now() + super::GIT_BUDGET,
                    )
                    .unwrap_or(true)
                {
                    error
                } else {
                    promote::admission::Held(error.to_string()).into()
                }
            })
        },
        std::thread::sleep,
    )
}

fn wait_for_proof(
    dir: &Path,
    reason: &str,
    head: Option<&str>,
    delay: &mut Duration,
    sleep: &mut impl FnMut(Duration),
) -> Result<(), crate::Error> {
    let hold = serde_json::json!({
        "reason": reason, "candidate": head,
        "next_check_at_ms": crate::shell::now_ms().saturating_add(delay.as_millis() as u64),
    });
    local::replace_private(dir, "last-hold", &serde_json::to_vec(&hold)?)?;
    sleep(*delay);
    *delay = (*delay * 2).min(POLL);
    Ok(())
}

/// The follower, with how it runs one promotion and how it waits given.
pub(crate) fn follow_with(
    dir: &Path,
    mut run: impl FnMut() -> Result<Promotion, crate::Error>,
    mut sleep: impl FnMut(Duration),
) -> Result<Followed, crate::Error> {
    local::private_directory(dir)?;
    let mark = dir.join("again");
    local::private_file(&mark, true)?;
    let lock = local::private_file(&dir.join("lock"), true)?;
    if lock.try_lock().is_err() {
        return Ok(Followed {
            runs: Vec::new(),
            handed_over: true,
            stopped: None,
            next: None,
            failed: false,
        });
    }
    let mut started = Instant::now();
    let mut runs = Vec::new();
    let mut delay = FIRST_RECHECK;
    let mut last_repair = None;
    loop {
        let _ = std::fs::remove_file(&mark);
        while runs.len() < RUNS && started.elapsed() < LIMIT {
            let promotion = match run() {
                Ok(promotion) => promotion,
                Err(error) if error.is::<promote::admission::Held>() => {
                    wait_for_proof(dir, &error.to_string(), None, &mut delay, &mut sleep)?;
                    started = Instant::now();
                    continue;
                }
                Err(error) => {
                    runs.extend(last_repair.take());
                    let _ = std::fs::remove_file(dir.join("last-hold"));
                    let _ = lock.unlock();
                    return Ok(ended(runs, Some(&error), false));
                }
            };
            let next = match &promotion.result {
                Promoted::RepairPending { reason, .. } => {
                    wait_for_proof(dir, reason, Some(&promotion.head), &mut delay, &mut sleep)?;
                    last_repair = Some(promotion);
                    started = Instant::now();
                    continue;
                }
                Promoted::MergeRequested { .. } => Step::Now,
                Promoted::Opened { .. }
                | Promoted::Queued { .. }
                | Promoted::AutoMergeRequested { .. }
                | Promoted::ChecksPending { .. }
                | Promoted::HeadNotCurrent { .. } => Step::Later,
                Promoted::NothingToPromote
                | Promoted::DryRun { .. }
                | Promoted::Updated { .. }
                | Promoted::ChecksFailed { .. } => Step::Stop,
            };
            if let Some(held) = last_repair.take() {
                runs.push(held);
            }
            let _ = std::fs::remove_file(dir.join("last-hold"));
            delay = FIRST_RECHECK;
            runs.push(promotion);
            match next {
                Step::Now => {}
                Step::Later => sleep(POLL),
                Step::Stop => break,
            }
        }
        lock.unlock()?;
        let out_of_time = runs.len() >= RUNS || started.elapsed() >= LIMIT;
        if out_of_time || !mark.exists() || lock.try_lock().is_err() {
            return Ok(ended(runs, None, out_of_time));
        }
    }
}

/// Start a follower for the checkout at `root` in the background, its output
/// in the returned log. It outlives the landing that started it.
pub(crate) fn start(state_dir: &Path, root: &Path) -> Result<PathBuf, crate::Error> {
    let dir = directory(state_dir, root);
    local::private_directory(&dir)?;
    let log = dir.join("follow.log");
    let out = local::private_file(&log, true)?;
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg("--state-dir")
        .arg(state_dir)
        .args(["promote", "--follow", "--json", "--root"])
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    crate::process::group::spawn_detached(&mut command)?;
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ls-follow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A promotion run whose result is `result`.
    fn ran(result: Promoted) -> Result<Promotion, crate::Error> {
        Ok(promote::tests::promotion(result))
    }

    fn url() -> String {
        "https://github.com/acme/shop/pull/7".into()
    }

    #[test]
    fn work_that_lands_while_a_promotion_is_checked_reaches_the_default_branch_next() {
        // A is in CI when B lands. A merges; the next run opens B's pull
        // request, which then merges too; nothing else waits.
        let dir = dir("b-follows-a");
        let results = RefCell::new(vec![
            Promoted::AutoMergeRequested {
                url: url(),
                checks: vec!["check".into()],
            },
            Promoted::ChecksPending {
                url: url(),
                checks: vec!["check".into()],
            },
            Promoted::MergeRequested {
                url: url(),
                checks: 1,
            },
            Promoted::AutoMergeRequested {
                url: "https://github.com/acme/shop/pull/8".into(),
                checks: vec!["check".into()],
            },
            Promoted::MergeRequested {
                url: "https://github.com/acme/shop/pull/8".into(),
                checks: 1,
            },
            Promoted::NothingToPromote,
        ]);
        let waits = RefCell::new(0);
        let followed = follow_with(
            &dir,
            || ran(results.borrow_mut().remove(0)),
            |_| *waits.borrow_mut() += 1,
        )
        .unwrap();
        assert_eq!(followed.runs.len(), 6);
        assert!(results.borrow().is_empty());
        assert_eq!(*waits.borrow(), 3, "it waits only while GitHub checks");
        assert!(!followed.handed_over);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn waiting_for_repair_caps_backoff_and_retains_one_observation() {
        let dir = dir("repair-backoff");
        let mut waits = Vec::new();
        let mut left = RUNS + 1;
        let followed = follow_with(
            &dir,
            || {
                if left == 0 {
                    return ran(Promoted::NothingToPromote);
                }
                left -= 1;
                ran(Promoted::RepairPending {
                    url: None,
                    failed_head: "old".into(),
                    check: "Linux tests 6".into(),
                    reason: "hosted job pending".into(),
                })
            },
            |delay| waits.push(delay.as_secs()),
        )
        .unwrap();
        assert_eq!(followed.runs.len(), 2);
        assert!(matches!(
            followed.runs[0].result,
            Promoted::RepairPending { .. }
        ));
        assert_eq!(&waits[..6], &[5, 10, 20, 40, 60, 60]);
        assert!(waits.iter().all(|delay| *delay <= 60));
        assert!(!dir.join("last-hold").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_check_stops_the_follower_and_nothing_more_is_merged() {
        let dir = dir("failed");
        let results = RefCell::new(vec![
            Promoted::ChecksFailed {
                url: url(),
                checks: vec!["check".into()],
            },
            Promoted::MergeRequested {
                url: url(),
                checks: 1,
            },
        ]);
        let followed = follow_with(&dir, || ran(results.borrow_mut().remove(0)), |_| {}).unwrap();
        assert_eq!(followed.runs.len(), 1);
        assert_eq!(results.borrow().len(), 1, "nothing ran after the failure");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn said(followed: &Followed) -> (String, String) {
        (
            followed.stopped.clone().unwrap_or_default(),
            followed.next.clone().unwrap_or_default(),
        )
    }

    #[test]
    fn a_follower_that_reaches_its_limit_says_why_and_how_it_starts_again() {
        let dir = dir("limit");
        let followed = follow_with(
            &dir,
            || {
                ran(Promoted::ChecksPending {
                    url: url(),
                    checks: vec!["Linux".into()],
                })
            },
            |_| {},
        )
        .unwrap();
        assert_eq!(followed.runs.len(), RUNS);
        let (reason, next) = said(&followed);
        assert!(
            reason.contains("limit") && reason.contains("checks_pending"),
            "{reason}"
        );
        assert!(
            next.contains("next landing") && next.contains("promote --follow"),
            "{next}"
        );
        assert!(!followed.failed);
        let again = follow_with(&dir, || ran(Promoted::NothingToPromote), |_| {}).unwrap();
        assert_eq!(again.runs.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_run_ends_the_follower_with_its_error_and_the_runs_before_it() {
        let dir = dir("error");
        let results = RefCell::new(vec![
            ran(Promoted::ChecksPending {
                url: url(),
                checks: vec!["Linux".into()],
            }),
            Err("gh pr list failed (exit 1)".into()),
        ]);
        let followed = follow_with(&dir, || results.borrow_mut().remove(0), |_| {}).unwrap();
        assert_eq!(followed.runs.len(), 1);
        let (reason, next) = said(&followed);
        assert!(reason.contains("gh pr list failed"), "{reason}");
        assert!(next.contains("promote --follow"), "{next}");
        assert!(followed.failed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_stop_names_its_reason_and_what_to_do() {
        let dir = dir("reasons");
        let failed = follow_with(
            &dir,
            || {
                ran(Promoted::ChecksFailed {
                    url: url(),
                    checks: vec!["Linux".into()],
                })
            },
            |_| {},
        )
        .unwrap();
        let (reason, next) = said(&failed);
        assert!(
            reason.contains("Linux") && reason.contains(&url()),
            "{reason}"
        );
        assert!(next.contains("land a fix"), "{next}");
        let done = follow_with(&dir, || ran(Promoted::NothingToPromote), |_| {}).unwrap();
        assert!(said(&done).0.contains("nothing waits"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_start_while_one_follows_hands_over_and_the_holder_runs_once_more() {
        // Two starts at once: the second finds the lock held, leaves its
        // mark and returns. The holder sees the mark once it is done and
        // runs again, so one follower opens every pull request.
        let dir = dir("handover");
        let runs = RefCell::new(0);
        let second = RefCell::new(None);
        let followed = follow_with(
            &dir,
            || {
                *runs.borrow_mut() += 1;
                if *runs.borrow() == 1 {
                    *second.borrow_mut() = Some(follow_with(&dir, || unreachable!(), |_| {}));
                }
                ran(Promoted::NothingToPromote)
            },
            |_| {},
        )
        .unwrap();
        let second = second.into_inner().unwrap().unwrap();
        assert!(second.handed_over && second.runs.is_empty());
        assert_eq!(*runs.borrow(), 2, "the holder ran again for the mark");
        assert!(!followed.handed_over);
        // Nothing left marked: the next start runs at once.
        assert!(!dir.join("again").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
