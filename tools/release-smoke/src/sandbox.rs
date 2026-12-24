use crate::packaged::{
    GATE, Outcome, POLICY, QUICK, READY, SLOW, find_tool, host_home_leak, outside, private_dir,
    problems, scratch_base, write,
};
use crate::proc::{self, Background, Ran};
use crate::report::{Status, Step, TOTAL};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

pub const NOTE: &str = "golden note: keep the base file";
pub const DECISION: &str = "golden decision: land through the gate";
pub const MESSAGE: &str = "golden message to everyone";
pub const INTENT: &str = "golden intent";
// Not MESSAGE: it goes to every other session at work, and `golden` is the
// only one, so nobody is owed it. What reaches a later session is the note.
pub const REPLAYED: &[&str] = &[NOTE, INTENT];

pub struct Sandbox {
    pub base: PathBuf,
    pub home: PathBuf,
    path: OsString,
    dirs: Vec<PathBuf>,
    real_home: Option<String>,
    git: PathBuf,
    suite: &'static str,
    started: Instant,
    pub steps: Vec<Step>,
    daemon: Option<Background>,
}

impl Sandbox {
    pub fn new(suite: &'static str, tools: &[&str]) -> Result<Self, String> {
        let base = scratch_base()?;
        let home = base.join("user");
        private_dir(&home)?;
        private_dir(&base.join("tmp"))?;
        let git = find_tool("git")?;
        let mut dirs = vec![home.join(".npm-global/bin")];
        for name in tools.iter().chain(["git"].iter()) {
            if let Some(dir) = find_tool(name)?.parent() {
                dirs.push(dir.to_owned());
            }
        }
        dirs.extend([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        dirs.dedup();
        Ok(Sandbox {
            path: std::env::join_paths(&dirs).map_err(|error| error.to_string())?,
            dirs,
            real_home: std::env::var("HOME").ok().filter(|home| home.len() > 1),
            base,
            home,
            git,
            suite,
            started: Instant::now(),
            steps: Vec::new(),
            daemon: None,
        })
    }

    pub fn state(&self) -> PathBuf {
        self.home.join(".local/state/langspan")
    }

    pub fn work(&self) -> PathBuf {
        self.home.join("work")
    }

    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(cwd)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", &self.path)
            .env("TMPDIR", self.base.join("tmp"))
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LANGSPAN_AUTOSTART", "off")
            .env("npm_config_update_notifier", "false")
            .env("npm_config_fund", "false")
            .env("npm_config_audit", "false");
        command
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

    pub fn run(&self, command: &mut Command, limit: std::time::Duration) -> Result<Ran, String> {
        let ran = proc::run(command, limit)?;
        self.leak_check(&ran.shown, &ran.text())?;
        Ok(ran)
    }

    pub fn ok(&self, command: &mut Command, limit: std::time::Duration) -> Result<Ran, String> {
        let ran = self.run(command, limit)?;
        ran.require_success()?;
        Ok(ran)
    }

    pub fn git(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let mut command = self.command(&self.git, cwd);
        command
            .args(args)
            .env("GIT_AUTHOR_NAME", "Smoke")
            .env("GIT_AUTHOR_EMAIL", "smoke@example.invalid")
            .env("GIT_COMMITTER_NAME", "Smoke")
            .env("GIT_COMMITTER_EMAIL", "smoke@example.invalid");
        Ok(self.ok(&mut command, QUICK)?.stdout)
    }

    pub fn cli(&self, langspan: &Path, args: &[&str]) -> Result<Ran, String> {
        let work = self.work();
        let cwd = if work.is_dir() {
            work
        } else {
            self.home.clone()
        };
        let mut command = self.command(langspan, &cwd);
        command.args(args);
        self.run(&mut command, SLOW)
    }

    pub fn step(
        &mut self,
        name: &str,
        work: impl FnOnce(&mut Self) -> Result<String, String>,
    ) -> Result<(), String> {
        let started = Instant::now();
        let result = work(self);
        let (status, detail) = match &result {
            Ok(detail) => (Status::Pass, detail.clone()),
            Err(error) => (Status::Fail, error.clone()),
        };
        self.record(name, status, started, &detail);
        result.map(drop).map_err(|error| format!("{name}: {error}"))
    }

    pub fn record(&mut self, name: &str, status: Status, started: Instant, detail: &str) {
        self.steps.push(Step {
            suite: self.suite.into(),
            step: name.into(),
            status,
            millis: started.elapsed().as_millis(),
            detail: detail.into(),
        });
    }

    pub fn start_daemon(&mut self, langspan: &Path) -> Result<String, String> {
        let mut command = self.command(langspan, &self.home);
        command.arg("daemon");
        self.daemon = Some(Background::start(&mut command, READY, SLOW)?);
        Ok(format!(
            "ready with state directory {}",
            self.state().display()
        ))
    }

    pub fn stop_daemon(&mut self) -> Result<String, String> {
        let Some(mut daemon) = self.daemon.take() else {
            return Ok("not started".into());
        };
        let stopped = daemon.stop(QUICK);
        let said = daemon.everything();
        stopped?;
        self.leak_check("the coordinator's stderr", &said)?;
        Ok("stopped".into())
    }

    pub fn doctor(&self, langspan: &Path) -> Result<String, String> {
        let ran = self.cli(langspan, &["doctor", "--json"])?;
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
        Ok("0 problems".into())
    }

    pub fn replay(&self, langspan: &Path, expected: &[&str]) -> Result<String, String> {
        let ran = self.cli(langspan, &["replay"])?;
        ran.require_success()?;
        let lacking: Vec<&str> = expected
            .iter()
            .copied()
            .filter(|text| !ran.stdout.contains(text))
            .collect();
        if !lacking.is_empty() {
            return Err(format!(
                "replay of the restored store lacks {}; the store was not read in full:\n{}",
                lacking
                    .iter()
                    .map(|text| format!("{text:?}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                proc::tail(&ran.text(), 40)
            ));
        }
        Ok(format!("{} line(s)", ran.stdout.lines().count()))
    }

    pub fn seed(&mut self, langspan: &Path) -> Result<String, String> {
        let hub = self.base.join("hub.git").to_string_lossy().into_owned();
        let work = self.work();
        let work_text = work.to_string_lossy().into_owned();
        self.git(&self.base, &["init", "-q", "--bare", "-b", "trunk", &hub])?;
        self.git(&self.base, &["init", "-q", "-b", "trunk", &work_text])?;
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
        let calls: [&[&str]; 6] = [
            &[
                "workspace",
                "add",
                "app",
                &work_text,
                "--request-id",
                "golden-ws",
            ],
            &[
                "session",
                "start",
                "golden",
                "app",
                "--request-id",
                "golden-session",
            ],
            &[
                "intent",
                "set",
                "golden",
                "base.txt",
                "--summary",
                INTENT,
                "--request-id",
                "golden-intent",
            ],
            &[
                "remember",
                "app",
                NOTE,
                "base.txt",
                "--session",
                "golden",
                "--request-id",
                "golden-note",
            ],
            &[
                "decide",
                "app",
                DECISION,
                "gate.sh",
                "--keep",
                "test -f base.txt",
                "--session",
                "golden",
                "--request-id",
                "golden-decide",
            ],
            &[
                "message",
                "app",
                MESSAGE,
                "--from",
                "golden",
                "--request-id",
                "golden-message",
            ],
        ];
        for args in calls {
            self.cli(langspan, args)?.require_success()?;
        }
        write(&work.join("change.txt"), "landed\n")?;
        self.git(&work, &["add", "change.txt"])?;
        self.git(&work, &["commit", "-q", "-m", "golden change"])?;
        let commit = self.git(&work, &["rev-parse", "HEAD"])?.trim().to_owned();
        let landed = self.cli(langspan, &["land", &commit, "--session", "golden"])?;
        landed.require_success()?;
        if !landed.text().contains("LANDED") {
            return Err(format!("land exited 0 without LANDED:\n{}", landed.text()));
        }
        Ok(
            "workspace app with a session, an intent, a note, a decision, a message and a landing"
                .into(),
        )
    }

    pub fn finish(mut self, result: Result<(), String>, keep: bool) -> Outcome {
        let result = if self.daemon.is_some() {
            let stopped = self.step("daemon-stop", Sandbox::stop_daemon);
            result.and(stopped)
        } else {
            result
        };
        let (status, detail) = match &result {
            Ok(()) => (Status::Pass, String::new()),
            Err(error) => (Status::Fail, error.clone()),
        };
        let started = self.started;
        self.record(TOTAL, status, started, &detail);
        if !keep && result.is_ok() {
            let _ = fs::remove_dir_all(&self.base);
        }
        Outcome {
            steps: std::mem::take(&mut self.steps),
            base: self.base.clone(),
            error: result.err(),
        }
    }
}
