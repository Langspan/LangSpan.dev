use crate::packaged::{
    QUICK, READY, SLOW, find_tool, host_home_leak, private_dir, scratch_base, write,
};
use crate::proc::{self, Background, Ran};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Sandbox {
    pub base: PathBuf,
    pub home: PathBuf,
    path: OsString,
    dirs: Vec<PathBuf>,
    real_home: Option<String>,
    git: PathBuf,
    daemon: Option<Background>,
}

impl Sandbox {
    pub fn new() -> Result<Self, String> {
        let base = scratch_base()?;
        let home = base.join("user");
        private_dir(&home)?;
        private_dir(&base.join("tmp"))?;
        let git = find_tool("git")?;
        let mut dirs = vec![home.join(".npm-global/bin")];
        dirs.extend(git.parent().map(Path::to_owned));
        dirs.extend([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        dirs.dedup();
        Ok(Sandbox {
            path: std::env::join_paths(&dirs).map_err(|error| error.to_string())?,
            dirs,
            real_home: std::env::var("HOME").ok().filter(|home| home.len() > 1),
            base,
            home,
            git,
            daemon: None,
        })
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

    fn start_daemon(&mut self, langspan: &Path) -> Result<(), String> {
        let mut command = self.command(langspan, &self.home);
        command.arg("daemon");
        self.daemon = Some(Background::start(&mut command, READY, SLOW)?);
        Ok(())
    }

    fn stop_daemon(&mut self) -> Result<(), String> {
        let Some(mut daemon) = self.daemon.take() else {
            return Ok(());
        };
        let stopped = daemon.stop(QUICK);
        let said = daemon.everything();
        stopped?;
        self.leak_check("the coordinator's stderr", &said)?;
        Ok(())
    }

    /// A store with a workspace, a session, an intent, a note and a message,
    /// written by `langspan` itself.
    pub fn seed(&mut self, langspan: &Path) -> Result<(), String> {
        let work = self.work();
        let root = work.to_string_lossy().into_owned();
        self.git(&self.base, &["init", "-q", "-b", "trunk", &root])?;
        write(&work.join("base.txt"), "base\n")?;
        self.git(&work, &["add", "."])?;
        self.git(&work, &["commit", "-q", "-m", "base"])?;
        self.start_daemon(langspan)?;
        let calls: [&[&str]; 5] = [
            &["workspace", "add", "app", &root],
            &["session", "start", "smoke", "app"],
            &["intent", "set", "smoke", "base.txt", "--summary", "edit it"],
            &[
                "remember",
                "app",
                "keep it",
                "base.txt",
                "--session",
                "smoke",
            ],
            &["message", "app", "hello", "--from", "smoke"],
        ];
        for args in calls {
            self.cli(langspan, args)?.require_success()?;
        }
        self.stop_daemon()
    }
}
