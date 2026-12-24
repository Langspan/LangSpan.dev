#![cfg(unix)]

use crate::support;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const SPLIT: &str = "leave the state directory out";

struct Home {
    base: PathBuf,
}

impl Home {
    fn new() -> Self {
        let base = fs::canonicalize(support::scratch_dir("ls-d1410")).unwrap();
        fs::create_dir_all(base.join("home/.claude")).unwrap();
        fs::write(base.join("home/.claude.json"), "{}\n").unwrap();
        fs::write(base.join("home/.claude/.claude.json"), "{}\n").unwrap();
        fs::create_dir_all(base.join("xdg")).unwrap();
        Self { base }
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn xdg(&self) -> PathBuf {
        self.base.join("xdg")
    }
    fn run_in_own_home_without_xdg_or_state_dir_plus(
        &self,
        args: &[&str],
        env: &[(&str, &Path)],
    ) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home())
            .env("LANGSPAN_AUTOSTART", "off")
            .env_remove("XDG_CONFIG_HOME")
            .args(args)
            .stdin(Stdio::null());
        for (name, value) in env {
            command.env(name, value);
        }
        command.output().unwrap()
    }
    fn install_user_entries_as_setup_does(&self, env: &[(&str, &Path)]) {
        let output = self.run_in_own_home_without_xdg_or_state_dir_plus(
            &["install", "--hosts", "claude-code", "--apply"],
            env,
        );
        assert!(output.status.success(), "{output:?}");
    }
    fn doctor(&self, env: &[(&str, &Path)]) -> String {
        let output = self.run_in_own_home_without_xdg_or_state_dir_plus(&["doctor"], env);
        String::from_utf8(output.stdout).unwrap()
    }
    fn settings(&self) -> String {
        fs::read_to_string(self.home().join(".claude/settings.json")).unwrap()
    }
}

#[test]
fn doctor_reports_unpinned_entries_that_xdg_state_home_sends_elsewhere() {
    let home = Home::new();
    home.install_user_entries_as_setup_does(&[]);
    assert!(
        !home.settings().contains("--state-dir"),
        "{}",
        home.settings()
    );

    let xdg = home.xdg();
    let doctor = home.doctor(&[("XDG_STATE_HOME", &xdg)]);
    let line = doctor
        .lines()
        .find(|line| line.contains(SPLIT))
        .unwrap_or_else(|| panic!("no report of the split:\n{doctor}"));
    assert!(line.contains("claude-code"), "{line}");
    assert!(
        line.contains(&xdg.join("langspan").display().to_string()),
        "{line}"
    );
    assert!(
        line.contains(
            &home
                .home()
                .join(".local/state/langspan")
                .display()
                .to_string()
        ),
        "{line}"
    );
    let coordinator = home.home().join(".local/state/langspan");
    let command = format!(
        "`XDG_STATE_HOME={} langspan setup --state-dir {}`",
        langspan::install::quote(&xdg.to_string_lossy()),
        langspan::install::quote(&coordinator.to_string_lossy())
    );
    assert!(line.contains(&command), "{line}");
    assert!(
        line.contains(&format!(
            "pins every entry to {}; the coordinator stays where it is",
            coordinator.display()
        )),
        "{line}"
    );

    assert!(!home.doctor(&[]).contains(SPLIT), "XDG_STATE_HOME unset");
    let default = home.base.join("home/.local/state");
    assert!(
        !home.doctor(&[("XDG_STATE_HOME", &default)]).contains(SPLIT),
        "XDG_STATE_HOME names the default"
    );
    let private = home.base.join("private");
    assert!(
        !home
            .doctor(&[("XDG_STATE_HOME", &xdg), ("LANGSPAN_STATE_DIR", &private)])
            .contains(SPLIT),
        "LANGSPAN_STATE_DIR chooses the directory, as #1348 intends"
    );
}

#[test]
fn the_advised_state_dir_pins_every_entry_to_the_coordinator() {
    let home = Home::new();
    home.install_user_entries_as_setup_does(&[]);
    let xdg = home.xdg();
    let coordinator = home.home().join(".local/state/langspan");
    let output = home.run_in_own_home_without_xdg_or_state_dir_plus(
        &[
            "install",
            "--hosts",
            "claude-code",
            "--apply",
            "--state-dir",
            coordinator.to_str().unwrap(),
        ],
        &[("XDG_STATE_HOME", &xdg)],
    );
    assert!(output.status.success(), "{output:?}");
    let settings = home.settings();
    assert!(
        settings.contains(&format!("--state-dir {}", coordinator.display()))
            || settings.contains(&format!(
                "--state-dir {}",
                langspan::install::quote(&coordinator.to_string_lossy())
            )),
        "{settings}"
    );
    assert!(
        !home.doctor(&[("XDG_STATE_HOME", &xdg)]).contains(SPLIT),
        "pinned to the coordinator"
    );
}

const SERVICE_MARKER: &str =
    "Written by `langspan setup`; `langspan uninstall --apply` removes it.";

#[cfg(target_os = "macos")]
fn write_login_service(home: &Path, state_dir: &Path) {
    let dir = home.join("Library/LaunchAgents");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("dev.langspan.coordinator.plist"),
        format!(
            "<!-- {SERVICE_MARKER} -->\n<array>\n<string>--state-dir</string>\n<string>{}</string>\n</array>\n",
            state_dir.display()
        ),
    )
    .unwrap();
}

#[cfg(target_os = "linux")]
fn write_login_service(home: &Path, state_dir: &Path) {
    let dir = home.join(".config/systemd/user");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("langspan.service"),
        format!(
            "# {SERVICE_MARKER}\n[Service]\nExecStart=\"/bin/langspan\" daemon --state-dir \"{}\"\n",
            state_dir.display()
        ),
    )
    .unwrap();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_login_service_for_the_xdg_directory_is_no_split() {
    let home = Home::new();
    home.install_user_entries_as_setup_does(&[]);
    let xdg = home.xdg();
    assert!(home.doctor(&[("XDG_STATE_HOME", &xdg)]).contains(SPLIT));
    write_login_service(&home.home(), &xdg.join("langspan"));
    let doctor = home.doctor(&[("XDG_STATE_HOME", &xdg)]);
    assert!(!doctor.contains(SPLIT), "{doctor}");
}

#[test]
fn entries_setup_wrote_from_that_environment_are_pinned_and_not_reported() {
    let home = Home::new();
    let xdg = home.xdg();
    home.install_user_entries_as_setup_does(&[("XDG_STATE_HOME", &xdg)]);
    assert!(
        home.settings().contains("--state-dir"),
        "{}",
        home.settings()
    );
    assert!(
        !home.doctor(&[("XDG_STATE_HOME", &xdg)]).contains(SPLIT),
        "pinned entries"
    );
}
