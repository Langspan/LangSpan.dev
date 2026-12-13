#![cfg(unix)]

use release_smoke::proc::{
    TEXT_FILE_BUSY_ATTEMPTS, start_retrying_while_a_forked_child_holds_the_binary_open as start,
};
use std::io;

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
