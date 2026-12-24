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
    sender: mpsc::SyncSender<Job>,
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
            Some((roots, held)) => {
                let reports = crate::install::user_install::detect::report(&home, &directory);
                let observation = crate::install::user_install::detect::observe(
                    &reports, &roots, &directory, &held,
                );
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
) -> Option<(Vec<PathBuf>, Vec<String>)> {
    let kinds = ["workspace", "uninstalled_host"];
    let state = crate::ipc::client::read_kinds(Default::default(), &kinds, read).ok()?;
    Some((
        state
            .workspaces()
            .values()
            .map(|workspace| PathBuf::from(&workspace.root))
            .collect(),
        state.uninstalled_hosts().keys().cloned().collect(),
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_host_check_sees_workspaces_the_status_view_left_out() {
        use langspan_core::{Command, Outcome, State, StatusRecord, StatusSummary, Workspace};
        let workspace = Workspace {
            workspace_id: "docs-freeze".into(),
            root: "/w/docs-freeze".into(),
            verified_overlaps: Vec::new(),
        };
        let (roots, _) = super::known_hosts(|command| {
            Ok(match command {
                Command::Status => Outcome::Status {
                    state: State::default(),
                    summary: Some(StatusSummary {
                        omitted: vec!["workspaces".into()],
                        ..Default::default()
                    }),
                },
                _ => Outcome::StatusRecords {
                    records: vec![StatusRecord::Workspace {
                        key: "docs-freeze".into(),
                        workspace: workspace.clone(),
                    }],
                    next: None,
                },
            })
        })
        .unwrap();
        assert_eq!(roots, vec![std::path::PathBuf::from("/w/docs-freeze")]);
    }
}
