//! `doctor` called as a library function, without spawning the binary
//! (issue #355).

use crate::support;

use langspan::{cli::doctor::doctor, install::user_install::detect::UserHome};

#[test]
fn doctor_runs_as_a_function_and_needs_attention_without_a_coordinator() {
    let base = support::scratch_dir("ls-doctor-library");
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let home = UserHome::new(Some(home)).unwrap();
    let code = doctor(&base.join("state"), None, &home, false, true).unwrap();
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(code, 1);
}
