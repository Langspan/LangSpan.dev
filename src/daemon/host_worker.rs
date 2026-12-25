//! The host worker, which checks the agent hosts for a LangSpan install, off
//! the state owner's thread.

use super::unix::{Job, ask, now_ms};
use crate::text::log_line::log_json;
use langspan_core::{Command, Outcome};
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

/// For tests only, in a debug build: a worker thread panics as it starts
/// when `LANGSPAN_TEST_PANIC_IN_THREAD` names it, so a test can see what a
/// panic in each worker does (issue #360). A release build never reads the
/// variable.
#[cfg(debug_assertions)]
#[allow(clippy::panic, reason = "the test-only switch exists to panic")]
pub(super) fn panic_in_thread_for_test() {
    let thread = std::thread::current();
    if let Some(name) = thread.name()
        && crate::text::test_setting::var("LANGSPAN_TEST_PANIC_IN_THREAD").as_deref() == Ok(name)
    {
        panic!("LANGSPAN_TEST_PANIC_IN_THREAD named thread {name}");
    }
}
#[cfg(not(debug_assertions))]
pub(super) fn panic_in_thread_for_test() {}

/// Check the agent hosts in the daemon's home at start and every
/// `every` after (roadmap A7). Reads directory entries and LangSpan's
/// own entries in host files, never writes them; what it finds reaches
/// the state owner as one request naming the uncovered hosts.
pub(super) fn host_worker(
    sender: mpsc::Sender<Job>,
    directory: PathBuf,
    generation: u64,
    every: Duration,
) {
    panic_in_thread_for_test();
    let home = match crate::install::user_install::detect::UserHome::new(None) {
        Ok(home) => home,
        Err(error) => {
            log_json(
                &serde_json::json!({"level":"warn","event":"host_check_unavailable","detail":error.to_string()}),
            );
            return;
        }
    };
    let mut last_failure: Option<String> = None;
    loop {
        let known = known_hosts(|command| {
            ask(&sender, "read".into(), command)
                .ok_or_else(|| crate::ipc::client::ClientError::Unavailable("no answer".into()))
        });
        let failure = match known {
            None => Some("the state owner did not answer".to_owned()),
            Some(held) => {
                let reports = crate::install::user_install::detect::report(&home, &directory);
                let observation = crate::install::user_install::detect::observe(&reports, &held);
                let answer = match ask(
                    &sender,
                    super::internal_request_id("hosts", generation, now_ms()),
                    Command::ObserveHosts {
                        not_installed: observation.not_installed,
                    },
                ) {
                    Some(Outcome::HostsObserved { .. }) => None,
                    Some(Outcome::Error { code, message }) => Some(format!("{code}: {message}")),
                    _ => Some("the state owner did not answer".to_owned()),
                };
                let mut problems = observation.errors;
                problems.extend(answer);
                (!problems.is_empty()).then(|| problems.join("; "))
            }
        };
        if failure != last_failure {
            if let Some(detail) = &failure {
                log_json(
                    &serde_json::json!({"level":"warn","event":"host_check_failed","detail":detail}),
                );
            }
            last_failure = failure;
        }
        crate::process::bounded::wait_for_deadline(Instant::now() + every);
    }
}

fn known_hosts(
    read: impl FnMut(Command) -> Result<Outcome, crate::ipc::client::ClientError>,
) -> Option<Vec<String>> {
    let state = crate::ipc::client::read_kinds(Default::default(), &["uninstalled_host"], read);
    Some(state.ok()?.uninstalled_hosts().keys().cloned().collect())
}
