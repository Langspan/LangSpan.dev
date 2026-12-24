//! The architecture ratchets (docs/development-process.md#ratchets): file
//! size, function length, module dependencies and public surface may not
//! grow past `scripts/ratchets/baseline/`, as tools/gate-checks checks.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

mod support;

/// The `.rs` files under `dir`, recursively, except `tests/support/`.
fn test_sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).expect("read a directory under tests/") {
        let path = entry.expect("read an entry under tests/").path();
        if path.is_dir() {
            if !path.ends_with("tests/support") {
                test_sources(&path, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

fn shallow_checkout_base() -> Option<String> {
    let resolves = |rev: &str| {
        Command::new("git")
            .args(["rev-parse", "--verify", "-q", rev])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let has_target = std::env::var_os("LANGSPAN_GATE_BASE").is_some()
        || resolves("refs/langspan/land/origin/main").is_some()
        || resolves("refs/remotes/origin/main").is_some();
    if has_target {
        None
    } else {
        resolves("HEAD^1^{commit}")
    }
}

const RUNS_THE_RATCHETS: [&str; 3] = [
    "scripts/check.sh",
    "cargo nextest run --workspace",
    "cargo test --locked --workspace",
];

fn checkout_has_a_base(step: &str) -> bool {
    step.lines().any(|line| {
        let line = line.trim();
        line == "ref: main"
            || line
                .strip_prefix("fetch-depth:")
                .is_some_and(|depth| depth.split('#').next().unwrap_or("").trim() != "1")
    })
}

fn workflow_jobs(text: &str) -> Vec<(String, String)> {
    let mut jobs: Vec<(String, String)> = Vec::new();
    let mut in_jobs = false;
    for line in text.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            in_jobs = line == "jobs:";
            continue;
        }
        if !in_jobs {
            continue;
        }
        let id = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with([' ', '#']))
            .and_then(|rest| rest.strip_suffix(':'));
        match (id, jobs.last_mut()) {
            (Some(id), _) => jobs.push((id.to_string(), String::new())),
            (None, Some((_, body))) => {
                body.push_str(line);
                body.push('\n');
            }
            (None, None) => {}
        }
    }
    jobs
}

#[test]
fn every_ci_job_that_runs_the_ratchets_checks_out_a_base() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows");
    let mut lacking = Vec::new();
    let mut runners = 0;
    for entry in fs::read_dir(&dir).expect("read .github/workflows") {
        let path = entry.expect("read a workflow entry").path();
        if path.extension().is_none_or(|ext| ext != "yml") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read a workflow");
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        for (id, body) in workflow_jobs(&text) {
            let runs = body.lines().any(|line| {
                let line = line.trim();
                !line.starts_with('#') && RUNS_THE_RATCHETS.iter().any(|cmd| line.contains(cmd))
            });
            if !runs {
                continue;
            }
            runners += 1;
            let checkouts: Vec<&str> = body
                .split("\n      - ")
                .filter(|step| step.contains("actions/checkout@"))
                .collect();
            if checkouts.is_empty() || !checkouts.iter().all(|step| checkout_has_a_base(step)) {
                lacking.push(format!("{name} job {id}"));
            }
        }
    }
    assert!(
        runners >= 8,
        "found only {runners} jobs that run the ratchets; is RUNS_THE_RATCHETS current?"
    );
    assert!(
        lacking.is_empty(),
        "these jobs run tests/ratchets.rs, whose file-ceilings check fails closed with no base, \
         but check out a bare commit at depth 1: give the checkout `fetch-depth: 2` (the parent \
         is the base) or `ref: main`: {lacking:#?}"
    );
}

#[test]
fn no_ratchet_grows_past_its_baseline() {
    let mut check = Command::new(support::gate_checks());
    check
        .args(["ratchets", "--check", "."])
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    if let Some(parent) = shallow_checkout_base() {
        check.env("LANGSPAN_GATE_BASE", parent);
    }
    let output = check.output().expect("run gate-checks ratchets");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{report}");
    assert!(output.status.success(), "{report}");
}

/// A second reading of the namespaces, independent of the gate-checks lexer: the
/// files and directories of src/ and the `mod` lines of lib.rs are exactly the
/// `namespace` rows of scripts/ratchets/namespaces.tsv.
#[test]
fn the_top_level_modules_are_the_listed_namespaces() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let rows = fs::read_to_string(root.join("scripts/ratchets/namespaces.tsv"))
        .expect("read scripts/ratchets/namespaces.tsv");
    let listed: BTreeSet<String> = rows
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("namespace")).then(|| words.next())?
        })
        .map(str::to_owned)
        .collect();
    let entries: BTreeSet<String> = fs::read_dir(root.join("src"))
        .expect("read src/")
        .map(|entry| entry.expect("read an entry of src/").path())
        .filter(|path| path.is_dir() || path.extension().is_some_and(|ext| ext == "rs"))
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
        .filter(|name| name != "lib" && name != "main")
        .collect();
    let lib = fs::read_to_string(root.join("src/lib.rs")).expect("read src/lib.rs");
    let declared: BTreeSet<String> = lib
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix("pub ").unwrap_or(line);
            line.strip_prefix("mod ")?.strip_suffix(';')
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(
        entries, listed,
        "files and directories of src/ against namespaces.tsv"
    );
    assert_eq!(
        declared, listed,
        "mod lines of src/lib.rs against namespaces.tsv"
    );
    assert!(
        root.join("scripts/ratchets/src-top-level.tsv").is_file(),
        "scripts/ratchets/src-top-level.tsv must exist to cap top-level modules in src/"
    );
    assert!(
        root.join("scripts/ratchets/scripts-owners.tsv").is_file(),
        "scripts/ratchets/scripts-owners.tsv must exist to hold scripts/ ownership and ceiling"
    );
}

const BUILDS_ARE_SLOW_BECAUSE: &str = "it runs scripts/gate-checks.sh, which starts cargo";

#[cfg(unix)]
struct Builder {
    dir: std::path::PathBuf,
    main: std::path::PathBuf,
    source: String,
}

#[cfg(unix)]
impl Drop for Builder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
impl Builder {
    fn new() -> Builder {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = support::scratch_dir("ls-gcb");
        let checkout = dir.join("checkout");
        let tool = checkout.join("tools/gate-checks");
        for file in ["Cargo.toml", "Cargo.lock"] {
            fs::create_dir_all(&tool).unwrap();
            fs::copy(root.join("tools/gate-checks").join(file), tool.join(file)).unwrap();
        }
        copy_tree(&root.join("tools/gate-checks/src"), &tool.join("src"));
        fs::create_dir_all(checkout.join("scripts")).unwrap();
        fs::copy(
            root.join("scripts/gate-checks.sh"),
            checkout.join("scripts/gate-checks.sh"),
        )
        .unwrap();
        fs::copy(
            root.join("rust-toolchain.toml"),
            checkout.join("rust-toolchain.toml"),
        )
        .unwrap();
        fs::create_dir_all(dir.join("fake")).unwrap();
        support::write_prewarmed_executable(
            dir.join("fake/cargo"),
            "#!/bin/sh\nenv > \"$FAKE_CARGO_DIR/env\"\necho $$ > \"$FAKE_CARGO_DIR/pid\"\nwhile [ \"$1\" != --target-dir ]; do shift; done\nif [ -n \"${FAKE_CARGO_HANGS:-}\" ]; then exec tail -f /dev/null; fi\nif [ -n \"${FAKE_CARGO_EDITS:-}\" ]; then cp \"$FAKE_CARGO_EDITS\" was; echo >> \"$FAKE_CARGO_EDITS\"; ${FAKE_CARGO_UNDOES:-:} was \"$FAKE_CARGO_EDITS\"; fi\nmkdir -p \"$2/release\"\nprintf '#!/bin/sh\\nenv\\n' > \"$2/release/gate-checks\"\nchmod +x \"$2/release/gate-checks\"\n",
        );
        let main = tool.join("src/main.rs");
        let source = fs::read_to_string(&main).unwrap();
        assert!(source.contains("\"usage: gate-checks ("));
        Builder { dir, main, source }
    }

    fn of_one_file() -> Builder {
        let mut builder = Self::new();
        let tool = builder.dir.join("checkout/tools/gate-checks");
        fs::remove_dir_all(&tool).unwrap();
        fs::create_dir_all(tool.join("src")).unwrap();
        let package = "name = \"gate-checks\"\nversion = \"0.1.0\"\n";
        let manifest = format!("[package]\n{package}edition = \"2024\"\n");
        fs::write(tool.join("Cargo.toml"), manifest).unwrap();
        let lock = format!("version = 4\n\n[[package]]\n{package}");
        fs::write(tool.join("Cargo.lock"), lock).unwrap();
        builder.source =
            "fn main() {\n    eprintln!(\"usage: gate-checks (one file)\");\n}\n".into();
        builder
    }

    fn cache(&self) -> std::path::PathBuf {
        self.dir.join("cache")
    }

    fn variant(&self, marker: &str) {
        let text = self.source.replace(
            "\"usage: gate-checks (",
            &format!("\"usage: gate-checks-{marker} ("),
        );
        fs::write(&self.main, text).unwrap();
    }

    fn command(&self, seconds: u64, fake: bool) -> Command {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new("bash");
        command
            .arg(self.dir.join("checkout/scripts/gate-checks.sh"))
            .arg("--binary")
            .env("LANGSPAN_GATE_CHECKS_CACHE", self.cache())
            .env("LANGSPAN_GATE_CHECKS_BUILD_SECONDS", seconds.to_string())
            .env("FAKE_CARGO_DIR", &self.dir)
            .process_group(0);
        if fake {
            let path = std::env::var("PATH").unwrap_or_default();
            command.env(
                "PATH",
                format!("{}:{path}", self.dir.join("fake").display()),
            );
        }
        command
    }

    fn built(&self, seconds: u64, fake: bool) -> std::path::PathBuf {
        let output = self.command(seconds, fake).output().unwrap();
        assert!(
            output.status.success(),
            "slow because {BUILDS_ARE_SLOW_BECAUSE}: {output:?}"
        );
        std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
    }

    fn cargo_pid(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("pid"))
            .ok()
            .map(|pid| pid.trim().to_owned())
    }
}

#[cfg(unix)]
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(unix)]
fn assert_no_cargo(builder: &Builder) {
    let pid = builder.cargo_pid().expect("the fake cargo started");
    support::wait_for(
        "the build's cargo to stop",
        std::time::Duration::from_secs(10),
        || {
            if alive(&pid) {
                Err(format!("cargo {pid} still runs"))
            } else {
                Ok(())
            }
        },
    );
}

#[cfg(unix)]
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
fn usage(binary: &Path) -> String {
    String::from_utf8_lossy(&Command::new(binary).output().unwrap().stderr).into_owned()
}

#[cfg(unix)]
fn held_lock(builder: &Builder, marker: &str) -> fs::File {
    builder.variant(marker);
    // INVARIANT: never reached: the build runs a fake cargo that exits at once
    let dir = builder.built(600, true).parent().unwrap().to_path_buf();
    fs::remove_file(dir.join("gate-checks")).unwrap();
    let lock = fs::File::open(dir).unwrap();
    lock.lock().unwrap();
    lock
}

#[cfg(unix)]
fn killed_waiting_for_the_lock(builder: &Builder) {
    use std::os::unix::process::ExitStatusExt;
    let late = builder.command(1, true).output().unwrap();
    assert_eq!(late.status.signal(), Some(9), "{late:?}");
    assert!(
        String::from_utf8_lossy(&late.stderr).contains(
            "land-gate: building tools/gate-checks waited past its deadline for the build lock; stopping the gate"
        ),
        "{late:?}"
    );
}

#[cfg(unix)]
#[test]
fn slow_gate_checks_build_runs_its_own_tree_and_prunes_stale_keys() {
    let builder = Builder::of_one_file();
    builder.variant("first");
    let hostile = [
        ("RUSTC_WRAPPER", "/usr/bin/false"),
        ("RUSTFLAGS", "--no-such-flag"),
        ("CARGO_TARGET_DIR", "/dev/null"),
    ];
    let build = |builder: &Builder| {
        let output = builder.command(600, false).envs(hostile).output().unwrap();
        assert!(
            output.status.success(),
            "slow because {BUILDS_ARE_SLOW_BECAUSE}: {output:?}"
        );
        std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
    };
    let first = build(&builder);
    assert!(
        usage(&first).contains("usage: gate-checks-first ("),
        "{}",
        usage(&first)
    );
    let first_dir = first.parent().unwrap().to_path_buf();
    assert_eq!(entries(&first_dir), ["gate-checks"]);
    let cache = builder.cache();
    let (stale, fresh) = (cache.join("0".repeat(20)), cache.join("1".repeat(20)));
    fs::create_dir(&stale).unwrap();
    fs::create_dir(&fresh).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    fs::File::open(&stale).unwrap().set_modified(old).unwrap();
    builder.variant("second");
    let second = build(&builder);
    assert!(
        usage(&second).contains("usage: gate-checks-second ("),
        "{}",
        usage(&second)
    );
    assert!(!stale.exists());
    assert!(fresh.exists() && first_dir.exists());
    assert_ne!(first_dir, second.parent().unwrap());
    assert_eq!(entries(second.parent().unwrap()), ["gate-checks"]);
    for key in entries(&cache) {
        assert!(!cache.join(key).join("target").exists());
    }
}

#[cfg(unix)]
#[test]
fn gate_checks_build_drops_ad_hoc_cargo_settings_and_runs_with_the_callers() {
    let builder = Builder::new();
    let given = [
        ("CARGO_HOME", "/h"),
        ("CARGO_BUILD_JOBS", "6"),
        ("CARGO_BUILD_TARGET_DIR", "t"),
        ("CARGO_BUILD_RUSTC_WRAPPER", "sccache"),
        ("RUSTC_WRAPPER", "sccache"),
        ("RUSTC_WORKSPACE_WRAPPER", "w"),
        ("RUSTFLAGS", "-Cx"),
        ("CARGO_ENCODED_RUSTFLAGS", "x"),
        ("CARGO_PROFILE_RELEASE_LTO", "true"),
        ("CARGO_TARGET_DIR", "t"),
        ("RUSTUP_TOOLCHAIN", "nightly"),
        ("CARGO_INCREMENTAL", "1"),
        ("SDKROOT", "/sdk"),
        ("CPATH", "/a:/usr/local/include"),
        ("LIBRARY_PATH", "/b:/usr/local/lib"),
    ];
    // INVARIANT: never reached: the build runs a fake cargo that exits at once
    let output = builder.command(600, true).envs(given).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let seen = fs::read_to_string(builder.dir.join("env")).unwrap();
    let set: BTreeSet<&str> = seen.lines().collect();
    for kept in [
        "CARGO_HOME=/h",
        "CARGO_BUILD_JOBS=6",
        "SDKROOT=/sdk",
        "CPATH=/a:/usr/local/include",
        "LIBRARY_PATH=/b:/usr/local/lib",
    ] {
        assert!(set.contains(kept), "{kept}: {seen}");
    }
    for dropped in [
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_PROFILE_RELEASE_LTO",
        "CARGO_TARGET_DIR",
        "RUSTUP_TOOLCHAIN",
        "CARGO_INCREMENTAL",
    ] {
        assert!(
            !seen
                .lines()
                .any(|line| line.starts_with(&format!("{dropped}="))),
            "{dropped}: {seen}"
        );
    }
    let ran = Command::new("bash")
        .arg(builder.dir.join("checkout/scripts/gate-checks.sh"))
        .arg("ratchets")
        .env("LANGSPAN_GATE_CHECKS_CACHE", builder.cache())
        .envs(given)
        .output()
        .unwrap();
    let ran = String::from_utf8_lossy(&ran.stdout);
    for (name, value) in given {
        assert!(
            ran.lines().any(|line| line == format!("{name}={value}")),
            "{name}: {ran}"
        );
    }
}

#[cfg(unix)]
#[test]
fn gate_checks_build_past_its_deadline_stops_its_group_and_leaves_no_cargo() {
    use std::os::unix::process::ExitStatusExt;
    let builder = Builder::new();
    builder.variant("slow");
    let output = builder
        .command(1, true)
        .env("FAKE_CARGO_HANGS", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.signal(), Some(9), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(
            "land-gate: building tools/gate-checks passed its deadline; stopping the gate"
        ),
        "{output:?}"
    );
    assert_no_cargo(&builder);
    let key = entries(&builder.cache());
    assert_eq!(key.len(), 1, "{key:?}");
    assert!(!builder.cache().join(&key[0]).join("gate-checks").exists());
}

#[cfg(unix)]
#[test]
fn gate_checks_killed_build_step_group_leaves_no_cargo() {
    let builder = Builder::new();
    builder.variant("killed");
    let mut step = builder
        // INVARIANT: never reached: the test kills the hanging build's process group itself
        .command(600, true)
        .env("FAKE_CARGO_HANGS", "1")
        .spawn()
        .unwrap();
    support::wait_for(
        "the fake cargo to start",
        std::time::Duration::from_secs(60),
        || {
            builder
                .cargo_pid()
                .filter(|pid| alive(pid))
                .ok_or_else(|| "no cargo yet".to_owned())
        },
    );
    let group = format!("-{}", step.id());
    assert!(
        Command::new("kill")
            .args(["-KILL", "--", &group])
            .status()
            .unwrap()
            .success()
    );
    step.wait().unwrap();
    assert_no_cargo(&builder);
    let key = entries(&builder.cache());
    assert!(!builder.cache().join(&key[0]).join("gate-checks").exists());
    // INVARIANT: never reached: the killed build holds no lock and this one's fake cargo exits at once
    let binary = builder.built(600, true);
    assert_eq!(entries(binary.parent().unwrap()), ["gate-checks"]);
}

#[cfg(unix)]
#[test]
fn a_lock_folder_left_by_a_killed_run_holds_no_build_up() {
    let builder = Builder::new();
    let lock = held_lock(&builder, "left");
    drop(lock);
    let key = entries(&builder.cache());
    fs::create_dir(builder.cache().join(&key[0]).join("build.lock")).unwrap();
    assert!(builder.built(20, true).is_file());
}

#[cfg(unix)]
#[test]
fn a_build_that_cannot_lock_says_so_and_stops_only_itself() {
    let builder = Builder::new();
    support::write_prewarmed_executable(builder.dir.join("fake/perl"), "#!/bin/sh\nexit 127\n");
    let output = builder.command(20, true).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("gate-checks: could not lock "), "{said}");
    assert_eq!(builder.cargo_pid(), None);
}

#[cfg(unix)]
#[test]
fn gate_checks_build_waits_for_its_key_lock_within_its_deadline() {
    let builder = Builder::new();
    let lock = held_lock(&builder, "shared");
    let mut waiting = builder
        // INVARIANT: never reached: the build runs a fake cargo that exits at once
        .command(600, true)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    killed_waiting_for_the_lock(&builder);
    assert!(
        waiting.try_wait().unwrap().is_none(),
        "the build did not wait for the lock"
    );
    drop(lock);
    let output = waiting.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let binary = String::from_utf8_lossy(&output.stdout);
    assert!(Path::new(binary.trim()).is_file(), "{binary}");
}

#[cfg(unix)]
#[test]
fn gate_checks_build_holds_only_its_own_key() {
    let builder = Builder::new();
    builder.variant("ready");
    // INVARIANT: never reached: the build runs a fake cargo that exits at once
    let ready = builder.built(600, true);
    let _lock = held_lock(&builder, "building");
    killed_waiting_for_the_lock(&builder);
    builder.variant("ready");
    // INVARIANT: never reached: the build runs a fake cargo that exits at once
    assert_eq!(builder.built(600, true), ready);
    assert!(ready.is_file());
}

#[cfg(unix)]
#[test]
fn gate_checks_edited_while_they_were_built_are_not_stored_under_the_old_key() {
    let builder = Builder::new();
    builder.variant("edited");
    for undo in [":", "mv"] {
        // INVARIANT: never reached: the build runs a fake cargo that exits at once
        let mut build = builder.command(600, true);
        build.env("FAKE_CARGO_EDITS", &builder.main);
        let output = build.env("FAKE_CARGO_UNDOES", undo).output().unwrap();
        assert!(!output.status.success(), "{undo}: {output:?}");
        let told = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(told.contains("changed while it was built; run it again"));
        for key in entries(&builder.cache()) {
            assert_eq!(entries(&builder.cache().join(&key)), [""; 0], "{undo}");
        }
    }
}

#[test]
fn every_test_time_limit_fits_the_kill_time_nextest_gives_it() {
    let output = support::gate_checks_command("test-budgets")
        .args(["tests", "tools/gate-checks/tests"])
        .output()
        .unwrap();
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{report}");
}

#[test]
fn tests_have_no_new_raw_sleeps_or_short_wait_deadlines() {
    let output = support::gate_checks_command("test-deadlines")
        .arg("tests")
        .output()
        .unwrap();
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!("{report}");
    assert!(output.status.success(), "{report}");
}

#[test]
fn swarm_uses_the_process_adapter() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = vec![root.join("src/swarm.rs")];
    test_sources(&root.join("src/swarm"), &mut sources);
    for path in sources {
        let source = fs::read_to_string(&path).unwrap();
        let bypasses: Vec<_> = ["rustix::process", "/bin/ps"]
            .into_iter()
            .filter(|pattern| source.contains(pattern))
            .collect();
        assert!(
            bypasses.is_empty(),
            "{} bypasses src/process with {bypasses:?}",
            path.strip_prefix(root).unwrap().display()
        );
    }
}

const PLACEHOLDER_PHRASES: [&str; 2] = ["coming soon", "not implemented"];
const PLACEHOLDER_MACROS: [(&str, &str); 2] =
    [("todo", "todo!()"), ("unimplemented", "unimplemented!()")];

#[derive(Debug, PartialEq)]
enum RustToken {
    Ident(String),
    Str(String, Vec<usize>),
    Punct(char),
}

fn rust_tokens(source: &str) -> Vec<(usize, RustToken)> {
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let line_at: Vec<usize> = chars
        .iter()
        .scan(1, |line, c| {
            let this = *line;
            *line += usize::from(*c == '\n');
            Some(this)
        })
        .collect();
    let mut tokens = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        let from = i;
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && at(i + 1) == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == '*' {
            let mut depth = 0usize;
            while i < chars.len() {
                if chars[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if c == '"' {
            i += 1;
            let mut text = String::new();
            let mut lines = Vec::new();
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && at(i + 1) == '\n' {
                    i += 2;
                    while i < chars.len() && chars[i].is_whitespace() {
                        i += 1;
                    }
                } else if chars[i] == '\\' {
                    text.push(at(i + 1));
                    lines.push(line_at[i]);
                    i += 2;
                } else {
                    text.push(chars[i]);
                    lines.push(line_at[i]);
                    i += 1;
                }
            }
            i += 1;
            tokens.push((line, RustToken::Str(text, lines)));
        } else if c == '\'' {
            if at(i + 1) == '\\' {
                i += 3;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if at(i + 2) == '\'' {
                i += 3;
            } else {
                i += 1;
            }
        } else if c.is_alphanumeric() || c == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[from..i].iter().collect();
            let hashes = chars[i..].iter().take_while(|c| **c == '#').count();
            if ["r", "br", "cr"].contains(&word.as_str()) && at(i + hashes) == '"' {
                i += hashes + 1;
                let start = i;
                let closes = |j: usize| chars[j] == '"' && (1..=hashes).all(|k| at(j + k) == '#');
                while i < chars.len() && !closes(i) {
                    i += 1;
                }
                let end = i.min(chars.len());
                tokens.push((
                    line,
                    RustToken::Str(
                        chars[start..end].iter().collect(),
                        line_at[start..end].to_vec(),
                    ),
                ));
                i += hashes + 1;
            } else {
                tokens.push((line, RustToken::Ident(word)));
            }
        } else {
            tokens.push((line, RustToken::Punct(c)));
            i += 1;
        }
        line += chars[from..i.min(chars.len())]
            .iter()
            .filter(|c| **c == '\n')
            .count();
    }
    tokens
}

fn is_punct(token: Option<&(usize, RustToken)>, want: char) -> bool {
    matches!(token, Some((_, RustToken::Punct(c))) if *c == want)
}

fn attribute_end(tokens: &[(usize, RustToken)], open: usize) -> usize {
    let mut depth = 0usize;
    for (index, (_, token)) in tokens.iter().enumerate().skip(open) {
        match token {
            RustToken::Punct('[') => depth += 1,
            RustToken::Punct(']') => {
                depth -= 1;
                if depth == 0 {
                    return index + 1;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

fn item_end(tokens: &[(usize, RustToken)], start: usize) -> usize {
    let mut depth = 0usize;
    for (index, (_, token)) in tokens.iter().enumerate().skip(start) {
        match token {
            RustToken::Punct('{' | '(' | '[') => depth += 1,
            RustToken::Punct('}') if depth == 1 => return index + 1,
            RustToken::Punct('}' | ')' | ']') => depth = depth.saturating_sub(1),
            RustToken::Punct(';') if depth == 0 => return index + 1,
            _ => {}
        }
    }
    tokens.len()
}

fn is_test_cfg(body: &[&RustToken]) -> bool {
    let ident =
        |token: &RustToken, name: &str| matches!(token, RustToken::Ident(word) if word == name);
    let test = RustToken::Ident("test".into());
    match body {
        [cfg, RustToken::Punct('('), inner, RustToken::Punct(')')] => {
            ident(cfg, "cfg") && **inner == test
        }
        [
            cfg,
            RustToken::Punct('('),
            all,
            RustToken::Punct('('),
            args @ ..,
            RustToken::Punct(')'),
            RustToken::Punct(')'),
        ] if ident(cfg, "cfg") && ident(all, "all") => {
            let mut depth = 0usize;
            args.iter().any(|token| match token {
                RustToken::Punct('(') => {
                    depth += 1;
                    false
                }
                RustToken::Punct(')') => {
                    depth = depth.saturating_sub(1);
                    false
                }
                _ => depth == 0 && **token == test,
            })
        }
        _ => false,
    }
}

fn text_hits(text: &str, line_of: impl Fn(usize) -> usize, hits: &mut Vec<(usize, &'static str)>) {
    let lower: Vec<char> = text.chars().map(|c| c.to_ascii_lowercase()).collect();
    let mut found = Vec::new();
    for phrase in PLACEHOLDER_PHRASES {
        let want: Vec<char> = phrase.chars().collect();
        for (start, window) in lower.windows(want.len()).enumerate() {
            if window == want.as_slice() {
                found.push((line_of(start), start, phrase));
            }
        }
    }
    found.sort();
    hits.extend(found.into_iter().map(|(line, _, phrase)| (line, phrase)));
}

struct StubScan {
    hits: Vec<(usize, &'static str)>,
    modules: Vec<(Vec<String>, String, Option<String>)>,
    includes: Vec<String>,
    sources: Vec<String>,
}

fn scan_stubs(source: &str) -> StubScan {
    let tokens = rust_tokens(source);
    let mut scan = StubScan {
        hits: Vec::new(),
        modules: Vec::new(),
        includes: Vec::new(),
        sources: Vec::new(),
    };
    let ident =
        |token: &RustToken, name: &str| matches!(token, RustToken::Ident(word) if word == name);
    let mut inline: Vec<(String, usize)> = Vec::new();
    let mut depth = 0usize;
    let mut redirect: Option<(usize, String)> = None;
    let mut index = 0;
    while index < tokens.len() {
        let (line, token) = &tokens[index];
        if is_punct(Some(&tokens[index]), '#') && is_punct(tokens.get(index + 1), '[') {
            let mut cursor = index;
            let mut is_test = false;
            let mut path = None;
            while is_punct(tokens.get(cursor), '#') && is_punct(tokens.get(cursor + 1), '[') {
                let end = attribute_end(&tokens, cursor + 1);
                let body: Vec<&RustToken> =
                    tokens[cursor + 2..end - 1].iter().map(|(_, t)| t).collect();
                is_test |= is_test_cfg(&body);
                if let [
                    RustToken::Ident(key),
                    RustToken::Punct('='),
                    RustToken::Str(value, _),
                ] = body.as_slice()
                    && key == "path"
                {
                    path = Some(value.clone());
                }
                cursor = end;
            }
            if is_test {
                index = item_end(&tokens, cursor);
                continue;
            }
            if let Some(path) = path {
                let mut next = cursor;
                while matches!(tokens.get(next), Some((_, RustToken::Ident(word)))
                        if ["pub", "crate", "super", "in"].contains(&word.as_str()))
                    || is_punct(tokens.get(next), '(')
                    || is_punct(tokens.get(next), ')')
                {
                    next += 1;
                }
                redirect = Some((next, path));
            }
        }
        match token {
            RustToken::Punct('{') => depth += 1,
            RustToken::Punct('}') => {
                depth = depth.saturating_sub(1);
                if inline.last().is_some_and(|(_, open)| *open == depth) {
                    inline.pop();
                }
            }
            _ => {}
        }
        if ident(token, "mod")
            && let Some((_, RustToken::Ident(name))) = tokens.get(index + 1)
        {
            if is_punct(tokens.get(index + 2), '{') {
                inline.push((name.clone(), depth));
            } else if is_punct(tokens.get(index + 2), ';') {
                let path = redirect.take().filter(|(at, _)| *at == index);
                scan.modules.push((
                    inline.iter().map(|(outer, _)| outer.clone()).collect(),
                    name.clone(),
                    path.map(|(_, path)| path),
                ));
            }
        }
        if let RustToken::Str(text, lines) = token {
            text_hits(text, |start| lines[start], &mut scan.hits);
        }
        if is_punct(tokens.get(index + 1), '!')
            && is_punct(tokens.get(index + 2), '(')
            && let Some((_, RustToken::Str(included, _))) = tokens.get(index + 3)
        {
            if ident(token, "include_str") {
                scan.includes.push(included.clone());
            } else if ident(token, "include") {
                scan.sources.push(included.clone());
            }
        }
        for (name, stub) in PLACEHOLDER_MACROS {
            if ident(token, name) && is_punct(tokens.get(index + 1), '!') {
                scan.hits.push((*line, stub));
            }
        }
        index += 1;
    }
    scan
}

fn placeholder_stubs(root: &Path) -> Vec<String> {
    let mut pending: Vec<(std::path::PathBuf, bool)> = ["main.rs", "lib.rs"]
        .into_iter()
        .map(|crate_root| (root.join("src").join(crate_root), true))
        .filter(|(path, _)| path.exists())
        .collect();
    let mut scans = std::collections::BTreeMap::new();
    while let Some((path, owns_dir)) = pending.pop() {
        if scans.contains_key(&path) {
            continue;
        }
        let shown = path.strip_prefix(root).unwrap().display().to_string();
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read shipped module {shown}: {error}"));
        let scan = scan_stubs(&source);
        let dir = if owns_dir {
            path.parent().unwrap().to_path_buf()
        } else {
            path.with_extension("")
        };
        for (inline, name, redirect) in &scan.modules {
            let base = inline
                .iter()
                .fold(dir.clone(), |base, outer| base.join(outer));
            let file = base.join(format!("{name}.rs"));
            pending.push(match redirect {
                Some(redirect) if inline.is_empty() => {
                    (path.parent().unwrap().join(redirect), true)
                }
                Some(redirect) => (base.join(redirect), true),
                None if file.exists() => (file, false),
                None => (base.join(name).join("mod.rs"), true),
            });
        }
        for included in &scan.sources {
            pending.push((path.parent().unwrap().join(included), true));
        }
        scans.insert(path, scan);
    }
    let mut hits = Vec::new();
    for (path, scan) in &scans {
        let relative = path.strip_prefix(root).unwrap();
        let parts: Vec<String> = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let fixture = parts.iter().any(|part| part == "fixtures")
            || relative.file_stem().is_some_and(|stem| stem == "fixtures");
        if fixture {
            continue;
        }
        let mut shipped = vec![(parts.join("/"), scan.hits.clone())];
        for included in &scan.includes {
            let file = path.parent().unwrap().join(included);
            let text = fs::read_to_string(&file).expect("read an included text");
            let mut found = Vec::new();
            for (number, text_line) in text.lines().enumerate() {
                text_hits(text_line, |_| number + 1, &mut found);
            }
            let mut shown: Vec<String> = Vec::new();
            for part in file.strip_prefix(root).unwrap().components() {
                match part {
                    std::path::Component::ParentDir => {
                        shown.pop();
                    }
                    std::path::Component::CurDir => {}
                    _ => shown.push(part.as_os_str().to_string_lossy().into_owned()),
                }
            }
            shipped.push((shown.join("/"), found));
        }
        for (shown, found) in shipped {
            for (number, stub) in found {
                hits.push(format!(
                    "{shown}:{number} ships '{stub}' in a user path; \
                     wire the real action or remove the hint/key"
                ));
            }
        }
    }
    hits
}

#[test]
fn a_seeded_placeholder_stub_tree_reports_each_shipped_stub() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/placeholder-stubs");
    let hits = placeholder_stubs(&root);
    eprintln!("{}", hits.join("\n"));
    let wire = "in a user path; wire the real action or remove the hint/key";
    assert_eq!(
        hits,
        [
            format!("src/cli/help.rs:2 ships 'coming soon' {wire}"),
            format!("src/cli/help.rs:3 ships 'coming soon' {wire}"),
            format!("src/cli/report.rs:2 ships 'not implemented' {wire}"),
            format!("src/cli/report.rs:6 ships 'unimplemented!()' {wire}"),
            format!("src/cli/skills/land.md:3 ships 'coming soon' {wire}"),
            format!("src/cli/slash.rs:4 ships 'not implemented' {wire}"),
            format!("src/git.rs:14 ships 'coming soon' {wire}"),
            format!("src/git.rs:19 ships 'todo!()' {wire}"),
            format!("src/store.rs:2 ships 'coming soon' {wire}"),
            format!("src/swarm.rs:2 ships 'coming soon' {wire}"),
            format!("src/tui/banner.rs:2 ships 'coming soon' {wire}"),
            format!("src/tui/brace.rs:11 ships 'todo!()' {wire}"),
            format!("src/tui/draw.rs:7 ships 'todo!()' {wire}"),
            format!("src/tui/inline.rs:3 ships 'unimplemented!()' {wire}"),
            format!("src/tui/keys.rs:3 ships 'todo!()' {wire}"),
            format!("src/tui/progress.rs:2 ships 'coming soon' {wire}"),
            format!("src/tui.rs:6 ships 'coming soon' {wire}"),
            format!("src/view.rs:7 ships 'not implemented' {wire}"),
        ]
    );
}

#[test]
fn no_placeholder_stub_ships_in_a_user_facing_tui_or_cli_path() {
    let hits = placeholder_stubs(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(
        hits.is_empty(),
        "placeholder stubs ship to users:\n{}",
        hits.join("\n")
    );
}

#[cfg(unix)]
#[test]
fn write_executable_replaces_symlink_without_touching_target() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let base = Cleanup(support::scratch_dir("ls-wexec"));
    let dir = &base.0;
    fs::create_dir(dir.join("bin")).unwrap();
    fs::create_dir(dir.join("tools")).unwrap();

    let real_tool = dir.join("real-tool");
    let says = |path: &Path| {
        let output = Command::new(path).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let original = "#!/bin/sh\necho real-tool-original\n";
    support::write_executable(&real_tool, original);

    let middle = dir.join("tools/tmux");
    let link = dir.join("bin/tmux");
    symlink(&real_tool, &middle).unwrap();
    symlink(&middle, &link).unwrap();

    let stub = "#!/bin/sh\necho fake-wrapper\n";
    support::write_executable(&link, stub);

    assert_eq!(says(&real_tool), "real-tool-original\n");
    let meta = fs::symlink_metadata(&link).unwrap();
    assert!(!meta.file_type().is_symlink());
    assert!(meta.file_type().is_file());
    assert_eq!(meta.permissions().mode() & 0o111, 0o111);
    assert_eq!(says(&link), "fake-wrapper\n");

    let replaced = "#!/bin/sh\necho second-wrapper\n";
    support::write_executable(&link, replaced);
    assert_eq!(says(&link), "second-wrapper\n");
    assert_eq!(says(&real_tool), "real-tool-original\n");

    let missing_target = dir.join("does-not-exist");
    let dangling = dir.join("bin/dangling");
    symlink(&missing_target, &dangling).unwrap();
    support::write_executable(&dangling, stub);
    assert!(
        !fs::symlink_metadata(&dangling)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!missing_target.exists());
    assert_eq!(says(&dangling), "fake-wrapper\n");
}

#[cfg(unix)]
#[test]
fn a_stand_in_is_no_new_executable_and_runs_as_its_own_process() {
    use std::io::Write;
    use std::os::unix::{fs::MetadataExt, process::ExitStatusExt};

    let dir = support::scratch_dir("ls-link");
    let (one, two) = (dir.join("one"), dir.join("two"));
    support::write_executable(
        &one,
        "#!/bin/sh\nread -r line\nprintf '%s|' \"$0\" \"$$\" \"$#\" \"$@\" \"$FROM_ENV\" \"$line\"\nexit 7\n",
    );
    support::write_executable(&two, "#!/bin/sh\nkill -TERM $$\n");
    let file = |path: &Path| fs::metadata(path).unwrap();
    if file(&one).dev() == file(&std::env::current_exe().unwrap()).dev() {
        assert_eq!(
            file(&one).ino(),
            file(&two).ino(),
            "each stand-in is the same file"
        );
    }

    let mut child = Command::new(&one)
        .args(["a b", "", "*"])
        .env("FROM_ENV", "given")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    child.stdin.take().unwrap().write_all(b"typed\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("{}|{pid}|3|a b||*|given|typed|", one.display())
    );
    assert_eq!(Command::new(&two).status().unwrap().signal(), Some(15));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tests_link_programs_instead_of_copying_them() {
    let mut files = Vec::new();
    for sources in ["tests", "src", "crates"] {
        test_sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(sources),
            &mut files,
        );
    }
    let copies: Vec<_> = files
        .iter()
        .filter(|path| copies_a_program(&fs::read_to_string(path).unwrap()))
        .map(|path| path.file_name().unwrap())
        .collect();
    assert_eq!(
        copies,
        ["binary_versions.rs"],
        "use support::link_program: macOS checks a copy or a clone again at its first run, a link not. binary_versions.rs copies because an upgrade is a new file. This finds fs::copy of a built binary, named in the call or by a variable of the file; it cannot see one passed to a function, found on PATH or copied by a shell, nor a script made executable by hand"
    );
}

fn copies_a_program(source: &str) -> bool {
    let programs = [concat!("CARGO_BIN", "_EXE_"), concat!("current", "_exe()")];
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut names = Vec::new();
    for statement in source.split(';') {
        let Some(at) = programs.iter().find_map(|name| statement.find(name)) else {
            continue;
        };
        let bound = ["let ", "const ", "static "]
            .iter()
            .filter_map(|keyword| Some(statement[..at].rfind(keyword)? + keyword.len()))
            .max();
        if let Some(bound) = bound {
            let name = statement[bound..].trim_start_matches("mut ");
            names.push(name.split(|c| !word(c)).next().unwrap());
        }
    }
    source.split(concat!("fs::", "copy(")).skip(1).any(|call| {
        let call = call.split(';').next().unwrap();
        let from = call.split(',').next().unwrap();
        let named: String = from.split('"').step_by(2).collect();
        programs.iter().any(|program| from.contains(program))
            || named.split(|c| !word(c)).any(|part| names.contains(&part))
    })
}

#[test]
fn a_copied_program_is_found_by_its_own_name_or_a_variables() {
    let built = concat!("env!(\"CARGO_BIN", "_EXE_langspan\")");
    let copy = concat!("fs::", "copy");
    assert!(copies_a_program(&format!("{copy}({built}, &to).unwrap();")));
    assert!(copies_a_program(&format!(
        "let binary = var.map_or_else(|| {{ PathBuf::from({built}) }}, PathBuf::from);
         {copy}(&binary, &to).unwrap();"
    )));
    assert!(!copies_a_program(&format!(
        "let binary = {built}; {copy}(home.join(\"binary\"), &to).unwrap();"
    )));
}

fn test_settings_a_release_might_read(source: &str) -> Vec<String> {
    let setting = concat!("\"LANGSPAN", "_TEST_");
    let tests = concat!("#[cfg(test)]", "\nmod tests {");
    let (before_tests, tests) = source.split_once(tests).unwrap_or((source, ""));
    let after_tests = tests.split_once("\n}\n").map_or("", |(_, after)| after);
    let program: String = [before_tests, "\n", after_tests]
        .iter()
        .flat_map(|part| part.lines())
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    let mut found = Vec::new();
    for (at, _) in program.match_indices(setting) {
        let rest = &program[at + 1..];
        let end = rest.find(|c: char| !c.is_ascii_uppercase() && c != '_');
        let (name, after) = rest.split_at(end.unwrap());
        let assigned_in_a_sample_command = after.starts_with('=');
        let before = program[..at].trim_end();
        let read_in_debug_only = ["var(", "var_os(", "at_most("]
            .iter()
            .any(|call| before.ends_with(&format!("test_setting::{call}")));
        if !assigned_in_a_sample_command && !read_in_debug_only {
            found.push(name.into());
        }
    }
    found
}

#[test]
fn a_release_build_reads_no_test_setting() {
    let name = concat!("\"LANGSPAN", "_TEST_A\"");
    for read in [
        format!("fn f() {{ std::env::var({name}) }}"),
        format!("fn f() {{ std::env::var_os(\n    {name},\n) }}"),
        format!("const A: &str = {name};\nfn f() {{ env::var(A) }}"),
        format!("fn f(x: char) {{ x == '{{'; }}\nfn g() {{ env::var({name}) }}"),
        format!("#[cfg(any(debug_assertions, unix))]\nfn f() {{ env::var({name}) }}"),
        format!("const A: &str = {name};\nfn f() {{ limit(A, 3) }}"),
        format!("use std::env::var;\nconst A: &str = {name};\nfn f() {{ var(A) }}"),
        format!("const A: &str = {name};\nfn f() {{\n    std::env::var(\n        A,\n    )\n}}"),
        format!("const A: &str = {name};\nfn f() {{ env::vars_os().any(|(n, _)| n == A) }}"),
        format!("pub const A: &str = {name};"),
        format!("fn f() {{ x(crate::text::test_setting::var(\"B\"), std::env::var({name})) }}"),
        format!("fn f() {{ configured_limit(std::env::var({name})) }}"),
        format!("#[cfg(test)]\nmod tests {{\n    use a;\n}}\nfn f() {{ env::var({name}) }}"),
    ] {
        assert_eq!(test_settings_a_release_might_read(&read).len(), 1, "{read}");
    }
    let only_in_debug = format!("fn f() {{ crate::text::test_setting::var({name}) }}");
    assert!(test_settings_a_release_might_read(&only_in_debug).is_empty());
    let sample = format!(
        "fn f() {{ judge({}= git push\") }}",
        name.trim_end_matches('"')
    );
    assert!(test_settings_a_release_might_read(&sample).is_empty());
    let reader = fs::read_to_string("src/text/test_setting.rs").unwrap();
    assert_eq!(reader.matches("env::var").count(), 1);
    assert!(reader.contains("if cfg!(debug_assertions) {\n        std::env::var_os(name)"));

    let mut files = Vec::new();
    for sources in ["src", "crates"] {
        test_sources(Path::new(sources), &mut files);
    }
    let mut found: Vec<_> = files
        .iter()
        .filter(|path| !path.to_str().unwrap().ends_with("_tests.rs"))
        .filter(|path| !path.ends_with("option_matrix.rs"))
        .flat_map(|path| {
            test_settings_a_release_might_read(&fs::read_to_string(path).unwrap())
                .into_iter()
                .map(|name| format!("{}: {name}", path.display()))
        })
        .collect();
    let gated: [(&str, &str, &[&str]); 8] = [
        (
            "src/cli/hook.rs",
            "#[cfg(debug_assertions)]\nfn effective_budget(",
            &["CONFLICT_WAIT_MS", "HOOK_BUDGET_MS"],
        ),
        (
            "src/daemon.rs",
            "            panic!(",
            &["PANIC_ON_REQUEST"],
        ),
        (
            "src/daemon/index_worker.rs",
            "fixture_gate::configured(path, \"LANGSPAN",
            &["INDEX_OPEN_GATE"],
        ),
        (
            "src/daemon/remote_worker.rs",
            "        panic!(",
            &["PANIC_IN_THREAD"],
        ),
        (
            "src/daemon/workspace_reader.rs",
            "let mut gate = crate::store::fixture_gate::configured(",
            &["WORKSPACE_READER_GATE"],
        ),
        (
            "src/store.rs",
            "compaction_gate: configured_gate(path, ",
            &["COMPACT_GATE"],
        ),
        (
            "src/time/clock.rs",
            "#[cfg(all(unix, debug_assertions))]\nfn test_ahead_ms(",
            &["CLOCK_AHEAD"],
        ),
        (
            "src/tmux.rs",
            "test_setting::var(CALL_TIMEOUT_OVERRIDE_ENV)",
            &["SWARM_CALL_MS"],
        ),
    ];
    let mut known = Vec::new();
    for (path, gate, names) in gated {
        assert!(fs::read_to_string(path).unwrap().contains(gate), "{path}");
        let prefix = concat!("LANGSPAN", "_TEST_");
        known.extend(names.iter().map(|name| format!("{path}: {prefix}{name}")));
    }
    found.sort();
    assert_eq!(
        found, known,
        "read it with crate::text::test_setting, which answers nothing in a release build"
    );
}

fn names_its_file(program: &str, folder: &str, file: &str) -> bool {
    let module = file.trim_end_matches(".rs");
    let line = format!("\n#[path = \"{folder}/{file}\"]\nmod {module}");
    format!("\n{program}").contains(&line)
}

const JOINED: [&str; 9] = [
    "awareness",
    "coordinator",
    "hosts",
    "land",
    "live",
    "ownership",
    "quick",
    "shipped",
    "swarm",
];

const ALONE: [&str; 15] = [
    "adr_numbers",
    "ci_workflows",
    "claims",
    "demo",
    "engineering_knowledge",
    "formal_model_sources",
    "install_script",
    "protocol_conformance",
    "ratchets",
    "readme_and_agent_docs",
    "setup",
    "swarm_launch",
    "tool_count_in_docs",
    "versions_in_docs",
    "windows_coordinator",
];

#[test]
fn a_new_test_file_joins_a_program_that_exists() {
    let mut found: Vec<String> = fs::read_dir("tests")
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".rs").map(str::to_owned)
        })
        .collect();
    found.sort();
    let mut known = [&JOINED[..], &ALONE].concat();
    known.sort_unstable();
    assert_eq!(
        found, known,
        "each program in tests/ links the whole library again: put a new file in the folder of the program on its subject, and name it there"
    );
}

#[test]
fn every_file_of_a_joined_test_program_is_a_module_of_it() {
    let program = "#[path = \"core/a.rs\"]\nmod a;\n// #[path = \"core/b.rs\"]\nmod b;\n";
    assert!(names_its_file(program, "core", "a.rs"));
    assert!(!names_its_file(program, "core", "b.rs"));
    let renamed = "#[path = \"core/a.rs\"]\nmod z;\n";
    assert!(!names_its_file(renamed, "core", "a.rs"));
    let mut files = Vec::new();
    for tests in [
        "crates/langspan-core/tests/core",
        "crates/langspan-graph/tests/languages",
    ] {
        test_sources(Path::new(tests), &mut files);
    }
    for folder in JOINED {
        let entries = fs::read_dir(Path::new("tests").join(folder)).unwrap();
        let direct = entries.map(|entry| entry.unwrap().path());
        files.extend(direct.filter(|path| path.extension().is_some_and(|ext| ext == "rs")));
    }
    files.extend(
        ["event_vectors.rs", "tolerant_responses.rs"]
            .map(|read_by_tier1| Path::new("crates/langspan-core/tests/core").join(read_by_tier1)),
    );
    files.retain(|file| {
        let folder = file.parent().unwrap();
        let program = fs::read_to_string(folder.with_extension("rs")).unwrap();
        let name = |path: &Path| path.file_name().unwrap().to_str().unwrap().to_owned();
        !names_its_file(&program, &name(folder), &name(file))
    });
    assert!(
        files.is_empty(),
        "the .rs file beside its folder needs `#[path = \"FOLDER/FILE.rs\"] mod FILE;` for {files:?}, or its tests never run"
    );
}
