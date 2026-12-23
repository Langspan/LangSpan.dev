//! Properties of a swarm worker's first prompt (issue #1781). Compiled into
//! the library's tests from `src/swarm/hosts.rs`.
//!
//! - The command a worker is told to run is the launcher's own `langspan`,
//!   wherever that is and whatever `langspan` the worker's PATH finds first.
//!   (That a pane's environment names the launcher is
//!   `tests/swarm_launch/workspace.rs`.)

use super::{GROK, HOSTS, Host};
use crate::process::terminal_scratch::{self as scratch, Scratch};
use langspan_core::SwarmReservation;
use proptest::prelude::*;
use std::{fs, os::unix::fs::symlink, path::Path, process::Command};

fn config() -> ProptestConfig {
    scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal_worker_prompt.txt"
        ),
        16,
    )
}

fn worker_prompt(host: &Host, name: &str, goal: &str) -> String {
    let worker = SwarmReservation {
        name: name.into(),
        host: host.records_as.into(),
        session_id: format!("{}abc", host.session_prefix),
        lead: false,
    };
    let (_, pane) = host
        .pane(
            Path::new("program"),
            &worker,
            Path::new("."),
            Path::new("settings"),
            Some(Path::new("/nonexistent-home")),
            goal,
        )
        .unwrap();
    pane.argv.last().unwrap().to_str().unwrap().to_owned()
}

#[test]
fn a_worker_runs_the_launchers_langspan_whatever_its_path_finds() {
    let scratch = Scratch::new();
    let older = scratch.path().join("older");
    fs::create_dir_all(&older).unwrap();
    symlink("/usr/bin/false", older.join("langspan")).unwrap();
    proptest!(config(), |(
        host in 0..=HOSTS.len(),
        name in "[a-z]{1,8}-[2-9]",
        goal in "[a-z][a-z `$\"']{0,20}",
        folder in "[a-zA-Z0-9 $'\"*;&-]{1,16}",
    )| {
        let host = HOSTS.get(host).unwrap_or(&GROK);
        let prompt = worker_prompt(host, &name, &goal);
        let commands: Vec<&str> = prompt.split('`').skip(1).step_by(2).collect();
        prop_assert_eq!(commands.len(), 1, "{}", prompt);

        let launcher = scratch.path().join("launchers").join(format!("d{folder}"));
        fs::create_dir_all(&launcher).unwrap();
        let launcher = launcher.join("langspan");
        let _ = fs::remove_file(&launcher);
        symlink("/bin/echo", &launcher).unwrap();
        let ran = Command::new("/bin/sh")
            .args(["-c", commands[0]])
            .env("PATH", &older)
            .env("LANGSPAN_SWARM_CLI", &launcher)
            .output()
            .unwrap();
        prop_assert!(ran.status.success(), "{} ran another langspan: {:?}", commands[0], ran);
        prop_assert_eq!(String::from_utf8_lossy(&ran.stdout), "brief SESSION --wait\n");
    });
}
