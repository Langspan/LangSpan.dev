//! The README's figures are held to the retained evidence by
//! `scripts/claims.py` (issue #885). The script is the subject, so these
//! tests run it as a child process on copies of the real files: a changed
//! figure, a figure with no claim and a changed record must each fail it.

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

#[test]
fn the_readmes_figures_are_reproduced_from_the_evidence() {
    let (code, stderr) = run(|_, text| text);
    assert_eq!((code, stderr.as_str()), (0, ""));
}

#[test]
fn a_figure_with_no_claim_fails() {
    let (code, stderr) = run(|file, text| match file {
        "README.md" => text.replace("1.28 to 1.43 times", "2 to 3 times"),
        _ => text,
    });
    assert_eq!(code, 1);
    assert!(stderr.contains("2 to 3 times"), "{stderr}");
}

#[test]
fn a_claim_the_evidence_no_longer_supports_fails() {
    let (code, stderr) = run(|file, text| match file {
        "docs/evidence/k1-private-decision/results.md" => {
            text.replacen("| failed |", "| passed |", 1)
        }
        _ => text,
    });
    assert_eq!(code, 1);
    assert!(stderr.contains("k1-baselines-fail"), "{stderr}");
}
