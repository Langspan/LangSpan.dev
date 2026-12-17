//! The README states figures only in the block `gate-checks gen-docs`
//! renders from `docs/claims.json` (issue #885; that rendering is tested in
//! `tools/gate-checks/tests/gen_docs.rs`). `gate-checks claims` is the subject
//! here, so these tests run it as a child process on copies of the real
//! files: a figure outside that block and a claim whose report command the
//! record doesn't give must each fail it.

mod support;

use std::fs;
use std::path::Path;

const FILES: &[&str] = &[
    "README.md",
    "docs/claims.json",
    "docs/evidence/k1-private-decision/README.md",
    "docs/evidence/k1-shared-checkout-n10/README.md",
];

/// Copies the files the check reads into a temporary root, lets `edit`
/// change one of them, and returns the check's exit code and stderr.
fn run(edit: impl Fn(&str, String) -> String) -> (i32, String) {
    let dir = support::scratch_dir("ls-claims");
    for file in FILES {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file))
            .expect("repository file");
        let to = dir.join(file);
        fs::create_dir_all(to.parent().expect("parent")).expect("create directory");
        fs::write(to, edit(file, text)).expect("write copy");
    }
    let out = support::gate_checks_command("claims")
        .arg(&dir)
        .output()
        .expect("gate-checks claims runs");
    fs::remove_dir_all(&dir).expect("remove copy");
    (
        out.status.code().expect("exit code"),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Runs the check with `from` replaced by `to` once in `file`, and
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
fn the_real_readme_and_records_pass() {
    let (code, stderr) = run(|_, text| text);
    assert_eq!((code, stderr.as_str()), (0, ""));
}

#[test]
fn readme_comparisons_identify_the_study_that_produced_each_ratio() {
    let readme = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md"))
        .expect("repository README");
    for (ratio, study, date, build) in [
        (
            "1.25 to 1.54",
            "docs/evidence/k1-private-decision/README.md",
            "29 Nov 2026",
            "0c32b413",
        ),
        (
            "1.79 times",
            "docs/evidence/k1-shared-checkout-n10/README.md",
            "30 Nov 2026",
            "7a7a57da",
        ),
    ] {
        let measured = readme
            .split_once("## What we\'ve measured\n")
            .unwrap()
            .1
            .split_once("\n## ")
            .unwrap()
            .0;
        let paragraph = measured
            .split("\n\n")
            .find(|paragraph| paragraph.contains(ratio))
            .expect("the historical token comparison remains visible");
        assert!(
            paragraph.contains(&format!("]({study})")) && {
                let record =
                    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(study)).unwrap();
                record.contains(date) && record.contains(build)
            },
            "attribute {ratio} to its study on {date} at {build}"
        );
    }
}

#[test]
fn linked_public_measurements_have_dated_audit_rows() {
    let audit = include_str!("../docs/plans/public-figures-audit.md");
    for (location, figure, date) in [
        (
            "usage/connect-a-native-agent.md",
            "2,603",
            "25 November 2026",
        ),
        ("IMPLEMENTATION_STATUS.md", "13.51", "25 November 2026"),
        ("IMPLEMENTATION_STATUS.md", "2.61", "24 November 2026"),
        (
            "0026-commit-guard-and-commit-mine.md",
            "142",
            "26 November 2026",
        ),
        ("0028-line-ownership.md", "60.3", "25 November 2026"),
        ("0065-delivery-pipeline.md", "134.594", "4 December 2026"),
    ] {
        assert!(
            audit.lines().any(|row| row.starts_with('|')
                && row.contains(location)
                && row.contains(figure)
                && row.contains(date)),
            "missing audit row for {figure} in {location} ({date})"
        );
    }
}

#[test]
fn a_figure_outside_the_generated_block_fails() {
    fails_after(
        "README.md",
        "## Without LangSpan",
        "It passed 3 of 4 trials, 2 to 3 times faster.\n\n## Without LangSpan",
        "3 of 4",
    );
    fails_after(
        "README.md",
        "## Documentation",
        "40 trials.\n\n## Documentation",
        "40 trials",
    );
    fails_after("README.md", "## FAQ", "8 of 9 trials.\n\n## FAQ", "8 of 9");
    fails_after(
        "README.md",
        "<!-- end generated -->",
        "<!-- end generated -->\n\nIt used 40 trials.",
        "40 trials",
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
