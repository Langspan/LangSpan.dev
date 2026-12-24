//! The hot-path latency benchmark (issue #762), run at a small size against
//! the `langspan` binary this checkout builds. A real Git repository, a real
//! coordinator on a Unix socket and real hook child processes: the point is
//! that every timed path still reaches the coordinator, because the harness
//! fails on a hook reply with the wrong coverage. The timings themselves are
//! not asserted; load decides them.

use crate::support;

#[path = "hot_path_bench/bench.rs"]
mod bench;
#[cfg(unix)]
#[path = "hot_path_bench/notice.rs"]
mod notice;

use std::path::Path;

fn flags(langspan: &str, base: &Path, words: &[&str]) -> bench::Flags {
    let mut all: Vec<String> = vec![
        "--langspan".to_owned(),
        langspan.to_owned(),
        "--base".to_owned(),
        base.to_string_lossy().into_owned(),
    ];
    all.extend(words.iter().map(|word| (*word).to_owned()));
    bench::Flags::parse(&all, || unreachable!())
}

#[test]
fn every_timed_path_reaches_the_coordinator() {
    let base = support::scratch_dir("hb");
    let report = bench::hot_path(&flags(
        env!("CARGO_BIN_EXE_langspan"),
        &base,
        &[
            "--files",
            "40",
            "--dirty",
            "6",
            "--peers",
            "3",
            "--samples",
            "3",
        ],
    ));
    let _ = std::fs::remove_dir_all(&base);
    let report = report.unwrap_or_else(|error| panic!("bench failed: {error}"));
    let paths = &report["builds"][0]["paths"];
    for name in bench::PATHS {
        assert_eq!(paths[name]["n"], 3, "{name} has three samples: {report}");
        assert!(
            paths[name]["p50_ms"].as_f64().unwrap_or(0.0) > 0.0,
            "{name} was timed"
        );
    }
}

/// The notice latency benchmark (issue #896): a real coordinator on its
/// Unix socket, because the time to cross it is what is measured. The harness
/// fails unless every sample's write comes back held by the change.
#[cfg(unix)]
#[test]
fn every_notice_latency_sample_ends_in_the_hold() {
    let base = support::scratch_dir("nl");
    let report = notice::notice_latency(&flags(
        env!("CARGO_BIN_EXE_langspan"),
        &base,
        &["--samples", "3"],
    ));
    let _ = std::fs::remove_dir_all(&base);
    let report = report.unwrap_or_else(|error| panic!("bench failed: {error}"));
    assert_eq!(report["samples"], 3, "{report}");
    assert!(
        report["steps"]["notice_to_hold"]["p50_ms"]
            .as_f64()
            .unwrap_or(0.0)
            > 0.0,
        "{report}"
    );
}

#[cfg(unix)]
#[test]
fn both_benchmarks_reject_an_overlong_base_before_creating_anything() {
    let scratch = support::scratch_dir("hl");
    let base = scratch.join("a".repeat(95));
    std::fs::create_dir(&base).unwrap();
    let missing = "/nonexistent/langspan";
    let hot_path = bench::hot_path(&flags(
        missing,
        &base,
        &[
            "--files",
            "10",
            "--dirty",
            "2",
            "--peers",
            "1",
            "--samples",
            "1",
        ],
    ));
    let notice = notice::notice_latency(&flags(missing, &base, &["--samples", "1"]));
    let left = std::fs::read_dir(&base).unwrap().count();
    let _ = std::fs::remove_dir_all(&scratch);
    for refused in [hot_path, notice] {
        assert!(
            refused.as_ref().is_err_and(|error| error.contains("100")),
            "{refused:?}"
        );
    }
    assert_eq!(left, 0);
}

#[test]
#[ignore = "the full-size hot-path benchmark; flags in LANGSPAN_HOT_PATH_BENCH"]
fn hot_path_at_full_size() {
    let flags = bench::Flags::from_env("LANGSPAN_HOT_PATH_BENCH", env!("CARGO_BIN_EXE_langspan"));
    let report = bench::hot_path(&flags).unwrap_or_else(|error| panic!("{error}"));
    flags.emit(&report);
}

#[cfg(unix)]
#[test]
#[ignore = "the full-size notice latency benchmark; flags in LANGSPAN_NOTICE_LATENCY_BENCH"]
fn notice_latency_at_full_size() {
    let flags = bench::Flags::from_env(
        "LANGSPAN_NOTICE_LATENCY_BENCH",
        env!("CARGO_BIN_EXE_langspan"),
    );
    let report = notice::notice_latency(&flags).unwrap_or_else(|error| panic!("{error}"));
    flags.emit(&report);
}
