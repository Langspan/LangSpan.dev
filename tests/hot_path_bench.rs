//! The hot-path latency benchmark in `benchmarks/hot-path/` (issue #762), run
//! at a small size against the `langspan` binary this checkout builds. A real
//! Git repository, a real coordinator on a Unix socket and real hook child
//! processes: the point is that every timed path still reaches the
//! coordinator, because the script fails on a hook reply with the wrong
//! coverage. The timings themselves are not asserted; load decides them.

use std::process::Command;

const PATHS: [&str; 7] = [
    "process_floor",
    "prompt",
    "read",
    "write_check",
    "write_done",
    "status",
    "status_mine",
];

#[test]
fn every_timed_path_reaches_the_coordinator() {
    // A Unix socket path is limited to about 100 bytes, so the base is short.
    // On Windows the named pipe's name does not depend on path length.
    #[cfg(unix)]
    let root = std::path::PathBuf::from("/tmp");
    #[cfg(not(unix))]
    let root = std::env::temp_dir();
    let base = root.join(format!("hb{}", std::process::id()));
    assert!(
        std::fs::create_dir_all(&base).is_ok(),
        "create {}",
        base.display()
    );
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/benchmarks/hot-path/bench.py");
    let out = Command::new("python3")
        .args([
            "-I",
            "-B",
            script,
            "--langspan",
            env!("CARGO_BIN_EXE_langspan"),
        ])
        .arg("--base")
        .arg(&base)
        .args([
            "--files",
            "40",
            "--dirty",
            "6",
            "--peers",
            "3",
            "--samples",
            "3",
        ])
        .output();
    let _ = std::fs::remove_dir_all(&base);
    let Ok(out) = out else {
        panic!("python3 3.9 or later is required on PATH")
    };
    assert!(
        out.status.success(),
        "bench failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let paths = &report["builds"][0]["paths"];
    for name in PATHS {
        assert_eq!(paths[name]["n"], 3, "{name} has three samples: {report}");
        assert!(
            paths[name]["p50_ms"].as_f64().unwrap_or(0.0) > 0.0,
            "{name} was timed"
        );
    }
}

/// The notice latency benchmark (issue #896): a real coordinator on its
/// Unix socket, because the time to cross it is what is measured. The script
/// fails unless every sample's write comes back held by the change.
// Unix only: `notice_latency.py` connects directly to `daemon.sock` over
// `socket.AF_UNIX` and reads `os.getloadavg()`; Windows serves a named pipe
// without `daemon.sock` (issue #962).
#[cfg(unix)]
#[test]
fn every_notice_latency_sample_ends_in_the_hold() {
    let base = std::path::PathBuf::from(format!("/tmp/nl{}", std::process::id()));
    assert!(
        std::fs::create_dir_all(&base).is_ok(),
        "create {}",
        base.display()
    );
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/benchmarks/hot-path/notice_latency.py"
    );
    let out = Command::new("python3")
        .args([
            "-I",
            "-B",
            script,
            "--langspan",
            env!("CARGO_BIN_EXE_langspan"),
        ])
        .arg("--base")
        .arg(&base)
        .args(["--samples", "3"])
        .output();
    let _ = std::fs::remove_dir_all(&base);
    let Ok(out) = out else {
        panic!("python3 3.9 or later is required on PATH")
    };
    assert!(
        out.status.success(),
        "bench failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    assert_eq!(report["samples"], 3, "{report}");
    assert!(
        report["steps"]["notice_to_hold"]["p50_ms"]
            .as_f64()
            .unwrap_or(0.0)
            > 0.0,
        "{report}"
    );
}
