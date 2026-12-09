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

#[path = "follow_journal.rs"]
mod journal;
#[cfg(test)]
#[path = "follow_model_tests.rs"]
mod model_tests;
#[path = "follow_monitor.rs"]
mod monitor;
#[path = "follow_push.rs"]
mod push;
#[path = "follow_recovery.rs"]
pub(super) mod recovery;
#[cfg(test)]
#[path = "follow_recovery_tests.rs"]
mod recovery_tests;
pub(crate) use monitor::monitor_deadlines;
#[cfg(test)]
#[path = "follow_obligation_tests.rs"]
mod obligation_tests;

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

#[cfg(debug_assertions)]
fn poll() -> Duration {
    std::env::var("LANGSPAN_TEST_FOLLOW_POLL_MS")
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|ms| (1000..=60_000).contains(ms))
        .map_or(POLL, Duration::from_millis)
}
#[cfg(not(debug_assertions))]
fn poll() -> Duration {
    POLL
}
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

fn ended(runs: Vec<Promotion>, failed: Option<&crate::Error>) -> Followed {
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
    let mode = if std::env::var_os(SUBMITTED).is_some() {
        Mode::Submitted
    } else {
        Mode::Manual
    };
    follow_checkout(state_dir, root, mode)
}

const SUBMITTED: &str = "LANGSPAN_FOLLOW_SUBMITTED_PUSH";

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Manual,
    Submitted,
    Supervisor,
}

fn follow_checkout(state_dir: &Path, root: &Path, mode: Mode) -> Result<Followed, crate::Error> {
    drive(
        &directory(state_dir, root),
        Some((root, mode)),
        |checkpoint| promote::with_checkpoint(state_dir, root, true, false, checkpoint),
        std::thread::sleep,
        Instant::now,
        || promote::admission::enrolled(root, "HEAD", Instant::now() + super::GIT_BUDGET),
    )
}

fn error_decision(
    error: &crate::Error,
    outstanding_hold: bool,
    enrolled: impl FnOnce() -> Result<bool, crate::Error>,
) -> (Step, &'static str, String) {
    if error.is::<promote::UncertainEnqueue>() {
        return (Step::Stop, "failed", error.to_string());
    }
    if error.is::<promote::admission::Held>() {
        return (Step::Later, "holding", error.to_string());
    }
    let held = match enrolled() {
        Ok(known) => known,
        Err(probe) => {
            outstanding_hold && matches!(probe.downcast_ref(), Some(crate::git::GitError::TimedOut))
        }
    };
    if held {
        (
            Step::Later,
            "holding",
            promote::admission::Held(error.to_string()).to_string(),
        )
    } else {
        (Step::Stop, "failed", error.to_string())
    }
}

fn decision(p: &Promotion) -> (Step, &'static str, String) {
    if let Some(promote::Line::NotRecorded { error }) = &p.line
        && !p.evidence.is_empty()
    {
        return (
            Step::Later,
            "holding",
            format!("waiting for the coordinator to record the promotion verdict: {error}"),
        );
    }
    if let Some(reason) = &p.admission_hold {
        return (Step::Later, "holding", reason.clone());
    }
    match &p.result {
        Promoted::RepairPending { reason, .. } => (Step::Later, "holding", reason.clone()),
        Promoted::ChecksFailed { checks, url } => (
            Step::Stop,
            "failed",
            format!("checks {checks:?} failed on {url}; land a repair"),
        ),
        Promoted::NothingToPromote => (
            Step::Stop,
            "synchronised",
            "nothing waits to be promoted".into(),
        ),
        Promoted::DryRun { .. } | Promoted::Updated { .. } => (
            Step::Stop,
            "stopping",
            "promotion inspection completed".into(),
        ),
        Promoted::MergeRequested { url, .. } => {
            (Step::Now, "running", format!("merge requested for {url}"))
        }
        other => (
            Step::Later,
            "waiting",
            serde_json::to_string(other).unwrap_or_default(),
        ),
    }
}

/// The follower, with how it runs one promotion and how it waits given.
#[cfg(test)]
fn follow_with(
    dir: &Path,
    run: impl FnMut() -> Result<Promotion, crate::Error>,
    sleep: impl FnMut(Duration),
) -> Result<Followed, crate::Error> {
    follow_until(dir, run, sleep, Instant::now, || Ok(false))
}

#[cfg(test)]
fn follow_until(
    dir: &Path,
    mut run: impl FnMut() -> Result<Promotion, crate::Error>,
    sleep: impl FnMut(Duration),
    now: impl Fn() -> Instant,
    enrolled: impl Fn() -> Result<bool, crate::Error>,
) -> Result<Followed, crate::Error> {
    drive(dir, None, |_| run(), sleep, now, enrolled)
}

fn drive(
    dir: &Path,
    checkout: Option<(&Path, Mode)>,
    mut run: impl FnMut(Option<&recovery::Checkpoint<'_>>) -> Result<Promotion, crate::Error>,
    mut sleep: impl FnMut(Duration),
    now: impl Fn() -> Instant,
    enrolled: impl Fn() -> Result<bool, crate::Error>,
) -> Result<Followed, crate::Error> {
    local::private_directory(dir)?;
    let startup = local::private_file(&dir.join("startup.lock"), true)?;
    startup.lock()?;
    let mark = dir.join("again");
    let supervisor = checkout.is_some_and(|(_, mode)| mode == Mode::Supervisor);
    let only_pending = checkout.is_some_and(|(_, mode)| mode != Mode::Manual);
    let lock = local::private_file(&dir.join("lock"), true)?;
    let busy = match lock.try_lock() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(error) => return Err(error.into()),
    };
    if busy || (only_pending && recovery::pending(dir)?.is_none()) {
        if !only_pending {
            local::private_file(&mark, true)?;
            journal::record_handoff(dir)?;
        }
        return Ok(Followed {
            runs: Vec::new(),
            handed_over: true,
            stopped: None,
            next: None,
            failed: false,
        });
    }
    let started = now();
    let mut attempts = 0;
    let mut runs = Vec::new();
    let checkout = checkout.map(|(root, _)| (root, supervisor));
    push::activate(dir, checkout.map(|(root, _)| root))?;
    let mut journal = journal::Journal::new(dir)?;
    let mut delay = journal.recheck_delay();
    if let Some(error) = journal.resume(checkout, &mark)? {
        return Ok(ended(runs, Some(&error)));
    }
    drop(startup);
    loop {
        let mut last_hold = None;
        let mut failure = None;
        loop {
            attempts += 1;
            if let Some(checkpoint) = &journal.checkpoint {
                let (retries, wall) = checkpoint.remaining();
                if retries == 0 || wall.is_zero() {
                    let reason = "repository owner must recover promotion; original deadline or attempt limit reached during interruption";
                    journal.record("deadline", reason, None, None, RESTART)?;
                    failure = Some(reason.into());
                    break;
                }
                checkpoint.begin()?;
            }
            let result = run(journal.checkpoint.as_ref());
            let promotion = result.as_ref().ok();
            let (step, state, reason) = match &result {
                Err(error) => error_decision(error, journal.awaiting_recheck(), &enrolled),
                Ok(p) => decision(p),
            };
            let (hold_attempts, wall_remaining) = journal.observe(state);
            let (retries, wall) = journal
                .checkpoint
                .as_ref()
                .map_or((RUNS, wall_remaining), recovery::Checkpoint::remaining);
            let remaining = wall_remaining
                .min(wall)
                .min(LIMIT.saturating_sub(now().duration_since(started)));
            let accepted = journal.checkpoint.is_some()
                && promotion.is_some_and(|p| matches!(p.result, Promoted::Queued { .. }));
            let expired = step != Step::Stop
                && !accepted
                && (attempts.max(hold_attempts) >= RUNS || retries == 0 || remaining.is_zero());
            let wait = if state == "holding" { delay } else { poll() };
            let wait = wait.min(remaining);
            if expired {
                let error: crate::Error = format!(
                    "repository owner must recover promotion; deadline reached (limit {} h or {RUNS} attempts): {reason}",
                    LIMIT.as_secs() / 3600
                )
                .into();
                journal.record("deadline", &error.to_string(), promotion, None, RESTART)?;
                failure = Some(error);
            } else {
                journal.record(
                    state,
                    &reason,
                    promotion,
                    (step == Step::Later).then_some(wait),
                    match step {
                        Step::Later => "recheck promotion evidence at the scheduled time",
                        Step::Now => "check for newly landed work",
                        Step::Stop if state == "synchronised" => {
                            "the next landing starts a follower"
                        }
                        Step::Stop => RESTART,
                    },
                )?;
            }
            match result {
                Ok(p) if state == "holding" => last_hold = Some(p),
                Ok(p) => {
                    runs.extend(last_hold.take());
                    runs.push(p);
                }
                Err(error) if step == Step::Stop => failure = Some(error),
                _ => {}
            }
            if expired
                || step == Step::Stop
                || (supervisor && step == Step::Later)
                || (retries == 0 && accepted)
            {
                break;
            }
            if step == Step::Later {
                sleep(wait)
            }
            delay = if state == "holding" {
                (delay * 2).min(poll())
            } else {
                FIRST_RECHECK
            };
            if now().duration_since(started) >= LIMIT || (step == Step::Later && wait == remaining)
            {
                let last = last_hold.as_ref().or(runs.last());
                let error: crate::Error = format!(
                    "repository owner must recover promotion; deadline reached waiting for {reason}"
                )
                .into();
                journal.record("deadline", &error.to_string(), last, None, RESTART)?;
                failure = Some(error);
                break;
            }
        }
        runs.extend(last_hold);
        let startup = local::private_file(&dir.join("startup.lock"), true)?;
        startup.lock()?;
        if checkout.is_some() || !mark.exists() {
            lock.unlock()?;
            return Ok(ended(runs, failure.as_ref()));
        }
        std::fs::remove_file(&mark)?;
    }
}

/// Start a follower for the checkout at `root` in the background, its output
/// in the returned log. It outlives the landing that started it.
pub(super) fn start(
    state_dir: &Path,
    root: &Path,
    push: &recovery::Recovery,
) -> Result<super::gate::AfterLand, crate::Error> {
    let dir = directory(state_dir, root);
    local::private_directory(&dir)?;
    let log = dir.join("follow.log");
    if push::submit(&dir, push)?
        && let Err(error) = spawn(state_dir, root, &log)
    {
        return Ok(super::gate::AfterLand::NotPromoted {
            error: error.to_string(),
        });
    }
    Ok(super::gate::AfterLand::Following { log })
}

fn spawn(state_dir: &Path, root: &Path, log: &Path) -> Result<(), crate::Error> {
    let out = local::private_file(log, true)?;
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg("--state-dir")
        .arg(state_dir)
        .env(SUBMITTED, "1")
        .args(["promote", "--follow", "--json", "--root"])
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    spawn_follower(&mut command)?;
    Ok(())
}

#[cfg(debug_assertions)]
fn spawn_follower(command: &mut std::process::Command) -> std::io::Result<()> {
    if std::env::var_os("LANGSPAN_TEST_FOLLOWER_IN_CALLER_GROUP").is_some() {
        command.spawn().map(drop)
    } else {
        crate::process::group::spawn_detached(command).map(drop)
    }
}
#[cfg(not(debug_assertions))]
fn spawn_follower(command: &mut std::process::Command) -> std::io::Result<()> {
    crate::process::group::spawn_detached(command).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    pub(super) fn dir(name: &str) -> PathBuf {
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
        let mut left = RUNS - 1;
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

    #[test]
    fn p0_a_held_follower_records_its_deadline_and_recovery_owner() {
        let dir = dir("hold-deadline");
        let mut attempts = 0;
        let result = follow_with(
            &dir,
            || {
                attempts += 1;
                if attempts > RUNS {
                    return Err("missed retry bound".into());
                }
                Err(promote::admission::Held("waiting for exact hosted proof".into()).into())
            },
            |_| {},
        )
        .unwrap();
        assert!(result.failed);
        assert_eq!(attempts, RUNS);
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
        assert_eq!(state["state"], "failed");
        assert!(state["reason"].as_str().unwrap().contains("deadline"));
        assert!(
            state["reason"]
                .as_str()
                .unwrap()
                .contains("exact hosted proof")
        );
        assert_eq!(state["recovery_owner"], "repository owner");
        assert!(state["next"].as_str().unwrap().contains("promote --follow"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn elapsed_deadline_ends_the_wait_without_another_attempt() {
        let dir = dir("elapsed");
        let now = std::cell::Cell::new(Instant::now());
        let mut attempts = 0;
        let followed = follow_until(
            &dir,
            || {
                attempts += 1;
                Err(promote::admission::Held("waiting for run 42".into()).into())
            },
            |_| now.set(now.get() + LIMIT),
            || now.get(),
            || Ok(false),
        )
        .unwrap();
        let state: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
        assert_eq!(attempts, 1);
        assert!(followed.failed);
        assert_eq!(state["state"], "failed");
        assert_eq!(state["recovery_owner"], "repository owner");
        assert!(state["reason"].as_str().unwrap().contains("run 42"));
        assert!(state["next"].as_str().unwrap().contains("promote --follow"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn said(followed: &Followed) -> (String, String) {
        (
            followed.stopped.clone().unwrap_or_default(),
            followed.next.clone().unwrap_or_default(),
        )
    }

    #[test]
    fn starting_a_new_follower_preserves_the_failed_runs_decisions() {
        let dir = dir("run-history");
        let mut results = [
            ran(Promoted::ChecksPending {
                url: url(),
                checks: vec!["Linux".into()],
            }),
            Err("promotion failed in run A".into()),
        ]
        .into_iter();
        assert!(
            follow_with(&dir, || results.next().unwrap(), |_| {})
                .unwrap()
                .failed
        );
        let read = |path| {
            serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap()
        };
        let latest = dir.join("state.json");
        let failed = read(latest.clone());
        follow_with(&dir, || ran(Promoted::NothingToPromote), |_| {}).unwrap();
        let current = read(latest);
        assert_eq!(current["state"], "synchronised");
        let archive = |record: &serde_json::Value| {
            let id = record["run_id"]
                .as_str()
                .expect("every run has an identity");
            read(dir.join("runs").join(format!("{id}.json")))
        };
        assert_ne!(current["run_id"], failed["run_id"]);
        assert_eq!(archive(&current), current);
        assert_eq!(archive(&failed), failed);
        assert_eq!(failed["state"], "failed");
        assert_eq!(failed["reason"], "promotion failed in run A");
        assert_eq!(failed["decisions"].as_array().unwrap().len(), 2);
        assert_eq!(failed["decisions"][0]["state"], "waiting");
        assert_eq!(failed["decisions"][1]["state"], "failed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retention_keeps_the_last_50_runs_and_every_failure() {
        let dir = dir("retention");
        assert!(
            follow_with(&dir, || Err("old failure".into()), |_| {})
                .unwrap()
                .failed
        );
        let failure: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
        let mut successes = Vec::new();
        for _ in 0..51 {
            follow_with(&dir, || ran(Promoted::NothingToPromote), |_| {}).unwrap();
            let state: serde_json::Value =
                serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
            successes.push(state);
        }
        let archives: Vec<serde_json::Value> = std::fs::read_dir(dir.join("runs"))
            .unwrap()
            .map(|entry| {
                serde_json::from_slice(&std::fs::read(entry.unwrap().path()).unwrap()).unwrap()
            })
            .collect();
        assert_eq!(archives.len(), 51);
        assert!(!archives.contains(&successes[0]));
        assert!(successes[1..].iter().all(|run| archives.contains(run)));
        let old = archives
            .iter()
            .find(|run| run["state"] == "failed")
            .unwrap();
        assert_eq!(old, &failure);
        assert_eq!(old["reason"], "old failure");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_follower_state_from_before_0_52_is_refused_in_one_line() {
        let dir = dir("before-0-52");
        let legacy = serde_json::json!({"state":"failed","reason":"old failure","decisions":[{"state":"failed","reason":"old failure"}]});
        local::replace_private(&dir, "state.json", &serde_json::to_vec(&legacy).unwrap()).unwrap();
        let error = follow_with(&dir, || panic!("an unread follower ran"), |_| {})
            .err()
            .unwrap()
            .to_string();
        assert_eq!(
            error,
            format!(
                "follower state from LangSpan < 0.52.0; move {} aside",
                dir.join("state.json").display()
            )
        );
        assert!(!error.contains("state directory"), "{error}");
        let kept: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
        assert_eq!(kept, legacy);
        assert_eq!(std::fs::read_dir(dir.join("runs")).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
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
        assert!(followed.failed);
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
    fn handoffs_have_distinct_outcomes_and_preserve_the_active_run() {
        let dir = dir("handoff-history");
        let mut results = [
            ran(Promoted::ChecksPending {
                url: url(),
                checks: vec!["Linux".into()],
            }),
            ran(Promoted::NothingToPromote),
            ran(Promoted::NothingToPromote),
        ]
        .into_iter();
        follow_with(
            &dir,
            || results.next().unwrap(),
            |_| {
                let latest = std::fs::read(dir.join("state.json")).unwrap();
                let active: serde_json::Value = serde_json::from_slice(&latest).unwrap();
                let id = active["run_id"].as_str().unwrap();
                for _ in 0..52 {
                    assert!(
                        follow_with(&dir, || unreachable!(), |_| {})
                            .unwrap()
                            .handed_over
                    );
                }
                let records: Vec<_> = std::fs::read_dir(dir.join("runs"))
                    .unwrap()
                    .map(|entry| {
                        let path = entry.unwrap().path();
                        let run: serde_json::Value =
                            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                        assert_eq!(path.file_stem().unwrap().to_str(), run["run_id"].as_str());
                        run
                    })
                    .collect();
                assert_eq!(
                    records
                        .iter()
                        .filter(|r| r["state"] == "handed_over"
                            && r["decisions"] == serde_json::json!([]))
                        .count(),
                    50
                );
                assert_eq!(records.len(), 51);
                assert_eq!(
                    std::fs::read(dir.join("runs").join(format!("{id}.json"))).unwrap(),
                    latest
                );
                assert_eq!(std::fs::read(dir.join("state.json")).unwrap(), latest);
            },
        )
        .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_second_start_while_one_follows_hands_over_and_the_holder_runs_once_more() {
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
        assert!(!dir.join("again").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
