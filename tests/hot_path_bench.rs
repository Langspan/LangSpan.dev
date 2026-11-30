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
    let base = std::path::PathBuf::from(format!("/tmp/hb{}", std::process::id()));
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
