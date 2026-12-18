mod main_red;
mod proc;

use main_red::{MAIN_RED_SECONDS, MainRed};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const TOTAL: u64 = 59;
pub const DISCOVERY: u64 = 3;
const TEST_INTEGRITY_SECONDS: f64 = 3.5;
const CARGO_CHECK_SECONDS: u64 = 55;
const GATE_CHECKS_SECONDS: u64 = 5;
const NODE_MISSING: &str =
    "Node.js is missing from PATH. Install Node.js 22.18 or later to check the TypeScript mirror.";

type Step = (u64, Vec<String>);
type Lane = Vec<Step>;

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Always,
    Workflows,
    Rust,
}

fn policy() -> PathBuf {
    let given = std::env::var_os("LANGSPAN_GATE_CHECKS_POLICY")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    std::fs::canonicalize(&given).unwrap_or(given)
}

fn words(argv: &[&str]) -> Vec<String> {
    proc::words(argv)
}

fn gate_checks(policy: &Path, args: &[&str]) -> Vec<String> {
    let mut argv = vec![
        "bash".to_owned(),
        policy
            .join("scripts/gate-checks.sh")
            .to_string_lossy()
            .into_owned(),
    ];
    argv.extend(words(args));
    argv
}

fn land_target(policy: &Path) -> Result<(String, String), String> {
    let config = policy.join(".langspan/land.json");
    let data: Value = if config.is_file() {
        let text =
            std::fs::read_to_string(&config).map_err(|e| format!("{}: {e}", config.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", config.display()))?
    } else {
        json!({})
    };
    let field = |name: &str, default: &str| {
        data.get(name)
            .and_then(Value::as_str)
            .unwrap_or(default)
            .to_owned()
    };
    Ok((field("remote", "origin"), field("onto", "main")))
}

fn output(argv: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new(argv[0])
        .args(&argv[1..])
        .output()
        .map_err(|e| format!("{}: {e}", argv[0]))?;
    if !out.status.success() {
        return Err(format!("{} exited with {}", argv.join(" "), out.status));
    }
    Ok(out.stdout)
}

fn resolve_base(policy: &Path) -> Result<String, String> {
    if let Some(base) = std::env::var("LANGSPAN_GATE_BASE")
        .ok()
        .filter(|b| !b.is_empty())
    {
        return Ok(base);
    }
    let (remote, onto) = land_target(policy)?;
    let landing = format!("refs/langspan/land/{remote}/{onto}");
    let tracking = format!("refs/remotes/{remote}/{onto}");
    let refs = output(&[
        "git",
        "for-each-ref",
        "--sort=refname",
        "--format=%(refname)",
        &landing,
        &tracking,
    ])?;
    String::from_utf8_lossy(&refs)
        .lines()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| format!("fetch {remote}/{onto} before running tier1"))
}

fn changed_paths(base: &str) -> Result<Vec<String>, String> {
    let diff = output(&[
        "git",
        "diff",
        "--no-renames",
        "--name-only",
        "-z",
        base,
        "HEAD",
        "--",
    ])?;
    Ok(diff
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect())
}

fn rust_input(path: &str) -> bool {
    !(["docs/", "scripts/", ".github/workflows/"]
        .iter()
        .any(|prefix| path.starts_with(prefix))
        || [".md", ".py", ".sh"]
            .iter()
            .any(|suffix| path.ends_with(suffix))
        || path == ".github/actionlint.yaml")
}

fn package_args(paths: &[&str]) -> Result<Vec<String>, String> {
    let metadata: Value = serde_json::from_slice(&output(&[
        "cargo",
        "metadata",
        "--format-version",
        "1",
        "--no-deps",
        "--locked",
    ])?)
    .map_err(|e| format!("cargo metadata: {e}"))?;
    select_packages(&metadata, paths)
}

fn select_packages(metadata: &Value, paths: &[&str]) -> Result<Vec<String>, String> {
    let root = Path::new(metadata["workspace_root"].as_str().unwrap_or_default());
    let mut roots = std::collections::HashMap::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let manifest = Path::new(package["manifest_path"].as_str().unwrap_or_default());
        let dir = manifest
            .parent()
            .and_then(|dir| dir.strip_prefix(root).ok())
            .ok_or_else(|| format!("{} is outside {}", manifest.display(), root.display()))?;
        let has_reverse_dependents = package["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|target| target["kind"].as_array().into_iter().flatten())
            .any(|kind| kind == "lib");
        roots.insert(
            dir.to_path_buf(),
            (
                package["name"].as_str().unwrap_or_default().to_owned(),
                has_reverse_dependents,
            ),
        );
    }
    let mut selected = std::collections::BTreeSet::new();
    for path in paths {
        let first = path.split('/').next().unwrap_or_default();
        let workspace_wide_input = matches!(
            *path,
            "Cargo.toml" | "Cargo.lock" | "clippy.toml" | ".clippy.toml"
        ) || matches!(
            first,
            ".cargo" | ".config" | "rust-toolchain" | "rust-toolchain.toml"
        );
        if workspace_wide_input {
            return Ok(words(&["--workspace"]));
        }
        let parent = Path::new(path)
            .ancestors()
            .skip(1)
            .find(|dir| roots.contains_key(*dir));
        match parent {
            Some(dir) if first == "crates" && (dir.as_os_str().is_empty() || roots[dir].1) => {
                return Ok(words(&["--workspace"]));
            }
            Some(dir) => {
                selected.insert(roots[dir].0.clone());
            }
            None => return Ok(words(&["--workspace"])),
        }
    }
    Ok(selected
        .into_iter()
        .flat_map(|name| ["-p".to_owned(), name])
        .collect())
}

fn contract_steps(paths: &[&str]) -> Vec<Step> {
    let has = |wanted: &str| paths.contains(&wanted);
    let mut steps = Vec::new();
    let core_or_protocol = paths
        .iter()
        .any(|p| p.starts_with("crates/langspan-core/src/") || *p == "src/protocol.rs");
    if core_or_protocol
        || has("crates/langspan-core/tests/golden/error_codes.txt")
        || paths.iter().any(|p| p.starts_with("clients/typescript/"))
    {
        steps.push((
            3,
            words(&[
                "node",
                "--test",
                "clients/typescript/test/rust-source.test.ts",
            ]),
        ));
    }
    let nextest = ["cargo", "nextest", "run", "--locked", "-p"];
    let wire = has("crates/langspan-core/tests/event_vectors.rs")
        || has("crates/langspan-core/tests/tolerant_responses.rs");
    if core_or_protocol
        || wire
        || paths
            .iter()
            .any(|p| p.starts_with("fixtures/") || p.starts_with("src/protocol/"))
    {
        let mut argv = words(&nextest);
        argv.extend(words(&[
            "langspan-core",
            "--test",
            "event_vectors",
            "--test",
            "tolerant_responses",
        ]));
        steps.push((CARGO_CHECK_SECONDS, argv));
    }
    if [
        "src/skill.md",
        "src/skill.rs",
        "src/cli/skill.rs",
        "src/hosts/vendor.rs",
    ]
    .iter()
    .any(|p| has(p))
    {
        let skill = if Path::new("src/cli/skill.rs").is_file() {
            "cli::skill"
        } else {
            "skill"
        };
        let name =
            format!("{skill}::tests::every_form_of_the_always_loaded_skill_is_at_most_3500_bytes");
        let mut argv = words(&nextest);
        argv.extend(words(&[
            "langspan",
            "--lib",
            "-E",
            &format!("test(={name})"),
        ]));
        steps.push((CARGO_CHECK_SECONDS, argv));
    }
    steps
}

fn checks(policy: &Path, macos: bool) -> Vec<(Scope, u64, Vec<String>)> {
    let docs = if macos {
        gate_checks(policy, &["doc-read-set", "--generated-docs"])
    } else {
        gate_checks(policy, &["gen-docs", "--check", "--root", "."])
    };
    vec![
        (Scope::Always, 2, docs),
        (
            Scope::Always,
            2,
            gate_checks(policy, &["knowledge-check", "--check"]),
        ),
        (
            Scope::Always,
            2,
            gate_checks(policy, &["fixed-sleeps", "tests"]),
        ),
        (
            Scope::Always,
            2,
            gate_checks(
                policy,
                &["test-budgets", "tests", "tools/gate-checks/tests"],
            ),
        ),
        (Scope::Workflows, 2, words(&["actionlint", "-shellcheck="])),
        (Scope::Rust, 9, words(&["cargo", "fmt", "--all", "--check"])),
        (Scope::Always, 2, gate_checks(policy, &["model-refs"])),
        (Scope::Always, 2, gate_checks(policy, &["skill-size"])),
        (
            Scope::Always,
            2,
            gate_checks(policy, &["fixed-sleeps", "tools/release-smoke/tests"]),
        ),
        (
            Scope::Always,
            2,
            gate_checks(policy, &["test-budgets", "tools/release-smoke/tests"]),
        ),
    ]
}

fn workflow_files() -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(".github/workflows")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".yml") && !name.ends_with(".lock.yml"))
        .map(|name| format!(".github/workflows/{name}"))
        .collect();
    files.sort();
    files
}

fn plan(paths: &[&str], policy: &Path) -> Result<Vec<Lane>, String> {
    let rust: Vec<&str> = paths.iter().copied().filter(|p| rust_input(p)).collect();
    let workflows = paths
        .iter()
        .any(|p| p.starts_with(".github/workflows/") || *p == ".github/actionlint.yaml");
    let selected: Lane = checks(policy, cfg!(target_os = "macos"))
        .into_iter()
        .filter(|(scope, _, _)| match scope {
            Scope::Rust => !rust.is_empty(),
            Scope::Workflows => workflows,
            Scope::Always => true,
        })
        .map(|(_, seconds, mut argv)| {
            if argv[0] == "actionlint" {
                argv.extend(workflow_files());
            }
            (seconds, argv)
        })
        .collect();
    let cargo = if rust.is_empty() {
        Vec::new()
    } else {
        let mut argv = words(&["cargo", "clippy", "--locked", "--all-targets"]);
        argv.extend(package_args(&rust)?);
        argv.extend(words(&["--", "-D", "warnings"]));
        vec![(CARGO_CHECK_SECONDS, argv)]
    };
    let blocklist = policy.join("scripts/content-blocklist.txt");
    let blocklist = blocklist.to_string_lossy();
    let mut lanes = vec![
        selected,
        cargo,
        vec![(
            GATE_CHECKS_SECONDS,
            gate_checks(policy, &["ratchets", "--check", "."]),
        )],
        vec![(
            GATE_CHECKS_SECONDS,
            gate_checks(
                policy,
                &["content", "--committed", "--blocklist", &blocklist, "."],
            ),
        )],
    ];
    lanes.extend(contract_steps(paths).into_iter().map(|step| vec![step]));
    for dir in ["tools/gate-checks/", "tools/release-smoke/"] {
        if paths.iter().any(|path| path.starts_with(dir)) {
            let manifest = format!("{dir}Cargo.toml");
            lanes.push(vec![(
                9,
                words(&["cargo", "fmt", "--check", "--manifest-path", &manifest]),
            )]);
        }
    }
    Ok(lanes)
}

fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn lead_own_group() {
    unsafe {
        if libc::getpgrp() != libc::getpid() {
            libc::setpgid(0, 0);
        }
    }
}

fn stop(message: &str) -> ! {
    eprintln!("land-gate: {message}");
    unsafe {
        libc::killpg(libc::getpgrp(), libc::SIGKILL);
    }
    std::process::exit(137)
}

fn watchdog(after: Duration, message: &'static str, done: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        if !done.load(Ordering::SeqCst) {
            stop(message);
        }
    });
}

static OUTPUT: Mutex<()> = Mutex::new(());

fn emit(to_stderr: bool, line: &[u8]) {
    let _held = OUTPUT.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = if to_stderr {
        std::io::stderr().lock().write_all(line)
    } else {
        let mut out = std::io::stdout().lock();
        out.write_all(line).and_then(|()| out.flush())
    };
}

fn forward(source: impl Read + Send + 'static, to_stderr: bool) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(source);
        let mut line = Vec::new();
        while reader
            .read_until(b'\n', &mut line)
            .is_ok_and(|read| read > 0)
        {
            emit(to_stderr, &line);
            line.clear();
        }
    })
}

fn run_lane(steps: &Lane) -> Result<(), String> {
    for (seconds, argv) in steps {
        let step = argv.join(" ");
        let utc = utc_now();
        emit(
            false,
            format!("land-gate: {utc} {step} (limit {seconds}s)\n").as_bytes(),
        );
        let start = Instant::now();
        let spawned = Command::new(&argv[0])
            .args(&argv[1..])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if argv[0] == "node" {
                    return Err(NODE_MISSING.to_owned());
                }
                return Err(format!("No such file or directory: '{}'", argv[0]));
            }
            Err(error) => return Err(format!("{}: {error}", argv[0])),
        };
        let forwarders = [
            child.stdout.take().map(|out| forward(out, false)),
            child.stderr.take().map(|err| forward(err, true)),
        ];
        let deadline = start + Duration::from_secs(*seconds);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() >= deadline => {
                    stop(&format!("{step} timed out after {seconds}s"))
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(error) => return Err(format!("{step}: {error}")),
            }
        };
        for forwarder in forwarders.into_iter().flatten() {
            let _ = forwarder.join();
        }
        if !status.success() {
            if argv[0] == "node" {
                emit(
                    true,
                    b"land-gate: Update the TypeScript mirror to match the reported Rust type.\n",
                );
            }
            if argv.iter().any(|arg| arg == "tolerant_responses") {
                emit(
                    true,
                    b"land-gate: If a request or stored event accepts unknown fields, add #[serde(deny_unknown_fields)] to the type at the reported path.\n",
                );
            }
            return Err(format!("{step} failed ({status})"));
        }
        emit(
            false,
            format!(
                "land-gate: {step} passed in {:.2}s\n",
                start.elapsed().as_secs_f64()
            )
            .as_bytes(),
        );
    }
    Ok(())
}

fn compact(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

fn record(fields: &[(&str, Value)]) -> String {
    let body: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("{}:{}", compact(&json!(key)), compact(value)))
        .collect();
    format!("{{{}}}", body.join(","))
}

fn integrity_record(base: &str) -> Option<String> {
    let error = |text: String| {
        record(&[
            ("event", json!("test-integrity")),
            ("base", json!(base)),
            ("error", json!(text)),
        ])
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("ls-tier1-integrity-{}-{nanos}", std::process::id()));
    if let Err(e) = std::fs::create_dir(&dir) {
        return Some(error(e.to_string()));
    }
    let out_path = dir.join("findings.json");
    let checker = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => return Some(error(e.to_string())),
    };
    let argv = vec![
        checker.to_string_lossy().into_owned(),
        "test-integrity".to_owned(),
        "diff".to_owned(),
        "--base".to_owned(),
        base.to_owned(),
        "--deadline".to_owned(),
        format!("{:.1}", TEST_INTEGRITY_SECONDS - 0.5),
        "--json".to_owned(),
        out_path.to_string_lossy().into_owned(),
    ];
    let line = match proc::capture(&argv, Duration::from_secs_f64(TEST_INTEGRITY_SECONDS)) {
        Ok(ran) if matches!(ran.status.code(), Some(0 | 1)) && out_path.is_file() => {
            let data = std::fs::read_to_string(&out_path)
                .map_err(|e| e.to_string())
                .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()));
            match data {
                Ok(data) => {
                    let mut fields = vec![("event", json!("test-integrity"))];
                    let mut missing = None;
                    for key in ["base", "head", "findings"] {
                        match data.get(key) {
                            Some(value) => fields.push((key, value.clone())),
                            None => missing = missing.or(Some(format!("'{key}'"))),
                        }
                    }
                    for key in ["engine", "parse_verdict", "renamed_tests", "engine_warning"] {
                        if let Some(value) = data.get(key) {
                            fields.push((key, value.clone()));
                        }
                    }
                    missing.map_or_else(|| record(&fields), error)
                }
                Err(e) => error(e),
            }
        }
        Ok(ran) => {
            let code = ran.status.code().unwrap_or(-1);
            error(
                ran.stderr
                    .trim()
                    .lines()
                    .next()
                    .map_or_else(|| format!("exit {code}"), str::to_owned),
            )
        }
        Err(proc::Failure::TimedOut) => error(format!(
            "test-integrity timed out after {TEST_INTEGRITY_SECONDS} seconds"
        )),
        Err(proc::Failure::Io(e)) => error(e.to_string()),
    };
    let _ = std::fs::remove_dir_all(&dir);
    Some(line)
}

fn budget_left() -> Duration {
    let total = Duration::from_secs(TOTAL);
    let started = std::env::var("LANGSPAN_GATE_STARTED")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let spent = started.map_or(0, |at| now.saturating_sub(at));
    total.saturating_sub(Duration::from_secs(spent))
}

enum Done {
    Lane(usize, Result<(), String>),
    Red(Result<(), MainRed>),
}

fn run() -> Result<(), String> {
    lead_own_group();
    let start = Instant::now();
    let left = budget_left();
    let discovered = Arc::new(AtomicBool::new(false));
    watchdog(
        Duration::from_secs(DISCOVERY).min(left),
        "path selection timed out",
        discovered.clone(),
    );
    let policy = policy();
    let base = resolve_base(&policy)?;
    let paths = changed_paths(&base)?;
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let lanes = plan(&refs, &policy)?;
    let sums = lanes
        .iter()
        .map(|lane| lane.iter().map(|(s, _)| s).sum::<u64>());
    if DISCOVERY + MAIN_RED_SECONDS > TOTAL || sums.into_iter().any(|sum| DISCOVERY + sum > TOTAL) {
        return Err("declared tier1 lanes exceed the landing budget".into());
    }
    discovered.store(true, Ordering::SeqCst);
    watchdog(
        left.saturating_sub(start.elapsed()),
        "tier1 timed out",
        Arc::new(AtomicBool::new(false)),
    );
    let (remote, _) = land_target(&policy)?;
    let integrity = {
        let base = base.clone();
        std::thread::spawn(move || integrity_record(&base))
    };
    let (sender, results) = mpsc::channel();
    {
        let (sender, base) = (sender.clone(), base.clone());
        std::thread::spawn(move || {
            let _ = sender.send(Done::Red(main_red::check(&remote, &base)));
        });
    }
    let count = lanes.len();
    for (index, lane) in lanes.into_iter().enumerate() {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Done::Lane(index, run_lane(&lane)));
        });
    }
    drop(sender);
    let mut lane_errors: Vec<Option<String>> = vec![None; count];
    let mut red = Ok(());
    for done in results {
        match done {
            Done::Red(Err(MainRed::Open(text))) => stop(&format!("refused: {text}")),
            Done::Red(result) => red = result,
            Done::Lane(index, Err(error)) => lane_errors[index] = Some(error),
            Done::Lane(_, Ok(())) => {}
        }
    }
    if let Some(line) = integrity.join().ok().flatten() {
        println!("{line}");
    }
    if let Some(error) = lane_errors.into_iter().flatten().next() {
        return Err(error);
    }
    if let Err(red) = red {
        eprintln!("land-gate: refused: {}", red.message());
        std::process::exit(1);
    }
    println!("land-gate: passed");
    Ok(())
}

fn print_plan(paths: &[String]) -> Result<(), String> {
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let lanes = plan(&refs, &policy())?;
    let lanes: Vec<Value> = lanes
        .iter()
        .map(|lane| Value::Array(lane.iter().map(|(s, argv)| json!([s, argv])).collect()))
        .collect();
    println!("{}", json!([DISCOVERY, TOTAL, lanes]));
    Ok(())
}

fn failed(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("land-gate: failed: {error}");
            1
        }
    }
}

pub fn main(args: &[String]) -> i32 {
    match args {
        [] => failed(run()),
        [flag, paths @ ..] if flag == "--plan" => failed(print_plan(paths)),
        [flag, base] if flag == "--integrity-record" => {
            if let Some(line) = integrity_record(base) {
                println!("{line}");
            }
            0
        }
        _ => {
            eprintln!("usage: gate-checks tier1 [--plan PATH... | --integrity-record BASE]");
            2
        }
    }
}

pub fn land_target_main(args: &[String]) -> i32 {
    if !args.is_empty() {
        eprintln!("usage: gate-checks land-target");
        return 2;
    }
    match land_target(&policy()) {
        Ok((remote, onto)) => {
            println!("{remote}/{onto}");
            0
        }
        Err(error) => {
            eprintln!("land-gate: failed: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata() -> Value {
        let package = |name: &str, dir: &str, kinds: &[&str]| {
            json!({
                "name": name,
                "manifest_path": format!("/w/{dir}Cargo.toml"),
                "targets": kinds.iter().map(|kind| json!({"kind": [kind]})).collect::<Vec<_>>(),
            })
        };
        json!({
            "workspace_root": "/w",
            "packages": [
                package("langspan", "", &["bin", "lib", "test"]),
                package("langspan-core", "crates/langspan-core/", &["lib", "test"]),
                package("langspan-windows", "crates/langspan-windows/", &["lib"]),
            ],
        })
    }

    fn selected(paths: &[&str]) -> Vec<String> {
        select_packages(&metadata(), paths).unwrap()
    }

    fn assert_workspace(paths: &[&str]) {
        assert_eq!(selected(paths), ["--workspace"], "{paths:?}");
    }

    #[test]
    fn a_change_confined_to_the_root_crate_selects_only_that_package() {
        assert_eq!(selected(&["src/lib.rs"]), ["-p", "langspan"]);
        assert_eq!(
            selected(&["src/cli/mod.rs", "tests/ratchets.rs"]),
            ["-p", "langspan"]
        );
    }

    #[test]
    fn a_library_crate_source_change_lints_the_whole_workspace() {
        assert_workspace(&["crates/langspan-core/src/lib.rs"]);
        assert_workspace(&["src/lib.rs", "crates/langspan-windows/src/acl.rs"]);
    }

    #[test]
    fn a_library_crate_test_or_manifest_change_lints_the_whole_workspace() {
        assert_workspace(&["crates/langspan-core/tests/event_vectors.rs"]);
        assert_workspace(&["crates/langspan-core/Cargo.toml"]);
    }

    #[test]
    fn the_root_manifest_lints_the_whole_workspace() {
        assert_workspace(&["Cargo.toml"]);
    }

    #[test]
    fn the_lockfile_lints_the_whole_workspace() {
        assert_workspace(&["Cargo.lock"]);
    }

    #[test]
    fn clippy_toml_lints_the_whole_workspace() {
        assert_workspace(&["clippy.toml"]);
    }

    #[test]
    fn dot_clippy_toml_lints_the_whole_workspace() {
        assert_workspace(&[".clippy.toml"]);
    }

    #[test]
    fn rust_toolchain_toml_lints_the_whole_workspace() {
        assert_workspace(&["rust-toolchain.toml"]);
    }

    #[test]
    fn legacy_rust_toolchain_file_lints_the_whole_workspace() {
        assert_workspace(&["rust-toolchain"]);
    }

    #[test]
    fn cargo_and_config_dirs_and_unowned_crates_paths_lint_the_whole_workspace() {
        assert_workspace(&[".cargo/config.toml"]);
        assert_workspace(&[".config/nextest.toml"]);
        assert_workspace(&["crates/README.txt"]);
    }
}
