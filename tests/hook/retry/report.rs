use super::*;
use std::path::Path;

fn observe_edit(f: &Fixture, state: &Path, coverage: &str) {
    fs::write(f.root().join("a.txt"), "hello world\n").unwrap();
    let post = f.event("PostToolUse", ALICE, "edit", "a.txt");
    for _ in 0..2 {
        let run = f.hook_at(&post, state, BUDGET_MS, false);
        assert_eq!(run.coverage, coverage, "{}", run.detail);
    }
}

fn check_report(f: &Fixture, admitted: usize, unadmitted: usize) {
    let events = f.events();
    assert_eq!(granted(&events), admitted);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::OperationObserved { .. }))
            .count(),
        1
    );
    let (code, out, err) = support::cli(&f.state_dir(), &["report", "demo", "--json"]);
    assert_eq!(code, 0, "{err}");
    let json: Value = serde_json::from_str(&out).unwrap();
    let report = &json["outcome"]["report"];
    for rows in ["sessions", "hosts"] {
        let [row] = report[rows].as_array().unwrap().as_slice() else {
            panic!("expected a single {rows} row: {report}");
        };
        assert_eq!(row["counts"]["edits_admitted"], admitted);
        assert_eq!(row["counts"]["edits_observed_unadmitted"], unadmitted);
    }
}

#[test]
fn report_excludes_the_edit_admitted_when_reader_capacity_returns() {
    let mut f = Fixture::new();
    start_with_reader_gate(&mut f);
    let proxy = f.base.join("proxy");
    support::private_dir(&proxy);
    let pre = f.event("PreToolUse", ALICE, "edit", "a.txt");
    let mut saw_busy = false;
    with_full_reader(&f, |release| {
        with_reader(
            &proxy,
            |request| {
                let reply = client::call(&f.state_dir(), request).unwrap();
                if matches!(request.command, Command::WorkspaceRegister { .. })
                    && reply.outcome == busy(request).outcome
                {
                    saw_busy = true;
                    release();
                }
                Some(reply)
            },
            || {
                let start = Instant::now();
                let run = f.hook_at(&pre, &proxy, BUDGET_MS, false);
                assert_eq!(run.coverage, "admitted", "{}", run.detail);
                assert!(start.elapsed() <= Duration::from_millis(BUDGET_MS));
                observe_edit(&f, &proxy, "observed");
            },
        );
    });
    assert!(saw_busy);
    check_report(&f, 1, 0);
}

#[test]
fn report_counts_the_edit_once_after_the_busy_reader_deadline() {
    let mut f = Fixture::new();
    start_with_reader_gate(&mut f);
    let pre = f.event("PreToolUse", ALICE, "edit", "a.txt");
    with_full_reader(&f, |release| {
        let start = Instant::now();
        let run = f.hook_at(&pre, &f.state_dir(), BUDGET_MS, false);
        let elapsed = start.elapsed();
        release();
        assert!(
            elapsed >= Duration::from_millis(BUDGET_MS - 100),
            "{elapsed:?}"
        );
        assert_eq!((run.code, run.stdout.as_str()), (0, ""));
        assert!(
            matches!(run.coverage.as_str(), "unavailable" | "timeout"),
            "{}",
            run.detail
        );
    });
    observe_edit(&f, &f.state_dir(), "observed_unadmitted");
    check_report(&f, 0, 1);
}
