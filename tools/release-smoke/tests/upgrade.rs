#![cfg(unix)]

use release_smoke::packaged::{self, Candidate, Options, Published, upgrade};
use release_smoke::report::Status;
use std::path::{Path, PathBuf};

#[test]
fn a_version_that_would_register_a_login_service_is_never_installed() {
    for old in [
        "0.70.0",
        "0.9.12",
        "0.0.0",
        "0.71",
        "0.71.0-rc.1",
        "",
        "next",
    ] {
        let why = upgrade::kept_out(old).unwrap_or_else(|| panic!("{old:?} was let in"));
        assert!(why.starts_with("skipped, because "), "{why}");
    }
    for new in ["0.71.0", "0.71.1", "0.100.0", "1.0.0"] {
        assert_eq!(upgrade::kept_out(new), None, "{new}");
    }
}

#[test]
#[ignore = "installs two packages; run with LANGSPAN_SMOKE_BINARY set and --ignored"]
fn a_session_goes_on_after_the_candidate_replaced_the_version_it_began_with() {
    let program = |name| std::env::var_os(name).map(PathBuf::from);
    let candidate = program("LANGSPAN_SMOKE_BINARY").expect("set LANGSPAN_SMOKE_BINARY");
    let older = program("LANGSPAN_SMOKE_OLDER").unwrap_or_else(|| candidate.clone());
    let outcome = packaged::run_until_upgraded(&Options {
        candidate: Candidate::Binary(std::path::absolute(candidate).unwrap()),
        upgrade_from: Some(Published::Program(std::path::absolute(older).unwrap())),
        source: Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        keep: false,
        fixed_time: None,
    });
    assert_eq!(outcome.error, None);
    let step = &outcome.steps[outcome.steps.len() - 3];
    println!("{step:?}");
    assert_eq!((step.step.as_str(), step.status), ("upgrade", Status::Pass));
}
