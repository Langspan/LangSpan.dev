#![cfg(unix)]

use release_smoke::packaged::find_tool;
use release_smoke::proc::{
    self, TEXT_FILE_BUSY_ATTEMPTS,
    start_retrying_while_a_forked_child_holds_the_binary_open as start,
};
use std::io;
use std::process::Command;
use std::time::Duration;

fn busy() -> io::Error {
    io::Error::from(io::ErrorKind::ExecutableFileBusy)
}

#[test]
fn a_start_that_meets_text_file_busy_is_retried_until_the_binary_starts() {
    let mut attempts = 0;
    let started = start("bin/langspan --version", || {
        attempts += 1;
        if attempts <= 3 {
            Err(busy())
        } else {
            Ok(attempts)
        }
    });
    assert_eq!(started, Ok(4));
    assert_eq!(attempts, 4);
}

#[test]
fn a_start_that_stays_text_file_busy_fails_after_the_bound_with_a_clear_error() {
    let mut attempts = 0;
    let error = start("bin/langspan --version", || {
        attempts += 1;
        Err::<(), _>(busy())
    })
    .unwrap_err();
    assert_eq!(attempts, TEXT_FILE_BUSY_ATTEMPTS);
    assert!(
        error.starts_with("could not start bin/langspan --version: "),
        "{error}"
    );
    assert!(
        error.contains(&format!(
            "still busy after {TEXT_FILE_BUSY_ATTEMPTS} attempts"
        )),
        "{error}"
    );
}

#[test]
fn a_start_error_other_than_text_file_busy_is_not_retried() {
    let mut attempts = 0;
    let error = start("bin/missing", || {
        attempts += 1;
        Err::<(), _>(io::Error::from(io::ErrorKind::NotFound))
    })
    .unwrap_err();
    assert_eq!(attempts, 1);
    assert!(
        error.starts_with("could not start bin/missing: "),
        "{error}"
    );
    assert!(!error.contains("attempts"), "{error}");
}

#[test]
fn a_program_on_a_terminal_reads_the_typed_answer_and_keeps_its_exit_code() {
    let asks = "test -t 0 && test -t 1 && test -t 2 && read said && echo \"heard $said\"; exit 3";
    let mut command = Command::new(find_tool("script").unwrap());
    command.args(proc::on_a_terminal("/bin/sh", &["-c", asks]));
    let ran = proc::answered(&mut command, "y\n", Duration::from_secs(60)).unwrap();
    assert!(ran.text().contains("heard y"), "{}", ran.text());
    assert_eq!(ran.status.code(), Some(3), "{}", ran.text());
}

#[test]
fn the_parents_of_a_process_are_shown_up_to_the_first_with_names_alone() {
    let listing = "    1     0 /sbin/launchd
   40     1 -zsh
  512    40 /Users/owner/Some Tools/Runner.Worker
  600   512 /bin/ps
  601   512 cargo
";
    assert_eq!(
        proc::shown(&proc::parents(listing, 601)),
        "pid parent program\n601 512 cargo\n512 40 Runner.Worker\n40 1 -zsh\n1 0 launchd"
    );
    assert_eq!(proc::parents(listing, 7), []);
    assert_eq!(proc::shown(&[]), "the process list could not be read");
}
