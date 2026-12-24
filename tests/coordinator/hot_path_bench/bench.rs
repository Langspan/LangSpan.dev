use crate::support;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

pub const PATHS: [&str; 7] = [
    "process_floor",
    "prompt",
    "read",
    "write_check",
    "write_done",
    "status",
    "status_mine",
];
const ME: &str = "bench-session";
const GIT: [&str; 5] = [
    "git",
    "-c",
    "user.name=Bench",
    "-c",
    "user.email=bench@example.invalid",
];

pub struct Flags {
    pub langspan: Vec<String>,
    pub base: PathBuf,
    pub numbers: BTreeMap<String, usize>,
    pub rows: bool,
    pub out: Option<PathBuf>,
}

impl Flags {
    pub fn parse(words: &[String], default_base: impl FnOnce() -> PathBuf) -> Flags {
        let mut flags = Flags {
            langspan: Vec::new(),
            base: PathBuf::new(),
            numbers: BTreeMap::new(),
            rows: false,
            out: None,
        };
        let mut base = None;
        let mut words = words.iter();
        while let Some(word) = words.next() {
            let mut value = || {
                words
                    .next()
                    .unwrap_or_else(|| panic!("{word} needs a value"))
                    .clone()
            };
            match word.as_str() {
                "--langspan" => flags.langspan.push(absolute(&value())),
                "--base" => base = Some(PathBuf::from(value())),
                "--out" => flags.out = Some(PathBuf::from(value())),
                "--rows" => flags.rows = true,
                "--files" | "--dirty" | "--peers" | "--samples" => {
                    let number = value()
                        .parse()
                        .unwrap_or_else(|_| panic!("{word} takes a count"));
                    flags.numbers.insert(word[2..].to_owned(), number);
                }
                other => panic!("unknown flag {other}"),
            }
        }
        flags.base = base.unwrap_or_else(default_base);
        flags
    }

    pub fn from_env(name: &str, default_langspan: &str) -> Flags {
        let words: Vec<String> = std::env::var(name)
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut flags = Flags::parse(&words, || support::scratch_dir("hb"));
        if flags.langspan.is_empty() {
            flags.langspan.push(default_langspan.to_owned());
        }
        flags
    }

    pub fn number(&self, name: &str, default: usize) -> usize {
        self.numbers.get(name).copied().unwrap_or(default)
    }

    pub fn emit(&self, report: &Value) {
        let text = serde_json::to_string_pretty(report).unwrap();
        println!("{text}");
        if let Some(out) = &self.out {
            std::fs::write(out, text + "\n").unwrap();
        }
    }
}

fn absolute(path: &str) -> String {
    std::path::absolute(path)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

pub fn command(args: &[String]) -> Command {
    let mut command = Command::new(&args[0]);
    command.args(&args[1..]).env("LANGSPAN_AUTOSTART", "off");
    command
}

pub fn run(args: &[String], data: Option<&[u8]>) -> Output {
    let mut command = command(args);
    command
        .stdin(if data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    if let Some(data) = data {
        child.stdin.take().unwrap().write_all(data).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

pub fn percentile(values: &[f64], fraction: f64) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let index = (fraction * (ordered.len() - 1) as f64).round_ties_even() as usize;
    ordered[index.min(ordered.len() - 1)]
}

pub fn round2(value: f64) -> f64 {
    (value * 100.0).round_ties_even() / 100.0
}

fn uname(flag: &str, fallback: &str) -> String {
    Command::new("uname")
        .arg(flag)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map_or_else(
            || fallback.to_owned(),
            |out| String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        )
}

pub fn machine() -> (String, String) {
    (
        uname("-m", std::env::consts::ARCH),
        format!("{} {}", uname("-s", std::env::consts::OS), uname("-r", ""))
            .trim()
            .to_owned(),
    )
}

pub fn version(langspan: &str) -> String {
    String::from_utf8_lossy(&run(&[langspan.to_owned(), "--version".to_owned()], None).stdout)
        .trim()
        .to_owned()
}

pub fn validate_base(base: &Path, prefix: &str) -> Result<(), String> {
    if cfg!(windows) {
        return Ok(());
    }
    let resolved = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let sample = resolved
        .join(format!("{prefix}-XXXXXXXX"))
        .join("s")
        .join("daemon.sock");
    let size = sample.as_os_str().len();
    if size > 100 {
        return Err(format!(
            "--base {} resolves to a {size}-byte daemon.sock path (limit 100 bytes on Unix); pass a shorter --base",
            base.display()
        ));
    }
    Ok(())
}

pub fn coordinator(langspan: &str, state: &Path, limit: Duration) -> support::Owned {
    let mut daemon = command(&[
        langspan.to_owned(),
        "daemon".to_owned(),
        "--state-dir".to_owned(),
        state.to_string_lossy().into_owned(),
    ]);
    daemon.stdout(Stdio::null()).stderr(Stdio::null());
    let daemon = support::Owned::spawn(&mut daemon);
    let status = [
        langspan.to_owned(),
        "--state-dir".to_owned(),
        state.to_string_lossy().into_owned(),
        "status".to_owned(),
    ];
    support::wait_until("the fixture coordinator to be ready", limit, || {
        run(&status, None).status.success()
    });
    daemon
}

fn coverage(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|record| record["event"] == "langspan_hook")
        .map(|record| record["coverage"].as_str().unwrap_or_default().to_owned())
        .unwrap_or_default()
}

fn build_repo(root: &Path, files: usize, dirty: usize) -> Result<Vec<String>, String> {
    std::fs::create_dir(root).map_err(|e| e.to_string())?;
    let git = |args: &[&str], cwd: &Path| {
        let out = command(&words(&[&GIT[..], args].concat()))
            .current_dir(cwd)
            .output()
            .unwrap();
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    };
    git(&["init", "-q", "--initial-branch=main", "."], root)?;
    let paths: Vec<String> = (0..files)
        .map(|i| format!("src/d{:03}/f{i:05}.rs", i % 200))
        .collect();
    for (i, path) in paths.iter().enumerate() {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, format!("pub fn f{i}() -> u32 {{\n    {i}\n}}\n")).unwrap();
    }
    git(&["add", "."], root)?;
    git(&["commit", "-q", "-m", "init"], root)?;
    for path in &paths[..dirty] {
        let mut out = std::fs::OpenOptions::new()
            .append(true)
            .open(root.join(path))
            .unwrap();
        out.write_all(b"// dirty\n").unwrap();
    }
    Ok(paths)
}

struct Arm {
    langspan: String,
    base: PathBuf,
    root: String,
    cli: Vec<String>,
    hook: Vec<String>,
    daemon: Option<support::Owned>,
    clean: Vec<String>,
    peers: BTreeMap<String, String>,
    peer_round: usize,
    refresh_after: Instant,
    results: BTreeMap<&'static str, Vec<f64>>,
    timeouts: BTreeMap<&'static str, usize>,
    last_coverage: BTreeMap<&'static str, String>,
}

impl Drop for Arm {
    fn drop(&mut self) {
        self.daemon.take();
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Arm {
    fn new(langspan: &str, flags: &Flags) -> Result<Arm, String> {
        let base = support::scratch_dir_in(&flags.base, "hp");
        let root = base.join("r");
        let state = base.join("s");
        let mut arm = Arm {
            langspan: langspan.to_owned(),
            root: root.to_string_lossy().into_owned(),
            cli: vec![
                langspan.to_owned(),
                "--state-dir".to_owned(),
                state.to_string_lossy().into_owned(),
            ],
            hook: Vec::new(),
            daemon: None,
            clean: Vec::new(),
            peers: BTreeMap::new(),
            peer_round: 0,
            refresh_after: Instant::now(),
            results: PATHS.iter().map(|name| (*name, Vec::new())).collect(),
            timeouts: PATHS.iter().map(|name| (*name, 0)).collect(),
            last_coverage: BTreeMap::new(),
            base,
        };
        let dirty = flags.number("dirty", 300);
        let paths = build_repo(&root, flags.number("files", 20000), dirty)?;
        arm.clean = paths[dirty..].to_vec();
        arm.peers = (0..flags.number("peers", 20))
            .map(|i| (format!("claude-code.peer-{i}"), paths[i].clone()))
            .collect();
        arm.daemon = Some(coordinator(langspan, &state, Duration::from_secs(10)));
        arm.hook = [
            langspan,
            "hook",
            "claude-code",
            "--state-dir",
            &state.to_string_lossy(),
            "--workspace",
            "bench",
            "--root",
            &arm.root,
        ]
        .map(str::to_owned)
        .to_vec();
        Ok(arm)
    }

    fn cli(&self, args: &[&str]) -> Vec<String> {
        [self.cli.clone(), words(args)].concat()
    }

    fn peer_grants(&self) -> Result<BTreeMap<String, String>, String> {
        let out = run(&self.cli(&["status", "--json"]), None);
        if !out.status.success() {
            return Err(format!(
                "status failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let value: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        let outcome = &value["outcome"];
        if outcome["type"] != "status"
            || outcome["summary"]["omitted_open"].as_u64().unwrap_or(0) != 0
        {
            return Err("status did not return a complete list of open admissions".to_owned());
        }
        let mut grants = BTreeMap::new();
        for (key, lease) in outcome["state"]["leases"].as_object().into_iter().flatten() {
            let owner = lease["session_id"].as_str().unwrap_or_default();
            if let Some(path) = self.peers.get(owner)
                && lease["status"] == "active"
            {
                if grants.contains_key(owner) || lease["paths"] != json!([path]) {
                    return Err(format!(
                        "peer holds more than its one declared file: {owner}"
                    ));
                }
                grants.insert(owner.to_owned(), key.clone());
            }
        }
        Ok(grants)
    }

    fn mutation(&self, args: &[&str], request: &str, expected: &str) -> Result<(), String> {
        let out = run(
            &self.cli(&[args, &["--request-id", request, "--json"]].concat()),
            None,
        );
        if !out.status.success() {
            return Err(format!(
                "{request}: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let value: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        if value["outcome"]["type"] != expected {
            return Err(format!(
                "{request}: expected {expected}, saw {}",
                value["outcome"]["type"]
            ));
        }
        Ok(())
    }

    fn ready_peers(&mut self) -> Result<BTreeMap<String, String>, String> {
        let grants = self.peer_grants()?;
        if grants.keys().eq(self.peers.keys()) && Instant::now() < self.refresh_after {
            return Ok(grants);
        }
        let started = Instant::now();
        self.peer_round += 1;
        let owners: Vec<&String> = self.peers.keys().collect();
        let this = &*self;
        let hold = |owner: &String| -> Result<(), String> {
            if let Some(lease) = grants.get(owner) {
                this.mutation(
                    &["complete", owner, lease],
                    &format!("bench-finish-{lease}"),
                    "completed",
                )?;
            }
            this.mutation(
                &["admit", owner, &this.peers[owner], "--ttl-ms", "60000"],
                &format!("bench-hold-{}-{owner}", this.peer_round),
                "admitted",
            )
        };
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4)
                .map(|worker| {
                    let (owners, hold) = (&owners, &hold);
                    scope.spawn(move || {
                        owners
                            .iter()
                            .skip(worker)
                            .step_by(4)
                            .try_for_each(|owner| hold(owner))
                    })
                })
                .collect();
            workers
                .into_iter()
                .try_for_each(|worker| worker.join().unwrap())
        })?;
        let grants = self.peer_grants()?;
        if !grants.keys().eq(self.peers.keys()) {
            return Err(format!(
                "expected {} active peer grants, saw {}",
                self.peers.len(),
                grants.len()
            ));
        }
        self.refresh_after = started + Duration::from_secs(20);
        Ok(grants)
    }

    fn start_peers(&mut self) -> Result<(), String> {
        let root = self.root.clone();
        self.mutation(
            &["workspace", "add", "bench", &root],
            "bench-workspace",
            "workspace",
        )?;
        for owner in self.peers.keys() {
            self.mutation(
                &["session", "start", owner, "bench"],
                &format!("bench-register-{owner}"),
                "session",
            )?;
        }
        self.ready_peers().map(drop)
    }

    fn event(&self, name: &str, tool: Option<(&str, &str, &str)>) -> Vec<u8> {
        let mut body = json!({
            "session_id": ME, "cwd": self.root, "hook_event_name": name, "prompt": "benchmark",
        });
        if let Some((tool, path, call)) = tool {
            body["tool_name"] = json!(tool);
            body["tool_use_id"] = json!(call);
            body["tool_input"] = json!({
                "file_path": Path::new(&self.root).join(path), "content": "x",
            });
        }
        if name == "PostToolUse" {
            body["tool_response"] = json!({"success": true});
        }
        body.to_string().into_bytes()
    }

    fn timed(
        &mut self,
        path: &'static str,
        args: &[String],
        data: Option<&[u8]>,
        expect: &[&str],
    ) -> Result<(), String> {
        let start = Instant::now();
        let out = run(args, data);
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let tail: String = stderr
                .chars()
                .rev()
                .take(400)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            return Err(format!("{path}: {:?} failed: {tail}", &args[1..3]));
        }
        let found = coverage(&out.stderr);
        if !expect.is_empty() && found == "timeout" {
            *self.timeouts.get_mut(path).unwrap() += 1;
        } else if !expect.is_empty() && !expect.contains(&found.as_str()) {
            return Err(format!(
                "{path}: coverage {found:?}, wanted one of {expect:?}"
            ));
        }
        let shown = if found.is_empty() {
            "ok".to_owned()
        } else {
            found
        };
        self.last_coverage.insert(path, shown);
        self.results.get_mut(path).unwrap().push(elapsed);
        Ok(())
    }

    fn sample(&mut self, i: usize) -> Result<(), String> {
        let peers = self.ready_peers()?;
        let target = self.clean[i % self.clean.len()].clone();
        let (hook, read_call, write_call) = (self.hook.clone(), format!("r{i}"), format!("w{i}"));
        self.timed(
            "process_floor",
            &[self.langspan.clone(), "--version".to_owned()],
            None,
            &[],
        )?;
        let prompt = self.event("UserPromptSubmit", None);
        self.timed("prompt", &hook, Some(&prompt), &["briefed", "no_briefing"])?;
        let read = self.event("PostToolUse", Some(("Read", &target, &read_call)));
        self.timed("read", &hook, Some(&read), &["read_recorded"])?;
        let missed = self.timeouts["write_check"];
        let check = self.event("PreToolUse", Some(("Write", &target, &write_call)));
        self.timed("write_check", &hook, Some(&check), &["admitted"])?;
        let finished: &[&str] = if self.timeouts["write_check"] == missed {
            &["observed"]
        } else {
            &["observed", "observed_unadmitted"]
        };
        let done = self.event("PostToolUse", Some(("Write", &target, &write_call)));
        self.timed("write_done", &hook, Some(&done), finished)?;
        let status = self.cli(&["status"]);
        self.timed("status", &status, None, &[])?;
        let session = format!("claude-code.{ME}");
        let root = self.root.clone();
        let mine = self.cli(&["status", "--mine", "--session", &session, "--root", &root]);
        self.timed("status_mine", &mine, None, &[])?;
        if self.peer_grants()? != peers {
            return Err(format!("active peer grants changed during sample {i}"));
        }
        Ok(())
    }

    fn report(&self) -> Value {
        let paths: serde_json::Map<String, Value> = PATHS
            .iter()
            .map(|name| {
                let samples = &self.results[name];
                let mean = samples.iter().sum::<f64>() / samples.len() as f64;
                (
                    (*name).to_owned(),
                    json!({
                        "n": samples.len(),
                        "p50_ms": round2(percentile(samples, 0.50)),
                        "p99_ms": round2(percentile(samples, 0.99)),
                        "mean_ms": round2(mean),
                        "timeouts": self.timeouts[name],
                    }),
                )
            })
            .collect();
        json!({
            "langspan": Path::new(&self.langspan).file_name().unwrap().to_string_lossy(),
            "version": version(&self.langspan),
            "paths": paths,
        })
    }
}

pub fn hot_path(flags: &Flags) -> Result<Value, String> {
    let (files, dirty, peers) = (
        flags.number("files", 20000),
        flags.number("dirty", 300),
        flags.number("peers", 20),
    );
    if dirty < peers || files <= dirty {
        return Err("need --peers <= --dirty < --files".to_owned());
    }
    validate_base(&flags.base, "hp")?;
    let mut arms = Vec::new();
    for langspan in &flags.langspan {
        let mut arm = Arm::new(langspan, flags)?;
        arm.start_peers()?;
        arms.push(arm);
    }
    for i in 0..flags.number("samples", 100) {
        for (number, arm) in arms.iter_mut().enumerate() {
            arm.sample(i)?;
            if flags.rows {
                for name in PATHS {
                    let ms = (arm.results[name].last().unwrap() * 1000.0).round() / 1000.0;
                    let row = json!({"build": number, "path": name, "sample": i, "ms": ms,
                                     "coverage": arm.last_coverage[name]});
                    eprintln!("{row}");
                }
            }
        }
    }
    let (machine, system) = machine();
    Ok(json!({
        "machine": machine,
        "system": system,
        "files": files,
        "dirty": dirty,
        "peers": peers,
        "builds": arms.iter().map(Arm::report).collect::<Vec<_>>(),
    }))
}
