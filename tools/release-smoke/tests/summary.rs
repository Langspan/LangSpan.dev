use release_smoke::report::{self, Status, Step};
use release_smoke::summary::{self, Inputs, StateChart};

fn step(suite: &str, name: &str, status: Status, millis: u128, detail: &str) -> Step {
    Step {
        suite: suite.into(),
        step: name.into(),
        status,
        millis,
        detail: detail.into(),
    }
}

#[test]
fn with_no_inputs_every_item_reads_unavailable() {
    assert_eq!(
        summary::render(&Inputs::default()),
        "### Verification summary\n\n\
         - **Target:** unavailable\n\
         - **Commit range:** unavailable\n\
         - **Artifacts (SHA-256):** unavailable\n\
         - **Packaged-binary smoke:** unavailable\n\
         - **Upgrade smoke:** unavailable\n\
         - **Upgrade from `langspan@latest`:** unavailable\n\
         - **Perf ratchets:** `startup` unavailable; `gate-checks` unavailable; `replay` unavailable\n\
         - **State chart (stateright) diff:** unavailable\n\
         - **`ledger-nightly` flake rate:** unavailable\n\
         - **`trunk` reverts, last 7 days:** unavailable\n"
    );
}

#[test]
fn a_full_set_of_inputs_renders_each_item() {
    let digest = "ab".repeat(32);
    let inputs = Inputs {
        target_sha: Some(summary::sha("1234567ABC", "--target-sha").unwrap()),
        previous_sha: Some("89abcde".into()),
        checksums: summary::checksums(&format!("{digest}  langspan-v1.2.3-x.tar.gz\n")).unwrap(),
        smoke: report::parse(&report::render(&[
            step("packaged", "version", Status::Pass, 40, "langspan 1.2.3"),
            step("packaged", "total", Status::Pass, 93_250, "langspan 1.2.3"),
            step("upgrade", "doctor", Status::Fail, 900, "doctor found 1 problem(s)"),
            step("upgrade", "total", Status::Fail, 1_200, "doctor: found 1"),
            step("upgrade-npm-latest", "total", Status::Skip, 3, "no registry"),
        ]))
        .unwrap(),
        perf: summary::perf(
            "startup\t12\t40\tenforced\ngate-checks\t5100\t4000\tenforced\nreplay\t300\t-\trecord-only\n",
        )
        .unwrap(),
        state_chart: Some(StateChart::Unchanged),
        flake_rate: Some("0.4% (2 of 500)".into()),
        reverts: Some(1),
    };
    assert_eq!(
        summary::render(&inputs),
        format!(
            "### Verification summary\n\n\
             - **Target:** `1234567abc`\n\
             - **Commit range:** `89abcde..1234567abc`\n\
             - **Artifacts (SHA-256):**\n  - `{digest}` langspan-v1.2.3-x.tar.gz\n\
             - **Packaged-binary smoke:** pass in 93.2 s\n\
             - **Upgrade smoke:** **fail** in 1.2 s at `doctor`: doctor found 1 problem(s)\n\
             - **Upgrade from `langspan@latest`:** skipped: no registry\n\
             - **Perf ratchets:** `startup` 12 ms of 40 ms ceiling; `gate-checks` 5.1 s, **over** its 4.0 s ceiling; `replay` 300 ms (record only; no ceiling yet)\n\
             - **State chart (stateright) diff:** unchanged\n\
             - **`ledger-nightly` flake rate:** 0.4% (2 of 500)\n\
             - **`trunk` reverts, last 7 days:** 1\n"
        )
    );
}

#[test]
fn a_record_only_metric_shows_its_proposed_ceiling_without_judging_it() {
    let inputs = Inputs {
        perf: summary::perf("startup\t90\t40\trecord-only\n").unwrap(),
        ..Inputs::default()
    };
    assert!(
        summary::render(&inputs).contains("`startup` 90 ms (record only; proposed ceiling 40 ms)"),
        "{}",
        summary::render(&inputs)
    );
}

#[test]
fn malformed_inputs_are_refused_with_the_line_at_fault() {
    let short = summary::checksums("abc  file\n").unwrap_err();
    assert!(short.contains("checksum line 1"), "{short}");
    let fields = summary::perf("startup\t12\n").unwrap_err();
    assert!(fields.contains("perf line 1 has 2"), "{fields}");
    let unceilinged = summary::perf("startup\t12\t-\tenforced\n").unwrap_err();
    assert!(unceilinged.contains("needs a ceiling"), "{unceilinged}");
    let chart = summary::state_chart("maybe").unwrap_err();
    assert!(chart.contains("changed or unchanged"), "{chart}");
    let sha = summary::sha("main", "--target-sha").unwrap_err();
    assert!(sha.contains("--target-sha"), "{sha}");
    let status = report::parse("packaged\ttotal\tok\t1\t\n").unwrap_err();
    assert!(status.contains("line 1"), "{status}");
}

#[test]
fn a_report_survives_a_round_trip_with_tabs_and_newlines_in_its_detail() {
    let steps = [step(
        "packaged",
        "doctor",
        Status::Fail,
        7,
        "one\ttwo\nthree",
    )];
    let parsed = report::parse(&report::render(&steps)).unwrap();
    assert_eq!(
        parsed,
        [step("packaged", "doctor", Status::Fail, 7, "one two three")]
    );
}
