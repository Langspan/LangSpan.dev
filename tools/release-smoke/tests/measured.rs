#![cfg(unix)]

use release_smoke::packaged::host_home_leak;
use release_smoke::perf;
use std::path::PathBuf;
use std::time::Duration;

fn candidate() -> PathBuf {
    let binary = std::env::var_os("LANGSPAN_SMOKE_BINARY").expect(
        "set LANGSPAN_SMOKE_BINARY to a release build of langspan, such as target/release/langspan",
    );
    std::path::absolute(binary).unwrap()
}

#[test]
#[ignore = "measures the candidate; set LANGSPAN_SMOKE_BINARY and pass --ignored"]
fn a_ceiling_below_the_measured_time_fails_and_record_only_passes() {
    let dir = std::env::temp_dir().join(format!("release-smoke-perf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tight = dir.join("tight.tsv");
    std::fs::write(&tight, "startup\t0\tenforced\nreplay\t0\tenforced\n").unwrap();
    let options = |ceilings: PathBuf| perf::Options {
        candidate: candidate(),
        gate_checks: None,
        ceilings,
        runs: 3,
        clock: perf::Clock::Fixed(Duration::from_millis(16)),
    };
    let measured = perf::measure(&options(tight)).unwrap();
    assert!(
        measured
            .over
            .iter()
            .any(|over| over.starts_with("startup took")),
        "{:?}",
        measured.over
    );
    let record_only = dir.join("record_only.tsv");
    std::fs::write(
        &record_only,
        "startup\t0\trecord-only\nreplay\t0\trecord-only\n",
    )
    .unwrap();
    let recorded = perf::measure(&options(record_only)).unwrap();
    assert!(recorded.over.is_empty(), "{:?}", recorded.over);
    assert_eq!(
        recorded
            .rows
            .iter()
            .map(|row| row.metric.as_str())
            .collect::<Vec<_>>(),
        ["startup", "replay"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "measures the candidate; set LANGSPAN_SMOKE_BINARY and pass --ignored"]
fn the_ceiling_check_judges_the_injected_time_not_the_wall_clock() {
    let options = |millis| perf::Options {
        candidate: candidate(),
        gate_checks: None,
        ceilings: perf::default_ceilings(),
        runs: 3,
        clock: perf::Clock::Fixed(Duration::from_millis(millis)),
    };
    let measured = perf::measure(&options(16)).unwrap();
    assert_eq!(
        measured.over,
        ["replay took 16 ms (median), over its enforced ceiling of 15 ms"]
    );
    let replay = measured
        .rows
        .iter()
        .find(|row| row.metric == "replay")
        .unwrap();
    assert_eq!(replay.measured_ms, 16);

    let measured = perf::measure(&options(4)).unwrap();
    assert!(measured.over.is_empty(), "{:?}", measured.over);
    assert_eq!(measured.rows.len(), 2);
    for row in measured.rows {
        assert_eq!(row.measured_ms, 4, "{}", row.metric);
    }
}

#[test]
fn npms_stack_trace_through_its_own_files_under_the_host_home_is_not_a_leak() {
    let home = "/Users/runner";
    let node_bin = PathBuf::from("/Users/runner/hostedtoolcache/node/22.18.0/arm64/bin");
    let passed_in = [node_bin, PathBuf::from("/usr/bin"), PathBuf::from("/bin")];
    let said = "npm error code ECONNREFUSED
npm error syscall connect
npm error errno ECONNREFUSED
npm error FetchError: request to http://127.0.0.1:9/langspan failed, reason: connect ECONNREFUSED 127.0.0.1:9
npm error     at ClientRequest.<anonymous> (/Users/runner/hostedtoolcache/node/22.18.0/arm64/lib/node_modules/npm/node_modules/minipass-fetch/lib/index.js:130:14)
npm error     at ClientRequest.emit (node:events:518:28)
npm error     at emitErrorEvent (node:_http_client:104:11)
npm error     at _destroy (node:_http_client:898:9)
npm error     at onSocketNT (node:_http_client:918:5)
npm error     at process.processTicksAndRejections (node:internal/process/task_queues:91:21) {
npm error   code: 'ECONNREFUSED',
npm error   errno: 'ECONNREFUSED',
npm error   syscall: 'connect',
npm error   address: '127.0.0.1',
npm error   port: 9,
npm error   type: 'system'
npm error }
npm error
npm error If you are behind a proxy, please make sure that the
npm error 'proxy' config is set properly.  See: 'npm help config'
npm error A complete log of this run can be found in: /private/tmp/rs-10857-2/user/.npm/_logs/2026-12-10T23_22_37_964Z-debug-0.log
";
    assert!(
        !host_home_leak(said, home, &passed_in),
        "npm's own package files beside the passed-in node bin dir are not a host-home leak"
    );
    assert!(host_home_leak(
        "npm error enoent /Users/runner/hostedtoolcache/node/22.18.0/arm64/lib/node_modules/other/x.js",
        home,
        &passed_in
    ));
    assert!(host_home_leak(
        "npm error read /Users/runner/.npmrc",
        home,
        &passed_in
    ));
}
