use super::bench::{self, Flags, percentile, round2};
use crate::support;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

const STEPS: [&str; 4] = ["observe", "admit", "notice_to_hold", "status"];
const TARGET_P99_MS: f64 = 50.0;

fn call(socket: &Path, request_id: &str, command: &Value) -> Result<Value, String> {
    let frame = json!({"version": 11, "request_id": request_id, "command": command});
    let mut stream = UnixStream::connect(socket).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(format!("{frame}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = Vec::new();
    let mut chunk = [0u8; 65536];
    while !reply.ends_with(b"\n") {
        let read = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        reply.extend_from_slice(&chunk[..read]);
    }
    serde_json::from_slice(&reply).map_err(|e| format!("{request_id}: {e}"))
}

fn outcome(reply: &Value, step: &str) -> Result<String, String> {
    reply["outcome"]["type"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            let text: String = reply.to_string().chars().take(400).collect();
            format!("{step} failed: {text}")
        })
}

fn load_average() -> Vec<f64> {
    let text = std::fs::read_to_string("/proc/loadavg").unwrap_or_else(|_| {
        std::process::Command::new("sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default()
    });
    text.split_whitespace()
        .filter_map(|word| word.parse::<f64>().ok())
        .take(3)
        .map(round2)
        .collect()
}

pub fn notice_latency(flags: &Flags) -> Result<Value, String> {
    let [langspan] = flags.langspan.as_slice() else {
        return Err("give --langspan exactly once".to_owned());
    };
    bench::validate_base(&flags.base, "nl")?;
    let base = support::scratch_dir_in(&flags.base, "nl");
    let result = measure(langspan, &base, flags);
    let _ = std::fs::remove_dir_all(&base);
    result
}

fn measure(langspan: &str, base: &Path, flags: &Flags) -> Result<Value, String> {
    let (root, state) = (base.join("r"), base.join("s"));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/api.rs"),
        "pub fn resize(width: u32) -> u32 {\n    width\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/main.rs"),
        "mod api;\nfn main() {\n    api::resize(1);\n}\n",
    )
    .unwrap();
    let _daemon = bench::coordinator(langspan, &state, Duration::from_secs(20));
    let root_text = root.to_string_lossy().into_owned();
    let state_text = state.to_string_lossy().into_owned();
    let setup: [&[&str]; 3] = [
        &["workspace", "add", "bench", &root_text],
        &["session", "start", "changer", "bench"],
        &["session", "start", "dependent", "bench"],
    ];
    for (step, args) in setup.iter().enumerate() {
        let request = format!("setup-{step}");
        let command: Vec<String> = [langspan, "--state-dir", &state_text]
            .iter()
            .chain(args.iter())
            .chain(["--request-id", request.as_str()].iter())
            .map(|word| (*word).to_owned())
            .collect();
        let done = bench::run(&command, None);
        if !done.status.success() {
            return Err(format!(
                "{} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&done.stderr)
            ));
        }
    }
    let socket = state.join("daemon.sock");
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); STEPS.len()];
    let observe = json!({
        "op": "observe_interface", "workspace_id": "bench", "path": "src/api.rs",
        "changes": [{
            "name": "resize",
            "kind": "function",
            "change": "signature_changed",
            "before": "pub fn resize(width: u32) -> u32",
            "after": "pub fn resize(width: u32, height: u32) -> u32",
            "before_arity": {"min": 1, "max": 1, "receiver": false},
            "after_arity": {"min": 2, "max": 2, "receiver": false},
        }],
    });
    let edited = json!({
        "op": "observe", "session_id": "changer", "operation_id": "e", "source": "bench",
        "tool": "Edit", "paths": ["src/api.rs"], "result": "succeeded", "lease_id": null,
    });
    outcome(&call(&socket, "edited", &edited)?, "edit")?;
    let samples = flags.number("samples", 1000);
    for i in 0..samples {
        let admit = json!({
            "op": "admit_tool", "session_id": "dependent", "paths": ["src/main.rs"],
            "called": ["resize"],
            "ttl_ms": 30000,
            "operation": {"operation_id": format!("w{i}"), "source": "bench", "tool": "Write",
                          "input_digest": format!("{i:064x}")},
        });
        let start = Instant::now();
        let seen = outcome(&call(&socket, &format!("n{i}"), &observe)?, "observe")?;
        let observed = Instant::now();
        let held = outcome(&call(&socket, &format!("a{i}"), &admit)?, "admit")?;
        let done = Instant::now();
        outcome(
            &call(&socket, &format!("s{i}"), &json!({"op": "status"}))?,
            "status",
        )?;
        let read = done.elapsed();
        if seen != "interface_observed" || held != "interface_held" {
            return Err(format!(
                "sample {i}: observe gave {seen} and admit {held}, wanted interface_observed and interface_held"
            ));
        }
        let row = [observed - start, done - observed, done - start, read];
        for (step, elapsed) in times.iter_mut().zip(row) {
            step.push(elapsed.as_secs_f64() * 1000.0);
        }
        if flags.rows {
            let mut line = serde_json::Map::new();
            for (name, step) in STEPS.iter().zip(&times) {
                let ms = (step.last().unwrap() * 1000.0).round() / 1000.0;
                line.insert((*name).to_owned(), json!(ms));
            }
            line.insert("sample".to_owned(), json!(i));
            eprintln!("{}", Value::Object(line));
        }
    }
    let steps: serde_json::Map<String, Value> = STEPS
        .iter()
        .zip(&times)
        .map(|(name, step)| {
            (
                (*name).to_owned(),
                json!({
                    "p50_ms": round2(percentile(step, 0.50)),
                    "p99_ms": round2(percentile(step, 0.99)),
                    "max_ms": round2(step.iter().copied().fold(f64::MIN, f64::max)),
                }),
            )
        })
        .collect();
    let met = steps["notice_to_hold"]["p99_ms"].as_f64().unwrap() < TARGET_P99_MS;
    let (machine, system) = bench::machine();
    Ok(json!({
        "machine": machine,
        "system": system,
        "cpus": std::thread::available_parallelism().map_or(0, usize::from),
        "load_average": load_average(),
        "version": bench::version(langspan),
        "samples": samples,
        "target_p99_ms": TARGET_P99_MS as u64,
        "steps": steps,
        "met": met,
    }))
}
