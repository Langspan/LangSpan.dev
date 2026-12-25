use crate::contents::{self, ARCHIVE_REQUIRED, NPM_REQUIRED, TARGETS};
use crate::proc::{self, Background, Parent, Ran};
use crate::report::{Status, Step, TOTAL};
use crate::two_sessions;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub mod upgrade;

pub const SUITE: &str = "packaged";
pub(crate) const QUICK: Duration = Duration::from_secs(120);
pub(crate) const SLOW: Duration = Duration::from_secs(600);
pub(crate) const READY: &str = "\"event\":\"daemon_ready\"";

const LOCAL_INSTALL: &str = r#"
const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const [root, served] = process.argv.slice(1);
const { install } = require(path.join(root, 'install.js'));
const server = http.createServer((request, response) => {
  const file = path.join(served, path.normalize(decodeURIComponent(request.url)));
  if (!file.startsWith(served + path.sep)) return response.writeHead(404).end();
  fs.readFile(file, (error, bytes) => response.writeHead(error ? 404 : 200).end(error ? '' : bytes));
});
server.listen(0, '127.0.0.1', async () => {
  try {
    console.log(await install({ root, base: `http://127.0.0.1:${server.address().port}` }));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  } finally {
    server.close();
  }
});
"#;

const TIMED_RUNS: usize = 9;
pub const STARTUP_LIMIT: Duration = Duration::from_millis(20);
pub const REPLAY_LIMIT: Duration = Duration::from_millis(10);

pub(crate) const GATE: &str = "#!/bin/sh\ntest -f base.txt\n";
pub(crate) const POLICY: &str = r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"]}"#;

const NOT_AGREED: &str = "the person has not agreed yet to what is checked and pushed here";
const NOT_THE_PERSON: &str = "Only the owner can switch the line on or off";
const AGREED: &str = "The person agreed: finished work that passes the check goes to ";
const NOBODY_CAN_AGREE: &str =
    "nobody can give the yes here, because a shell that launchd started is above this check";

pub enum Candidate {
    Binary(PathBuf),
    Release {
        dir: PathBuf,
        tarball: Option<PathBuf>,
    },
}

pub enum Published {
    Latest,
    Program(PathBuf),
}

pub struct Options {
    pub candidate: Candidate,
    pub upgrade_from: Option<Published>,
    pub source: PathBuf,
    pub keep: bool,
    /// Replaces startup time and the extra time for replay in tests.
    /// The commands still run.
    pub fixed_time: Option<Duration>,
}

pub struct Outcome {
    pub steps: Vec<Step>,
    pub base: PathBuf,
    pub error: Option<String>,
}

struct Tools {
    node: PathBuf,
    npm: PathBuf,
    git: PathBuf,
    tar: PathBuf,
    script: PathBuf,
}

struct Smoke {
    base: PathBuf,
    home: PathBuf,
    path: OsString,
    dirs: Vec<PathBuf>,
    real_home: Option<String>,
    tools: Tools,
    steps: Vec<Step>,
    version: String,
    tarball: PathBuf,
    served: PathBuf,
    daemon: Option<Background>,
}

pub fn nobody_can_agree(macos: bool, above: &[Parent]) -> bool {
    let [.., top, first] = above else {
        return false;
    };
    let is_shell = matches!(
        top.name.trim_start_matches('-'),
        "sh" | "bash" | "zsh" | "dash" | "fish" | "ksh"
    );
    macos && first.pid == 1 && is_shell
}

pub fn find_tool(name: &str) -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| {
            fs::metadata(candidate)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
        .ok_or_else(|| format!("{name} is not on PATH; the packaged smoke test needs it"))
}

fn tools() -> Result<Tools, String> {
    Ok(Tools {
        node: find_tool("node")?,
        npm: find_tool("npm")?,
        git: find_tool("git")?,
        tar: find_tool("tar")?,
        script: find_tool("script")?,
    })
}

pub fn sha256(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub(crate) fn private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| format!("create {}: {error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("chmod {}: {error}", path.display()))
}

pub(crate) fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

pub(crate) fn copy(from: &Path, to: &Path) -> Result<(), String> {
    fs::copy(from, to)
        .map(drop)
        .map_err(|error| format!("copy {} to {}: {error}", from.display(), to.display()))
}

pub(crate) fn scratch_base() -> Result<PathBuf, String> {
    let tmp = fs::canonicalize("/tmp").map_err(|error| format!("resolve /tmp: {error}"))?;
    for attempt in 0..1000 {
        let base = tmp.join(format!("rs-{}-{attempt}", std::process::id()));
        match fs::create_dir(&base) {
            Ok(()) => {
                fs::set_permissions(&base, fs::Permissions::from_mode(0o700))
                    .map_err(|error| format!("chmod {}: {error}", base.display()))?;
                return Ok(base);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("create {}: {error}", base.display())),
        }
    }
    Err(format!(
        "{} holds 1000 earlier smoke directories of this process id; remove them",
        tmp.display()
    ))
}

pub fn resolves_inside(path: &Path, home: &Path) -> Result<(), String> {
    let resolved = fs::canonicalize(path)
        .map_err(|error| format!("{} is missing after install: {error}", path.display()))?;
    if resolved.starts_with(home) {
        return Ok(());
    }
    Err(format!(
        "{} resolves to {}, outside the isolated HOME {}",
        path.display(),
        resolved.display(),
        home.display()
    ))
}

pub fn host_home_leak(text: &str, host_home: &str, passed_in: &[PathBuf]) -> bool {
    let mut rest = text.to_owned();
    for dir in passed_in {
        let npm_package = dir
            .parent()
            .filter(|_| dir.ends_with("bin"))
            .map(|prefix| format!("{}/", prefix.join("lib/node_modules/npm").display()));
        for exempt in [Some(dir.to_string_lossy().into_owned()), npm_package]
            .into_iter()
            .flatten()
        {
            if exempt.len() > host_home.len() && exempt.starts_with(host_home) {
                rest = rest.replace(&exempt, "");
            }
        }
    }
    rest.contains(host_home)
}

pub fn executable(path: &Path) -> Result<(), String> {
    let meta = fs::metadata(path)
        .map_err(|error| format!("{} is missing after install: {error}", path.display()))?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return Err(format!(
            "{} is not an executable file (mode {:o})",
            path.display(),
            meta.permissions().mode()
        ));
    }
    Ok(())
}

pub fn outside(text: &str, base: &Path) -> Vec<String> {
    let base = base.to_string_lossy();
    let mut found: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '`')
        .map(|token| token.trim_end_matches([':', ',', '.', ';', ')', ']', '}']))
        .filter(|token| token.starts_with('/') && token.len() > 1)
        .filter(|token| {
            !(token.starts_with(base.as_ref())
                && token[base.len()..].chars().next().is_none_or(|c| c == '/'))
        })
        .map(str::to_owned)
        .collect();
    found.dedup();
    found
}

pub(crate) fn problems(doctor_json: &str) -> Option<u64> {
    let after = doctor_json.split_once("\"problems\":")?.1.trim_start();
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

enum Timing {
    Startup,
    Replay,
}

fn timed(
    timing: Timing,
    fixed: Option<Duration>,
    mut elapsed: impl FnMut(&str) -> Result<Duration, String>,
) -> Result<String, String> {
    let mut samples = Vec::with_capacity(TIMED_RUNS);
    for run in 0..=TIMED_RUNS {
        let start = elapsed("--version")?;
        let took = match timing {
            Timing::Startup => start,
            Timing::Replay => elapsed("replay")?.saturating_sub(start),
        };
        if run > 0 {
            samples.push(fixed.unwrap_or(took));
        }
    }
    match timing {
        Timing::Startup => within(STARTUP_LIMIT, &samples),
        Timing::Replay => {
            let took = median(&samples)?.as_millis();
            let allowed = REPLAY_LIMIT.as_millis();
            let detail = format!(
                "replay needs {took} ms beyond the start (median of {TIMED_RUNS}), limit {allowed} ms"
            );
            if took > allowed {
                return Err(format!("{detail} (over the limit)"));
            }
            Ok(detail)
        }
    }
}

fn median(samples: &[Duration]) -> Result<Duration, String> {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    sorted
        .get(sorted.len() / 2)
        .copied()
        .ok_or_else(|| "nothing was timed".into())
}

pub fn within(limit: Duration, samples: &[Duration]) -> Result<String, String> {
    let median = median(samples)?;
    let (took, allowed) = (median.as_millis(), limit.as_millis());
    if took > allowed {
        return Err(format!(
            "took {took} ms (median of {}), over the limit of {allowed} ms; find what slowed it, or measure it on the release's runners and raise the limit in tools/release-smoke/src/packaged.rs",
            samples.len()
        ));
    }
    Ok(format!("{took} ms (median), limit {allowed} ms"))
}

impl Smoke {
    fn command(&self, program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(cwd)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", &self.path)
            .env("TMPDIR", self.base.join("tmp"))
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("npm_config_update_notifier", "false")
            .env("npm_config_fund", "false")
            .env("npm_config_audit", "false");
        command
    }

    fn langspan(&self) -> PathBuf {
        self.home.join(".npm-global/bin/langspan")
    }

    fn work(&self) -> PathBuf {
        self.base.join("repo/work")
    }

    fn hub(&self) -> PathBuf {
        self.base.join("repo/hub.git")
    }

    fn leak_check(&self, shown: &str, text: &str) -> Result<(), String> {
        match &self.real_home {
            Some(home) if host_home_leak(text, home, &self.dirs) => Err(format!(
                "{shown} printed the host's own home directory, so a path resolved outside the isolated HOME:\n{}",
                proc::tail(text, 40)
            )),
            _ => Ok(()),
        }
    }

    fn run(&self, command: &mut Command, limit: Duration) -> Result<Ran, String> {
        let ran = proc::run(command, limit)?;
        self.leak_check(&ran.shown, &ran.text())?;
        Ok(ran)
    }

    fn ok(&self, command: &mut Command, limit: Duration) -> Result<Ran, String> {
        let ran = self.run(command, limit)?;
        ran.require_success()?;
        Ok(ran)
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let mut command = self.command(&self.tools.git, cwd);
        command
            .args(args)
            .env("GIT_AUTHOR_NAME", "Smoke")
            .env("GIT_AUTHOR_EMAIL", "smoke@example.invalid")
            .env("GIT_COMMITTER_NAME", "Smoke")
            .env("GIT_COMMITTER_EMAIL", "smoke@example.invalid");
        Ok(self.ok(&mut command, QUICK)?.stdout)
    }

    fn cli(&self, args: &[&str], limit: Duration) -> Result<Ran, String> {
        let work = self.work();
        let cwd = if work.is_dir() {
            work
        } else {
            self.home.clone()
        };
        let mut command = self.command(self.langspan(), &cwd);
        command.args(args);
        self.run(&mut command, limit)
    }

    fn step(
        &mut self,
        name: &str,
        work: impl FnOnce(&mut Self) -> Result<String, String>,
    ) -> Result<(), String> {
        let started = Instant::now();
        let result = work(self);
        let millis = started.elapsed().as_millis();
        let (status, detail) = match &result {
            Ok(detail) => (Status::Pass, detail.clone()),
            Err(error) => (Status::Fail, error.clone()),
        };
        self.steps.push(Step {
            suite: SUITE.into(),
            step: name.into(),
            status,
            millis,
            detail,
        });
        result.map(drop).map_err(|error| format!("{name}: {error}"))
    }

    fn stage_binary(&mut self, binary: &Path, source: &Path) -> Result<String, String> {
        let mut command = self.command(binary, &self.base);
        let said = self.ok(command.arg("--version"), QUICK)?.stdout;
        self.version = said
            .trim()
            .strip_prefix("langspan ")
            .ok_or_else(|| format!("{} --version said {said:?}", binary.display()))?
            .to_owned();
        let target = contents::host_target()
            .ok_or("this platform has no LangSpan release target; run on macOS or Linux")?;
        let stem = contents::archive_stem(&self.version, target);
        let staged = self.base.join("pack/archive").join(&stem);
        fs::create_dir_all(&staged)
            .map_err(|error| format!("create {}: {error}", staged.display()))?;
        copy(binary, &staged.join("langspan"))?;
        for file in ["LICENSE", "NOTICE", "README.md", "CHANGELOG.md"] {
            copy(&source.join(file), &staged.join(file))?;
        }
        let release = self.served.join(format!("v{}", self.version));
        fs::create_dir_all(&release)
            .map_err(|error| format!("create {}: {error}", release.display()))?;
        let archive = release.join(format!("{stem}.tar.gz"));
        let mut tar = self.command(&self.tools.tar, &self.base);
        tar.arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(self.base.join("pack/archive"))
            .arg(&stem);
        self.ok(&mut tar, SLOW)?;
        let digest = sha256(&archive)?;
        let sums: String = TARGETS
            .iter()
            .map(|(_, _, each)| {
                format!(
                    "{digest}  {}.tar.gz\n",
                    contents::archive_stem(&self.version, each)
                )
            })
            .collect();
        let sums_path = self.base.join("pack/SHA256SUMS");
        write(&sums_path, &sums)?;
        self.tarball = self.stage_and_pack(&sums_path, source)?;
        Ok(format!(
            "langspan {} packed as {} from --binary; the release archive's notices file is checked only with --release-dir",
            self.version,
            self.tarball.display()
        ))
    }

    fn stage_release(
        &mut self,
        dir: &Path,
        tarball: Option<&Path>,
        source: &Path,
    ) -> Result<String, String> {
        let sums_path = dir.join("SHA256SUMS");
        let sums = fs::read_to_string(&sums_path)
            .map_err(|error| format!("read {}: {error}", sums_path.display()))?;
        self.version = contents::version_of(&sums)
            .ok_or_else(|| format!("{} lists no langspan archive", sums_path.display()))?;
        let target = contents::host_target()
            .ok_or("this platform has no LangSpan release target; run on macOS or Linux")?;
        let stem = contents::archive_stem(&self.version, target);
        let name = format!("{stem}.tar.gz");
        let archive = dir.join(&name);
        let pinned = contents::sums_line(&sums, &name)
            .ok_or_else(|| format!("{} does not list {name}", sums_path.display()))?;
        let actual = sha256(&archive)?;
        if actual != pinned {
            return Err(format!(
                "{name} has SHA-256 {actual}, but SHA256SUMS pins {pinned}"
            ));
        }
        let mut list = self.command(&self.tools.tar, &self.base);
        let listing = self.ok(list.arg("-tvzf").arg(&archive), SLOW)?.stdout;
        let entries = contents::verbose_entries(&listing);
        let missing = contents::missing(
            &contents::names(&entries),
            &format!("{stem}/"),
            ARCHIVE_REQUIRED,
        );
        if !missing.is_empty() {
            return Err(format!(
                "the release archive {name} lacks {}",
                missing.join(", ")
            ));
        }
        let extra = contents::unexpected(
            &contents::names(&entries),
            &format!("{stem}/"),
            ARCHIVE_REQUIRED,
        );
        if !extra.is_empty() {
            return Err(format!(
                "the release archive {name} holds {}, outside its allowlist (ARCHIVE_REQUIRED in tools/release-smoke/src/contents.rs); drop it from the archive, or add it to the list if it ships on purpose",
                extra.join(", ")
            ));
        }
        let binary = format!("{stem}/langspan");
        if let Some(mode) = contents::not_executable_by_all(&entries, &binary) {
            return Err(format!(
                "the release archive {name} holds {binary} with mode {mode}; install.sh and Homebrew install it as packed, so it must be executable (-rwxr-xr-x)"
            ));
        }
        let release = self.served.join(format!("v{}", self.version));
        fs::create_dir_all(&release)
            .map_err(|error| format!("create {}: {error}", release.display()))?;
        copy(&archive, &release.join(&name))?;
        self.tarball = match tarball {
            Some(given) => given.to_owned(),
            None => self.stage_and_pack(&sums_path, source)?,
        };
        Ok(format!(
            "langspan {} from {}; {name} holds every packaged file",
            self.version,
            dir.display()
        ))
    }

    fn stage_and_pack(&self, sums: &Path, source: &Path) -> Result<PathBuf, String> {
        let staged = self.base.join("pack/npm");
        let mut stage = self.command(&self.tools.node, &self.base);
        stage
            .arg(source.join("packaging/npm/stage.js"))
            .arg(sums)
            .arg(&staged);
        self.ok(&mut stage, QUICK)?;
        let out = self.base.join("pack/tarball");
        fs::create_dir_all(&out).map_err(|error| format!("create {}: {error}", out.display()))?;
        let mut pack = self.command(&self.tools.npm, &staged);
        pack.args(["pack", "--pack-destination"]).arg(&out);
        self.ok(&mut pack, SLOW)?;
        let packed: Vec<PathBuf> = fs::read_dir(&out)
            .map_err(|error| format!("list {}: {error}", out.display()))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tgz"))
            .collect();
        match &packed[..] {
            [one] => Ok(one.clone()),
            _ => Err(format!(
                "npm pack left {} tarballs in {}, not one",
                packed.len(),
                out.display()
            )),
        }
    }

    fn check_tarball(&self) -> Result<String, String> {
        let mut list = self.command(&self.tools.tar, &self.base);
        let listing = self.ok(list.arg("-tzf").arg(&self.tarball), QUICK)?.stdout;
        let missing = contents::missing(&listing, "", NPM_REQUIRED);
        if !missing.is_empty() {
            return Err(format!(
                "the npm tarball {} lacks {}",
                self.tarball.display(),
                missing.join(", ")
            ));
        }
        let extra = contents::unexpected(&listing, "", NPM_REQUIRED);
        if !extra.is_empty() {
            return Err(format!(
                "the npm tarball {} holds {}, outside its allowlist (NPM_REQUIRED in tools/release-smoke/src/contents.rs); drop it from packaging/npm (stage.js or package.json `files`), or add it to the list if it ships on purpose",
                self.tarball.display(),
                extra.join(", ")
            ));
        }
        Ok(format!("sha256 {}", sha256(&self.tarball)?))
    }

    fn install(&self) -> Result<String, String> {
        let prefix = self.home.join(".npm-global");
        let mut npm = self.command(&self.tools.npm, &self.home);
        npm.args([
            "install",
            "--global",
            "--ignore-scripts",
            "--offline",
            "--prefix",
        ])
        .arg(&prefix)
        .arg(&self.tarball);
        self.ok(&mut npm, SLOW)?;
        let root = prefix.join("lib/node_modules/langspan");
        let mut node = self.command(&self.tools.node, &self.home);
        node.arg("-e")
            .arg(LOCAL_INSTALL)
            .arg(&root)
            .arg(&self.served);
        let said = self.ok(&mut node, SLOW)?.stdout;
        let vendor = root.join("vendor/langspan");
        executable(&vendor)?;
        executable(&root.join("bin/langspan.js"))?;
        resolves_inside(&self.langspan(), &self.home)?;
        resolves_inside(&vendor, &self.home)?;
        Ok(proc::tail(&said, 1))
    }

    fn version(&self) -> Result<String, String> {
        let said = self
            .cli(&["--version"], QUICK)?
            .require_success()?
            .stdout
            .clone();
        let wanted = format!("langspan {}", self.version);
        if said.trim() != wanted {
            return Err(format!("--version said {:?}, not {wanted:?}", said.trim()));
        }
        Ok(wanted)
    }

    fn start_daemon(&mut self) -> Result<String, String> {
        let mut command = self.command(self.langspan(), &self.home);
        command.env("LANGSPAN_AUTOSTART", "off").arg("daemon");
        self.daemon = Some(Background::start(&mut command, READY, SLOW)?);
        let state = self.home.join(".local/state/langspan");
        if !state.join("state.sqlite3").is_file() {
            return Err(format!(
                "the coordinator is ready but its store is not at {}, the default state directory under the isolated HOME",
                state.display()
            ));
        }
        Ok(format!("state directory {}", state.display()))
    }

    fn doctor(&self) -> Result<String, String> {
        let ran = self.cli(&["doctor", "--json"], SLOW)?;
        let count = problems(&ran.stdout).ok_or_else(|| {
            format!(
                "doctor --json printed no problem count (exit {}):\n{}",
                ran.status,
                proc::tail(&ran.text(), 40)
            )
        })?;
        if count != 0 || !ran.status.success() {
            return Err(format!(
                "doctor found {count} problem(s) (exit {}):\n{}",
                ran.status,
                proc::tail(&ran.text(), 40)
            ));
        }
        let strays = outside(&ran.text(), &self.base);
        if !strays.is_empty() {
            return Err(format!(
                "doctor reported paths outside the isolated test directory {}: {}",
                self.base.display(),
                strays.join(", ")
            ));
        }
        Ok("0 problems; every path it reported is inside the isolated directory".into())
    }

    fn init(&self) -> Result<String, String> {
        let repo = self.base.join("repo");
        fs::create_dir_all(&repo).map_err(|error| format!("create {}: {error}", repo.display()))?;
        let hub = self.hub().to_string_lossy().into_owned();
        let work = self.work().to_string_lossy().into_owned();
        self.git(&repo, &["init", "-q", "--bare", "-b", "trunk", &hub])?;
        self.git(&repo, &["init", "-q", "-b", "trunk", &work])?;
        let work = self.work();
        self.git(&work, &["remote", "add", "origin", &hub])?;
        self.git(&work, &["config", "user.name", "Smoke"])?;
        self.git(&work, &["config", "user.email", "smoke@example.invalid"])?;
        fs::create_dir_all(work.join(".langspan"))
            .map_err(|error| format!("create .langspan: {error}"))?;
        write(&work.join(".langspan/land.json"), POLICY)?;
        write(&work.join("gate.sh"), GATE)?;
        write(&work.join("base.txt"), "base\n")?;
        self.git(&work, &["add", "."])?;
        self.git(&work, &["commit", "-q", "-m", "base"])?;
        self.git(&work, &["push", "-q", "-u", "origin", "trunk"])?;
        let work_text = work.to_string_lossy().into_owned();
        self.cli(
            &[
                "workspace",
                "add",
                "app",
                &work_text,
                "--request-id",
                "smoke-ws",
            ],
            QUICK,
        )?
        .require_success()?;
        Ok("a Git repository with .langspan/land.json, registered as workspace app".into())
    }

    fn remote_refs(&self) -> Result<String, String> {
        self.git(&self.hub(), &["for-each-ref"])
    }

    fn remote_is_still(&self, before: &str) -> Result<(), String> {
        let after = self.remote_refs()?;
        if after == before {
            return Ok(());
        }
        Err(format!(
            "refused, but the bare remote moved from\n{before}to\n{after}"
        ))
    }

    fn land_without_a_yes(&self) -> Result<String, String> {
        let work = self.work();
        write(&work.join("change.txt"), "landed by the smoke test\n")?;
        self.git(&work, &["add", "change.txt"])?;
        self.git(&work, &["commit", "-q", "-m", "smoke change"])?;
        let before = self.remote_refs()?;
        let ran = self.cli(&["land", "HEAD"], SLOW)?;
        if ran.status.code() != Some(1) || !ran.text().contains(NOT_AGREED) {
            return Err(format!(
                "land without the person's yes ended with {}, not with exit status 1 and {NOT_AGREED:?}:\n{}",
                ran.status,
                proc::tail(&ran.text(), 40)
            ));
        }
        self.remote_is_still(&before)?;
        Ok("refused with exit status 1; the bare remote has not moved".into())
    }

    fn types_yes(&self, cwd: &Path, args: &[&str]) -> Result<Ran, String> {
        let langspan = self.langspan();
        let mut command = self.command(&self.tools.script, cwd);
        command.args(proc::on_a_terminal(&langspan.to_string_lossy(), args));
        let ran = proc::answered(&mut command, "y\n", SLOW)?;
        self.leak_check(&ran.shown, &ran.text())?;
        Ok(ran)
    }

    fn agree(&self, above: &[Parent]) -> Result<String, String> {
        let nobody_can = nobody_can_agree(cfg!(target_os = "macos"), above);
        self.types_yes(&self.home, &["setup", "--hosts", "claude-code"])?
            .require_success()?;
        let before = self.remote_refs()?;
        let ran = self.types_yes(&self.work(), &["line", "on"])?;
        let said = proc::tail(&ran.text(), 40);
        let refused = !ran.status.success() && ran.text().contains(NOT_THE_PERSON);
        if refused && !nobody_can {
            return Err(format!(
                "the program takes the yes only from a person: run this in CI or in a terminal of your own\n{said}\nWhat started this check:\n{}",
                proc::shown(above)
            ));
        }
        if nobody_can {
            if !refused {
                return Err(format!(
                    "{NOBODY_CAN_AGREE}, but the program did not refuse the yes:\n{said}"
                ));
            }
            self.remote_is_still(&before)?;
            return Ok(format!(
                "refused, as it must be: {NOBODY_CAN_AGREE}; the bare remote has not moved"
            ));
        }
        ran.require_success()?;
        if !ran.text().contains(AGREED) {
            return Err(format!("line on took no yes:\n{said}"));
        }
        Ok("`langspan setup` and `langspan line on`, each answered in a terminal".into())
    }

    fn land(&self) -> Result<String, String> {
        let commit = self
            .git(&self.work(), &["rev-parse", "HEAD"])?
            .trim()
            .to_owned();
        let ran = self.cli(&["land", &commit], SLOW)?;
        ran.require_success()?;
        if !ran.text().contains("is on trunk") {
            return Err(format!("land exited 0 without a landing:\n{}", ran.text()));
        }
        let hub = self.hub();
        let landed = self.git(&hub, &["show", "trunk:change.txt"])?;
        if landed != "landed by the smoke test\n" {
            return Err(format!(
                "the bare remote's trunk holds {landed:?} in change.txt"
            ));
        }
        Ok(format!(
            "{commit} landed on the local bare remote after the gate passed"
        ))
    }

    fn replay(&self) -> Result<String, String> {
        let ran = self.cli(&["replay"], SLOW)?;
        ran.require_success()?;
        if ran.stdout.trim().is_empty() {
            return Err("replay printed nothing".into());
        }
        let strays = outside(&ran.text(), &self.base);
        if !strays.is_empty() {
            return Err(format!(
                "replay printed paths outside the isolated test directory: {}",
                strays.join(", ")
            ));
        }
        Ok(format!("{} line(s)", ran.stdout.lines().count()))
    }

    fn elapsed(&self, arg: &str) -> Result<Duration, String> {
        let installed = self
            .home
            .join(".npm-global/lib/node_modules/langspan/vendor/langspan");
        let mut command = self.command(installed, &self.home);
        Ok(self.ok(command.arg(arg), QUICK)?.elapsed)
    }

    fn two_sessions(&self) -> Result<String, String> {
        let seen = two_sessions::run(&self.base.join("two"), |work| {
            self.command(self.langspan(), work)
        })?;
        for said in [&seen.first, &seen.second, &seen.afterwards] {
            self.leak_check("a hook", said)?;
        }
        two_sessions::verdict(&seen)
    }

    fn stop_daemon(&mut self) -> Result<String, String> {
        let Some(daemon) = self.daemon.as_mut() else {
            return Ok("not started".into());
        };
        let stopped = daemon.stop(QUICK);
        let said = daemon.everything();
        stopped?;
        self.leak_check("the coordinator's stderr", &said)?;
        Ok("stopped".into())
    }

    fn skip(&mut self, name: &str, why: &str) {
        self.steps.push(Step {
            suite: SUITE.into(),
            step: name.into(),
            status: Status::Skip,
            millis: 0,
            detail: why.into(),
        });
    }

    fn install_and_upgrade(&mut self, options: &Options) -> Result<(), String> {
        match &options.candidate {
            Candidate::Binary(binary) => {
                let binary = binary.clone();
                self.step("stage", |smoke| {
                    smoke.stage_binary(&binary, &options.source)
                })?
            }
            Candidate::Release { dir, tarball } => {
                let (dir, tarball) = (dir.clone(), tarball.clone());
                self.step("stage", |smoke| {
                    smoke.stage_release(&dir, tarball.as_deref(), &options.source)
                })?
            }
        }
        self.step("tarball-contents", |smoke| smoke.check_tarball())?;
        self.step("npm-install", |smoke| smoke.install())?;
        self.step("version", |smoke| smoke.version())?;
        let Some(from) = &options.upgrade_from else {
            return Ok(());
        };
        let mut older = Smoke::new(self.base.join("older"))?;
        self.step("upgrade-from", |_| {
            older.find_published(from, &options.source)
        })?;
        if let Some(why) = upgrade::kept_out(&older.version) {
            self.skip("upgrade", &why);
            return Ok(());
        }
        self.step("upgrade", |smoke| {
            older
                .upgrade(from, smoke)
                .inspect_err(|_| older.end_coordinators())
        })
    }

    fn flow(&mut self, options: &Options) -> Result<(), String> {
        self.install_and_upgrade(options)?;
        self.step("daemon", Smoke::start_daemon)?;
        self.step("doctor", |smoke| smoke.doctor())?;
        self.step("init", |smoke| smoke.init())?;
        self.step("land-refused", |smoke| smoke.land_without_a_yes())?;
        let above = proc::above_this();
        self.step("agree", |smoke| smoke.agree(&above))?;
        if nobody_can_agree(cfg!(target_os = "macos"), &above) {
            self.skip("land", NOBODY_CAN_AGREE);
        } else {
            self.step("land", |smoke| smoke.land())?;
        }
        self.step("replay", |smoke| smoke.replay())?;
        self.step("two-sessions", |smoke| smoke.two_sessions())?;
        self.step("startup-time", |smoke| {
            timed(Timing::Startup, options.fixed_time, |arg| {
                smoke.elapsed(arg)
            })
        })?;
        self.step("replay-time", |smoke| {
            timed(Timing::Replay, options.fixed_time, |arg| smoke.elapsed(arg))
        })?;
        Ok(())
    }
}

impl Smoke {
    fn new(base: PathBuf) -> Result<Self, String> {
        let home = base.join("home");
        private_dir(&home)?;
        private_dir(&base.join("tmp"))?;
        let tools = tools()?;
        let mut dirs = vec![home.join(".npm-global/bin")];
        for tool in [&tools.node, &tools.npm, &tools.git, &tools.tar] {
            if let Some(dir) = tool.parent() {
                dirs.push(dir.to_owned());
            }
        }
        dirs.extend([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        dirs.dedup();
        let path = std::env::join_paths(&dirs).map_err(|error| error.to_string())?;
        Ok(Smoke {
            served: base.join("pack/served"),
            base,
            home,
            path,
            dirs,
            real_home: std::env::var("HOME").ok().filter(|home| home.len() > 1),
            tools,
            steps: Vec::new(),
            version: String::new(),
            tarball: PathBuf::new(),
            daemon: None,
        })
    }
}

pub fn run(options: &Options) -> Outcome {
    outcome_of(options, Smoke::flow)
}

pub fn run_until_upgraded(options: &Options) -> Outcome {
    outcome_of(options, Smoke::install_and_upgrade)
}

fn outcome_of(
    options: &Options,
    flow: impl FnOnce(&mut Smoke, &Options) -> Result<(), String>,
) -> Outcome {
    let started = Instant::now();
    let mut outcome = Outcome {
        steps: Vec::new(),
        base: PathBuf::new(),
        error: None,
    };
    let prepared = scratch_base().and_then(|base| {
        outcome.base = base.clone();
        Smoke::new(base)
    });
    let mut smoke = match prepared {
        Ok(smoke) => smoke,
        Err(error) => {
            outcome.steps.push(total(Status::Fail, started, &error));
            outcome.error = Some(error);
            return outcome;
        }
    };
    let result = flow(&mut smoke, options);
    let stopped = smoke.step("daemon-stop", Smoke::stop_daemon);
    let result = result.and(stopped);
    outcome.steps = std::mem::take(&mut smoke.steps);
    let (status, detail) = match &result {
        Ok(()) => (Status::Pass, format!("langspan {}", smoke.version)),
        Err(error) => (Status::Fail, error.clone()),
    };
    outcome.steps.push(total(status, started, &detail));
    outcome.error = result.err();
    if !options.keep && outcome.error.is_none() {
        let _ = fs::remove_dir_all(&outcome.base);
    }
    outcome
}

fn total(status: Status, started: Instant, detail: &str) -> Step {
    Step {
        suite: SUITE.into(),
        step: TOTAL.into(),
        status,
        millis: started.elapsed().as_millis(),
        detail: detail.into(),
    }
}

#[test]
fn replay_counts_only_the_median_extra_time() {
    let measure = |pairs: [(u64, u64); 9], fixed| {
        let mut commands = std::iter::once((1, 100))
            .chain(pairs)
            .flat_map(|(start, replay)| [("--version", start), ("replay", replay)]);
        let result = timed(Timing::Replay, fixed, |arg| {
            let (expected, millis) = commands.next().unwrap();
            assert_eq!(arg, expected);
            Ok(Duration::from_millis(millis))
        });
        assert_eq!(commands.next(), None);
        result
    };
    let fast = measure([(14, 16); 9], None);
    let expected = "replay needs 2 ms beyond the start (median of 9), limit 10 ms";
    assert_eq!(fast.unwrap(), expected);
    let mut pairs = [(14, 16); 9];
    pairs[4] = (14, 100);
    assert_eq!(measure(pairs, None).unwrap(), expected);
    pairs[..4].fill((6, 16));
    pairs[4] = (6, 8);
    assert_eq!(measure(pairs, None).unwrap(), expected);
    let slow = measure([(14, 26); 9], None).unwrap_err();
    assert!(slow.contains("replay needs 12 ms beyond the start (median of 9), limit 10 ms"));
    assert!(
        measure([(14, 12); 9], None)
            .unwrap()
            .starts_with("replay needs 0 ms ")
    );
    assert!(measure(pairs, Some(Duration::from_millis(11))).is_err());
}
