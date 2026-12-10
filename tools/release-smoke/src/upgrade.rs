use crate::contents::{anonymous_owner_flags, tar_owner_problems};
use crate::packaged::{Outcome, QUICK, SLOW, find_tool, private_dir, write};
use crate::proc;
use crate::report::Status;
use crate::sandbox::{REPLAYED, Sandbox};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const SUITE: &str = "upgrade";
pub const MANIFEST: &str = "fixture.tsv";
pub const ARCHIVE: &str = "state.tar.gz";
pub const STORE: &str = "state.sqlite3";
pub const KEPT: &[&str] = &[STORE, "config.json"];

pub fn default_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/golden-0.56.0")
}

pub fn manifest_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('\t'))
        .map(str::to_owned)
}

fn version(sandbox: &Sandbox, binary: &Path) -> Result<String, String> {
    let said = sandbox
        .cli(binary, &["--version"])?
        .require_success()?
        .stdout
        .clone();
    said.trim()
        .strip_prefix("langspan ")
        .map(str::to_owned)
        .ok_or_else(|| format!("{} --version said {said:?}", binary.display()))
}

pub fn golden(released: &Path, out: &Path) -> Outcome {
    let mut sandbox = match Sandbox::new("golden", &[]) {
        Ok(sandbox) => sandbox,
        Err(error) => return failed(error),
    };
    let result = (|| {
        let mut released_version = String::new();
        sandbox.step("version", |s| {
            released_version = version(s, released)?;
            Ok(released_version.clone())
        })?;
        sandbox.step("daemon", |s| s.start_daemon(released))?;
        sandbox.step("seed", |s| s.seed(released))?;
        sandbox.step("daemon-stop", Sandbox::stop_daemon)?;
        sandbox.step("capture", |s| capture(s, out, &released_version))
    })();
    sandbox.finish(result, false)
}

fn capture(sandbox: &Sandbox, out: &Path, version: &str) -> Result<String, String> {
    if out.exists() {
        return Err(format!("{} exists; choose a new directory", out.display()));
    }
    let staged = sandbox.base.join("capture");
    private_dir(&staged)?;
    let entries = fs::read_dir(sandbox.state())
        .map_err(|error| format!("list {}: {error}", sandbox.state().display()))?;
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names.iter().filter(|name| name.starts_with(STORE)) {
        fs::copy(sandbox.state().join(name), staged.join(name))
            .map_err(|error| format!("copy {name}: {error}"))?;
    }
    let mut compact = sandbox.command(find_tool("sqlite3")?, &staged);
    compact.args([
        STORE,
        "PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE; VACUUM;",
    ]);
    sandbox.ok(&mut compact, SLOW)?;
    let mut kept: Vec<&str> = Vec::new();
    for name in KEPT {
        if staged.join(name).is_file() {
            kept.push(name);
        }
    }
    if !kept.contains(&STORE) || staged.join(format!("{STORE}-wal")).exists() {
        return Err(format!(
            "{STORE} did not fold its write-ahead log into one file; the fixture would not be self-contained"
        ));
    }
    fs::create_dir_all(out).map_err(|error| format!("create {}: {error}", out.display()))?;
    let tar_tool = find_tool("tar")?;
    let flavour = sandbox
        .ok(sandbox.command(&tar_tool, &staged).arg("--version"), QUICK)?
        .stdout;
    let mut tar = sandbox.command(&tar_tool, &staged);
    tar.args(anonymous_owner_flags(&flavour)?)
        .arg("-czf")
        .arg(out.join(ARCHIVE))
        .args(&kept);
    sandbox.ok(&mut tar, SLOW)?;
    let login = std::env::var("USER").unwrap_or_default();
    let problems = archive_owner_problems(&out.join(ARCHIVE), &sandbox.base, &login)?;
    if !problems.is_empty() {
        return Err(format!(
            "{ARCHIVE} would carry this machine's identity: {}",
            problems.join("; ")
        ));
    }
    write(
        &out.join(MANIFEST),
        &format!(
            "version\t{version}\nhome\t{}\nworkspace\tapp\nroot\t{}\n",
            sandbox.home.display(),
            sandbox.work().display()
        ),
    )?;
    Ok(format!(
        "kept {} of the state directory's {}, compacted into {ARCHIVE}",
        kept.join(", "),
        names.join(", ")
    ))
}

pub fn archive_owner_problems(
    archive: &Path,
    scratch: &Path,
    login: &str,
) -> Result<Vec<String>, String> {
    let dir = scratch.join("owner-check");
    private_dir(&dir)?;
    let packed = dir.join("archive.tar.gz");
    fs::copy(archive, &packed).map_err(|error| format!("copy {}: {error}", archive.display()))?;
    let mut gunzip = Command::new(find_tool("gzip")?);
    gunzip.arg("-d").arg(&packed);
    proc::run(&mut gunzip, QUICK)?.require_success()?;
    let unpacked = dir.join("archive.tar");
    let bytes =
        fs::read(&unpacked).map_err(|error| format!("read {}: {error}", unpacked.display()))?;
    fs::remove_dir_all(&dir).map_err(|error| format!("remove {}: {error}", dir.display()))?;
    Ok(tar_owner_problems(&bytes, login))
}

pub fn unpack_store(sandbox: &Sandbox, fixture: &Path) -> Result<(), String> {
    fs::create_dir_all(sandbox.home.join(".local/state"))
        .map_err(|error| format!("create the state parent: {error}"))?;
    let state = sandbox.state();
    private_dir(&state)?;
    let mut tar = sandbox.command(find_tool("tar")?, &state);
    tar.arg("-xzf").arg(fixture.join(ARCHIVE));
    sandbox.ok(&mut tar, SLOW)?;
    for name in KEPT {
        let path = state.join(name);
        if path.exists() {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("chmod {}: {error}", path.display()))?;
        }
    }
    Ok(())
}

fn failed(error: String) -> Outcome {
    Outcome {
        steps: Vec::new(),
        base: PathBuf::new(),
        error: Some(error),
    }
}

pub struct Options {
    pub candidate: PathBuf,
    pub fixture: PathBuf,
    pub from_npm_latest: bool,
    pub npm_registry: Option<String>,
    pub keep: bool,
}

fn restore(sandbox: &mut Sandbox, fixture: &Path) -> Result<String, String> {
    let manifest = fs::read_to_string(fixture.join(MANIFEST))
        .map_err(|error| format!("read {}: {error}", fixture.join(MANIFEST).display()))?;
    let made_by = manifest_value(&manifest, "version")
        .ok_or_else(|| format!("{MANIFEST} names no version"))?;
    let old_root = manifest_value(&manifest, "root")
        .ok_or_else(|| format!("{MANIFEST} names no workspace root"))?;
    unpack_store(sandbox, fixture)?;
    let work = sandbox.work();
    let work_text = work.to_string_lossy().into_owned();
    sandbox.git(&sandbox.base, &["init", "-q", "-b", "trunk", &work_text])?;
    Ok(format!(
        "store written by langspan {made_by}, workspace app at {old_root} on that machine"
    ))
}

fn relocate(sandbox: &Sandbox, candidate: &Path) -> Result<String, String> {
    let work = sandbox.work().to_string_lossy().into_owned();
    sandbox
        .cli(
            candidate,
            &[
                "workspace",
                "move",
                "app",
                &work,
                "--request-id",
                "upgrade-move",
            ],
        )?
        .require_success()?;
    let deadline = Instant::now() + SLOW;
    let mut watch = ScanWatch::default();
    let mut asked = 0;
    while Instant::now() < deadline {
        asked += 1;
        let after = watch.after.to_string();
        let page = sandbox
            .cli(
                candidate,
                &[
                    "events",
                    "--after",
                    &after,
                    "--limit",
                    &EVENTS_PAGE.to_string(),
                    "--json",
                ],
            )?
            .require_success()?
            .stdout
            .clone();
        let read = watch.read(&page);
        if watch.scanned {
            return Ok(format!(
                "workspace app now at {work}; its scan finished after {asked} read(s) of the event log, through event {}",
                watch.after
            ));
        }
        if read < EVENTS_PAGE {
            std::thread::sleep(POLL_PAUSE.min(deadline.saturating_duration_since(Instant::now())));
        }
    }
    Err(format!(
        "the coordinator recorded no workspace_git_observed for app after the move within {SLOW:?}"
    ))
}

pub const EVENTS_PAGE: usize = 1000;
pub const POLL_PAUSE: Duration = Duration::from_millis(25);

#[derive(Default)]
pub struct ScanWatch {
    pub after: u64,
    pub moved: bool,
    pub scanned: bool,
}

impl ScanWatch {
    pub fn read(&mut self, page: &str) -> usize {
        let mut read = 0;
        for chunk in page.split("{\"seq\":").skip(1) {
            read += 1;
            let digits: String = chunk.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(seq) = digits.parse::<u64>() {
                self.after = self.after.max(seq);
            }
            if chunk.contains("\"workspace_moved\"") {
                self.moved = true;
            }
            if self.moved && chunk.contains("\"workspace_git_observed\"") {
                self.scanned = true;
            }
        }
        read
    }
}

fn verify(sandbox: &Sandbox, candidate: &Path) -> Result<String, String> {
    let ran = sandbox.cli(candidate, &["events", "verify"])?;
    ran.require_success()?;
    Ok(proc::tail(&ran.stdout, 1))
}

fn check(sandbox: &mut Sandbox, candidate: &Path) -> Result<(), String> {
    sandbox.step("events-verify", |s| verify(s, candidate))?;
    sandbox.step("replay-before-start", |s| s.replay(candidate, REPLAYED))?;
    sandbox.step("daemon", |s| s.start_daemon(candidate))?;
    sandbox.step("relocate", |s| relocate(s, candidate))?;
    sandbox.step("doctor", |s| s.doctor(candidate))?;
    sandbox.step("replay", |s| s.replay(candidate, REPLAYED))?;
    Ok(())
}

pub fn run(options: &Options) -> Outcome {
    let mut sandbox = match Sandbox::new(SUITE, &[]) {
        Ok(sandbox) => sandbox,
        Err(error) => return failed(error),
    };
    let result = (|| {
        sandbox.step("candidate", |s| version(s, &options.candidate))?;
        sandbox.step("restore", |s| restore(s, &options.fixture))?;
        check(&mut sandbox, &options.candidate)
    })();
    sandbox.finish(result, options.keep)
}

pub fn run_from_npm_latest(options: &Options) -> Outcome {
    let mut sandbox = match Sandbox::new("upgrade-npm-latest", &["node", "npm"]) {
        Ok(sandbox) => sandbox,
        Err(error) => return failed(error),
    };
    let started = Instant::now();
    let npm = match crate::packaged::find_tool("npm") {
        Ok(npm) => npm,
        Err(error) => return failed(error),
    };
    let npm_command = |sandbox: &Sandbox| {
        let mut command = sandbox.command(&npm, &sandbox.home);
        if let Some(registry) = &options.npm_registry {
            command.env("npm_config_registry", registry);
        }
        command
    };
    let mut view = npm_command(&sandbox);
    view.env("npm_config_fetch_retries", "0")
        .args(["view", "langspan@latest", "version"]);
    let refused = match sandbox.run(&mut view, Duration::from_secs(60)) {
        Ok(ran) if ran.status.success() => Ok(ran.stdout.trim().to_owned()),
        Ok(ran) if npm_unreachable(&ran.text()) => return skipped(sandbox, started, &ran.text()),
        Ok(ran) => Err(ran.text()),
        Err(error) if error.contains(proc::PAST_LIMIT) => {
            return skipped(sandbox, started, &error);
        }
        Err(error) => Err(error),
    };
    let latest = match refused {
        Ok(latest) => latest,
        Err(said) => {
            let result = sandbox
                .step("npm-latest", |_| {
                    let code = said
                        .lines()
                        .find(|line| line.contains("error code"))
                        .unwrap_or("npm gave no error code");
                    Err(format!(
                        "npm reached no usable langspan@latest, and the registry was not unreachable: {code}; {}",
                        proc::tail(&said, 5).replace('\n', " ")
                    ))
                });
            return sandbox.finish(result, options.keep);
        }
    };
    let result = (|| {
        let installed = sandbox.home.join(".npm-global/bin/langspan");
        sandbox.step("install-latest", |s| {
            let prefix = s.home.join(".npm-global");
            let mut install = npm_command(s);
            install
                .args(["install", "--global", "--prefix"])
                .arg(&prefix)
                .arg(format!("langspan@{latest}"));
            s.ok(&mut install, SLOW)?;
            version(s, &installed).map(|v| format!("langspan@latest is {v}"))
        })?;
        sandbox.step("candidate", |s| version(s, &options.candidate))?;
        let vendor = sandbox
            .home
            .join(".npm-global/lib/node_modules/langspan/vendor/langspan");
        sandbox.step("daemon-latest", |s| s.start_daemon(&vendor))?;
        sandbox.step("seed", |s| s.seed(&installed))?;
        sandbox.step("daemon-latest-stop", Sandbox::stop_daemon)?;
        sandbox.step("replay-before-start", |s| {
            s.replay(&options.candidate, REPLAYED)
        })?;
        sandbox.step("daemon", |s| s.start_daemon(&options.candidate))?;
        sandbox.step("doctor", |s| s.doctor(&options.candidate))?;
        sandbox.step("replay", |s| s.replay(&options.candidate, REPLAYED))?;
        Ok(())
    })();
    sandbox.finish(result, options.keep)
}

const UNREACHABLE: &[&str] = &[
    "ENOTFOUND",
    "EAI_AGAIN",
    "ECONNREFUSED",
    "ECONNRESET",
    "ETIMEDOUT",
    "ESOCKETTIMEDOUT",
    "EHOSTUNREACH",
    "ENETUNREACH",
    "ENETDOWN",
    "EADDRNOTAVAIL",
];

const REFUSED: &[&str] = &["E401", "E403", "E404", "ENEEDAUTH", "EOTP"];

pub fn npm_unreachable(said: &str) -> bool {
    let code = |codes: &[&str]| {
        said.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| codes.contains(&word))
    };
    code(UNREACHABLE) && !code(REFUSED)
}

fn skipped(mut sandbox: Sandbox, started: Instant, why: &str) -> Outcome {
    let detail = format!(
        "skipped: npm could not reach the registry for langspan@latest, so the npm upgrade path was not tested: {}",
        proc::tail(why, 3).replace('\n', " ")
    );
    eprintln!("release-smoke upgrade: {detail}");
    sandbox.record("npm-latest", Status::Skip, started, &detail);
    sandbox.record(crate::report::TOTAL, Status::Skip, started, &detail);
    let _ = fs::remove_dir_all(&sandbox.base);
    Outcome {
        steps: std::mem::take(&mut sandbox.steps),
        base: sandbox.base.clone(),
        error: None,
    }
}
