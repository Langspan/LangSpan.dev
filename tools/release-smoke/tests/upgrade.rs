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
fn the_store_number_is_read_from_the_log_first_and_never_from_an_older_log() {
    let dir = std::env::temp_dir().join(format!("smoke-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = dir.join("state.sqlite3");
    let page = |format: u8| {
        let mut page = vec![0; 512];
        page[63] = format;
        page
    };
    let frame = |number: u8, salt: u8, format: u8| {
        let mut frame = vec![0; 24];
        frame[3] = number;
        frame[8..16].fill(salt);
        [frame, page(format)].concat()
    };
    let mut head = vec![0; 32];
    head[10] = 2;
    head[16..24].fill(7);
    std::fs::write(&store, page(9)).unwrap();
    assert_eq!(upgrade::store_format(&store), Ok(9));
    let log = [
        head,
        frame(1, 7, 10),
        frame(1, 7, 11),
        frame(2, 7, 3),
        frame(1, 6, 8),
    ]
    .concat();
    std::fs::write(dir.join("state.sqlite3-wal"), log).unwrap();
    assert_eq!(upgrade::store_format(&store), Ok(11));
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(upgrade::store_format(&store).is_err());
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
