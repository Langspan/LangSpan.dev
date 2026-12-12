use release_smoke::summary;

#[cfg(unix)]
use release_smoke::perf::{self, Ceiling};

#[cfg(unix)]
#[test]
fn the_committed_ceilings_record_every_metric_and_enforce_none() {
    let text = std::fs::read_to_string(perf::default_ceilings()).unwrap();
    let rows = perf::ceilings(&text).unwrap();
    let metrics: Vec<&str> = rows.iter().map(|row| row.metric.as_str()).collect();
    assert_eq!(metrics, perf::METRICS);
    assert!(
        rows.iter()
            .all(|row| !row.enforced && row.ceiling_ms.is_none())
    );
}

#[cfg(unix)]
#[test]
fn a_metric_over_an_enforced_ceiling_fails_and_a_record_only_one_never_does() {
    let ms = std::time::Duration::from_millis;
    let limits = perf::ceilings("startup\t10\tenforced\nreplay\t10\trecord-only\n").unwrap();
    let samples = [ms(30), ms(12), ms(11), ms(40), ms(13)];
    let startup = perf::judge("startup", &samples, &limits);
    assert_eq!(startup.measured_ms, 13, "the median of five samples");
    assert_eq!(
        perf::over(&startup).as_deref(),
        Some("startup took 13 ms (median), over its enforced ceiling of 10 ms")
    );
    assert_eq!(perf::over(&perf::judge("replay", &samples, &limits)), None);
    assert_eq!(
        perf::over(&perf::judge("startup", &[ms(10)], &limits)),
        None
    );
    assert_eq!(
        perf::over(&perf::judge("gate-checks", &samples, &limits)),
        None
    );
}

#[cfg(unix)]
#[test]
fn the_perf_report_is_the_format_the_summary_reads() {
    let limits = vec![Ceiling {
        metric: "startup".into(),
        ceiling_ms: Some(40),
        enforced: true,
    }];
    let rows = vec![
        perf::judge("startup", &[std::time::Duration::from_millis(12)], &limits),
        perf::judge("replay", &[std::time::Duration::from_millis(300)], &limits),
    ];
    let text = perf::render(&rows);
    assert_eq!(
        text,
        "startup\t12\t40\tenforced\nreplay\t300\t-\trecord-only\n"
    );
    assert_eq!(summary::perf(&text).unwrap(), rows);
}

#[cfg(unix)]
#[test]
fn malformed_ceilings_are_refused_with_the_line_at_fault() {
    for (text, wanted) in [
        ("startup\t-\tenforced\n", "enforced but has no ceiling"),
        ("boot\t5\tenforced\n", "\"boot\" is not one of"),
        (
            "startup\t5\trecord-only\nstartup\t6\trecord-only\n",
            "listed twice",
        ),
        ("# header\nstartup\tfast\trecord-only\n", "line 2"),
    ] {
        let error = perf::ceilings(text).unwrap_err();
        assert!(error.contains(wanted), "{text:?}: {error}");
    }
}

#[cfg(unix)]
#[test]
fn the_committed_ceilings_enforce_every_metric_over_the_slowest_ci_median() {
    let ms = std::time::Duration::from_millis;
    let text = std::fs::read_to_string(perf::default_ceilings()).unwrap();
    let rows = perf::ceilings(&text).unwrap();
    let pinned: Vec<(&str, Option<u128>, bool)> = rows
        .iter()
        .map(|row| (row.metric.as_str(), row.ceiling_ms, row.enforced))
        .collect();
    assert_eq!(
        pinned,
        [
            ("startup", Some(20), true),
            ("gate-checks", Some(300), true),
            ("replay", Some(15), true),
        ],
        "issue #1409: each ceiling is about 3x the slowest runner's median"
    );
    for (metric, slowest_ci_median) in [("startup", 5u64), ("gate-checks", 93), ("replay", 4)] {
        let measured = perf::judge(metric, &[ms(slowest_ci_median)], &rows);
        assert_eq!(
            perf::over(&measured),
            None,
            "{metric} at {slowest_ci_median} ms"
        );
        let lowered: Vec<Ceiling> = rows
            .iter()
            .map(|row| Ceiling {
                ceiling_ms: Some(u128::from(slowest_ci_median - 1)),
                ..row.clone()
            })
            .collect();
        let over = perf::over(&perf::judge(metric, &[ms(slowest_ci_median)], &lowered));
        assert!(
            over.is_some_and(|why| why.contains("over its enforced ceiling")),
            "{metric}: a ceiling below the measured median must fail"
        );
    }
}
