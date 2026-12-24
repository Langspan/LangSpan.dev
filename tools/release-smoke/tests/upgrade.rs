#![cfg(unix)]

use release_smoke::packaged::{find_tool, host_home_leak};
use release_smoke::perf;
use release_smoke::proc;
use release_smoke::report::{Status, TOTAL};
use release_smoke::upgrade::{
    self, ARCHIVE, EVENTS_PAGE, MANIFEST, Options, STORE, ScanWatch, archive_owner_problems,
    default_fixture, manifest_value,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[test]
fn the_committed_fixture_names_the_release_that_wrote_it() {
    let manifest = std::fs::read_to_string(default_fixture().join(MANIFEST)).unwrap();
    assert_eq!(
        manifest_value(&manifest, "version").as_deref(),
        default_fixture()
            .file_name()
            .and_then(|name| name.to_str()?.strip_prefix("golden-"))
    );
    assert_eq!(
        manifest_value(&manifest, "workspace").as_deref(),
        Some("app")
    );
    assert!(manifest_value(&manifest, "root").is_some());
    let size = std::fs::metadata(default_fixture().join(ARCHIVE))
        .unwrap()
        .len();
    assert!(size < 50_000, "the fixture archive grew to {size} bytes");
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("release-smoke-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_committed_fixture_names_no_owner_and_no_login() {
    let dir = scratch("fixture-owner");
    let login = std::env::var("USER").unwrap_or_default();
    let problems = archive_owner_problems(&default_fixture().join(ARCHIVE), &dir, &login).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(problems, Vec::<String>::new());
}

#[test]
fn an_archive_packed_with_the_hosts_names_fails_the_owner_check() {
    let dir = scratch("host-owner");
    std::fs::write(dir.join("file.txt"), "x").unwrap();
    ok(Command::new(find_tool("tar").unwrap())
        .current_dir(&dir)
        .arg("-czf")
        .arg("host.tar.gz")
        .arg("file.txt"));
    let login = std::env::var("USER").unwrap_or_default();
    let problems = archive_owner_problems(&dir.join("host.tar.gz"), &dir, &login).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(
        problems
            .iter()
            .any(|problem| problem.contains("owner name")),
        "{problems:?}"
    );
}

fn page(events: &[(u64, &str)]) -> String {
    let events: Vec<String> = events
        .iter()
        .map(|(seq, kind)| format!(r#"{{"seq":{seq},"event":{{"type":"{kind}"}}}}"#))
        .collect();
    format!(
        r#"{{"outcome":{{"type":"events","events":[{}]}}}}"#,
        events.join(",")
    )
}

#[test]
fn a_scan_counts_only_once_it_follows_the_move() {
    let mut watch = ScanWatch::default();
    assert_eq!(watch.read(&page(&[(1, "workspace_git_observed")])), 1);
    assert!(!watch.scanned);
    let mut watch = ScanWatch::default();
    watch.read(&page(&[
        (1, "workspace_moved"),
        (2, "workspace_git_observed"),
    ]));
    assert!(watch.scanned);
    let mut watch = ScanWatch::default();
    watch.read(&page(&[
        (1, "workspace_git_observed"),
        (2, "workspace_moved"),
    ]));
    assert!(watch.moved && !watch.scanned);
}

#[test]
fn the_scan_wait_pages_past_a_full_page_and_carries_the_move_across_pages() {
    let mut watch = ScanWatch::default();
    let first: Vec<(u64, &str)> = (1..=EVENTS_PAGE as u64)
        .map(|seq| {
            if seq == EVENTS_PAGE as u64 {
                (seq, "workspace_moved")
            } else {
                (seq, "note_saved")
            }
        })
        .collect();
    assert_eq!(watch.read(&page(&first)), EVENTS_PAGE);
    assert_eq!(watch.after, EVENTS_PAGE as u64);
    assert!(watch.moved && !watch.scanned);
    assert_eq!(watch.read(&page(&[])), 0);
    assert_eq!(watch.after, EVENTS_PAGE as u64);
    watch.read(&page(&[(EVENTS_PAGE as u64 + 1, "workspace_git_observed")]));
    assert!(watch.scanned);
    assert_eq!(watch.after, EVENTS_PAGE as u64 + 1);
}

fn candidate() -> PathBuf {
    let binary = std::env::var_os("LANGSPAN_SMOKE_BINARY").expect(
        "set LANGSPAN_SMOKE_BINARY to a release build of langspan, such as target/release/langspan",
    );
    std::path::absolute(binary).unwrap()
}

fn ok(command: &mut Command) {
    proc::run(command, Duration::from_secs(120))
        .unwrap()
        .require_success()
        .unwrap();
}

fn damaged(name: &str, damage: impl FnOnce(&mut Vec<u8>)) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("release-smoke-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let unpacked = dir.join("unpacked");
    std::fs::create_dir_all(&unpacked).unwrap();
    let tar = find_tool("tar").unwrap();
    ok(Command::new(&tar)
        .arg("-xzf")
        .arg(default_fixture().join(ARCHIVE))
        .arg("-C")
        .arg(&unpacked));
    let store = unpacked.join(STORE);
    let mut bytes = std::fs::read(&store).unwrap();
    damage(&mut bytes);
    std::fs::write(&store, bytes).unwrap();
    let fixture = dir.join("fixture");
    std::fs::create_dir_all(&fixture).unwrap();
    std::fs::copy(default_fixture().join(MANIFEST), fixture.join(MANIFEST)).unwrap();
    ok(Command::new(&tar)
        .arg("-czf")
        .arg(fixture.join(ARCHIVE))
        .arg("-C")
        .arg(&unpacked)
        .arg(STORE));
    fixture
}

fn upgrade(fixture: &Path) -> release_smoke::packaged::Outcome {
    upgrade::run(&Options {
        candidate: candidate(),
        fixture: fixture.to_owned(),
        from_npm_latest: false,
        npm_registry: None,
        keep: false,
    })
}

fn failed(outcome: &release_smoke::packaged::Outcome) -> (String, String) {
    let step = outcome
        .steps
        .iter()
        .find(|step| step.step != TOTAL && step.status == Status::Fail)
        .unwrap_or_else(|| panic!("no step failed: {:#?}", outcome.steps));
    let _ = std::fs::remove_dir_all(&outcome.base);
    (step.step.clone(), step.detail.clone())
}

#[test]
#[ignore = "runs the candidate on the golden store; set LANGSPAN_SMOKE_BINARY and pass --ignored"]
fn the_candidate_reads_the_golden_store_and_runs_doctor_and_replay_cleanly() {
    let outcome = upgrade(&default_fixture());
    assert_eq!(outcome.error, None, "{:#?}", outcome.steps);
    let names: Vec<&str> = outcome.steps.iter().map(|s| s.step.as_str()).collect();
    assert_eq!(
        names,
        [
            "candidate",
            "restore",
            "events-verify",
            "replay-before-start",
            "daemon",
            "relocate",
            "doctor",
            "replay",
            "daemon-stop",
            TOTAL
        ]
    );
}

#[test]
#[ignore = "runs the candidate on the golden store; set LANGSPAN_SMOKE_BINARY and pass --ignored"]
fn a_store_from_a_newer_schema_fails() {
    let fixture = damaged("schema", |bytes| {
        bytes[60..64].copy_from_slice(&99u32.to_be_bytes());
    });
    let (step, detail) = failed(&upgrade(&fixture));
    assert_eq!(step, "events-verify", "{detail}");
    assert!(detail.contains("schema version 99"), "{detail}");
    let _ = std::fs::remove_dir_all(fixture.parent().unwrap());
}

#[test]
#[ignore = "runs the candidate on the golden store; set LANGSPAN_SMOKE_BINARY and pass --ignored"]
fn a_store_with_a_mutated_field_fails() {
    let fixture = damaged("field", |bytes| {
        let needle = b"golden note";
        let mut found = 0;
        for start in 0..bytes.len().saturating_sub(needle.len()) {
            if &bytes[start..start + needle.len()] == needle {
                bytes[start + 8] = b'N';
                found += 1;
            }
        }
        assert!(found > 0, "the fixture holds no golden note");
    });
    let (step, detail) = failed(&upgrade(&fixture));
    assert_eq!(step, "events-verify", "{detail}");
    let _ = std::fs::remove_dir_all(fixture.parent().unwrap());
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
        fixture: default_fixture(),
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
        fixture: default_fixture(),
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
#[ignore = "needs npm; set LANGSPAN_SMOKE_BINARY and pass --ignored"]
fn the_npm_latest_mode_skips_with_a_reason_when_the_registry_is_unreachable() {
    let outcome = upgrade::run_from_npm_latest(&Options {
        candidate: candidate(),
        fixture: default_fixture(),
        from_npm_latest: true,
        npm_registry: Some("http://127.0.0.1:9/".into()),
        keep: false,
    });
    assert_eq!(outcome.error, None, "{:#?}", outcome.steps);
    let total = outcome.steps.last().unwrap();
    assert_eq!((total.step.as_str(), total.status), (TOTAL, Status::Skip));
    assert!(
        total.detail.contains("npm could not reach the registry"),
        "{}",
        total.detail
    );
    assert!(!outcome.base.exists());
}

#[test]
fn only_an_unreachable_registry_counts_as_a_skip() {
    let offline = "npm error code ECONNREFUSED\nnpm error syscall connect\nnpm error errno ECONNREFUSED\nnpm error FetchError: request to http://127.0.0.1:9/langspan failed";
    assert!(upgrade::npm_unreachable(offline));
    assert!(upgrade::npm_unreachable(
        "npm error code ENOTFOUND\nnpm error network request to https://registry.npmjs.org/langspan failed"
    ));
    assert!(upgrade::npm_unreachable("npm error code EAI_AGAIN"));
    assert!(!upgrade::npm_unreachable(
        "npm error code E404\nnpm error 404 Not Found - GET http://127.0.0.1:4873/langspan - not_found"
    ));
    assert!(!upgrade::npm_unreachable(
        "npm error code E401\nnpm error Unable to authenticate, need: Basic"
    ));
    assert!(!upgrade::npm_unreachable("npm error code ENEEDAUTH"));
    assert!(!upgrade::npm_unreachable("npm error code E403 ECONNRESET"));
    assert!(!upgrade::npm_unreachable("npm error code EJSONPARSE"));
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
    assert!(upgrade::npm_unreachable(said));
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

fn registry_answering(status: &'static str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buffer[..n]),
                }
            }
            let body = r#"{"error":"refused by the test registry"}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://{address}/")
}

fn npm_latest_against(registry: String) -> release_smoke::packaged::Outcome {
    upgrade::run_from_npm_latest(&Options {
        candidate: PathBuf::from("/nonexistent/langspan"),
        fixture: default_fixture(),
        from_npm_latest: true,
        npm_registry: Some(registry),
        keep: false,
    })
}

#[test]
#[ignore = "needs npm; pass --ignored"]
fn the_npm_latest_mode_fails_with_npms_message_when_the_package_is_not_found() {
    let outcome = npm_latest_against(registry_answering("404 Not Found"));
    let (step, error) = failed(&outcome);
    assert_eq!(step, "npm-latest");
    assert!(error.contains("E404"), "{error}");
}

#[test]
#[ignore = "needs npm; pass --ignored"]
fn the_npm_latest_mode_fails_with_npms_message_when_the_registry_refuses_access() {
    let outcome = npm_latest_against(registry_answering("401 Unauthorized"));
    let (step, error) = failed(&outcome);
    assert_eq!(step, "npm-latest");
    assert!(error.contains("E401"), "{error}");
}
