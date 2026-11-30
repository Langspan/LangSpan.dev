//! The README's figures are held to the retained evidence by
//! `scripts/claims.py` (issue #885). The script is the subject, so these
//! tests run it as a child process on copies of the real files: a figure
//! with no claim, a changed record and a claim whose report command the
//! record doesn't give must each fail it.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

const FILES: &[&str] = &[
    "README.md",
    "docs/claims.json",
    "docs/evidence/k1-private-decision/README.md",
    "docs/evidence/k1-private-decision/results.md",
    "docs/evidence/k1-shared-checkout-n10/README.md",
    "docs/evidence/k1-shared-checkout-n10/results.md",
];

/// Copies the files the script reads into a temporary root, lets `edit`
/// change one of them, and returns the script's exit code and stderr.
fn run(edit: impl Fn(&str, String) -> String) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!(
        "ls-claims-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    for file in FILES {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file))
            .expect("repository file");
        let to = dir.join(file);
        fs::create_dir_all(to.parent().expect("parent")).expect("create directory");
        fs::write(to, edit(file, text)).expect("write copy");
    }
    let out = Command::new("python3")
        .args(["-I", "-B", "scripts/claims.py"])
        .arg(&dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("python3 runs");
    fs::remove_dir_all(&dir).expect("remove copy");
    (
        out.status.code().expect("exit code"),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Runs the script with `from` replaced by `to` once in `file`, and
/// asserts that it fails naming `named`.
fn fails_after(file: &str, from: &str, to: &str, named: &str) {
    let (code, stderr) = run(|f, text| {
        if f != file {
            return text;
        }
        assert!(text.contains(from), "{file} has no {from:?}");
        text.replacen(from, to, 1)
    });
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains(named), "{stderr}");
}

#[test]
fn the_readmes_figures_are_reproduced_from_the_evidence() {
    let (code, stderr) = run(|_, text| text);
    assert_eq!((code, stderr.as_str()), (0, ""));
}

#[test]
fn a_figure_with_no_claim_fails() {
    fails_after(
        "README.md",
        "1.28 to 1.43 times",
        "2 to 3 times",
        "2 to 3 times",
    );
    fails_after("README.md", "30 trials", "40 trials", "40 trials");
}

#[test]
fn a_pass_count_the_record_no_longer_shows_fails() {
    fails_after(
        "docs/evidence/k1-private-decision/results.md",
        "| worktrees | 5 | none | 0 of 5",
        "| worktrees | 5 | none | 1 of 5",
        "k1-baselines-fail",
    );
}

#[test]
fn a_token_ratio_the_record_no_longer_shows_fails() {
    fails_after(
        "docs/evidence/k1-shared-checkout-n10/results.md",
        "| 327102 |",
        "| 182492 |",
        "k1-one-checkout",
    );
}

#[test]
fn a_claim_whose_record_does_not_give_its_report_command_fails() {
    fails_after(
        "docs/evidence/k1-shared-checkout-n10/README.md",
        "matrix.py report OUT --output results.md",
        "matrix.py report --output results.md",
        "k1-one-checkout",
    );
}
