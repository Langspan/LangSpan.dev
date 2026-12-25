use super::{Published, QUICK, SLOW, Smoke, private_dir, write};
use crate::proc::{self, Ran};
use crate::two_sessions::running;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const REGISTERS_NO_LOGIN_SERVICE_FROM: [u64; 3] = [0, 71, 0];
const THE_HOST_WAITS: Duration = Duration::from_secs(5);
const AN_OLDER_ONE_IS_REPLACED_WITHIN: Duration = Duration::from_secs(60);
const ALICE: &str = "11111111-1111-4111-8111-111111111111";
const BOB: &str = "22222222-2222-4222-8222-222222222222";
const FILE: &str = "src/session.rs";
const MESSAGE: &str = "keep the second line";
const PERSONS_OWN: &str = "{\n  \"model\": \"opus\"\n}\n";
const SETTINGS: &str = ".claude/settings.json";

pub fn kept_out(version: &str) -> Option<String> {
    let numbers: Result<Vec<u64>, _> = version.split('.').map(str::parse).collect();
    let is_let_in = numbers.is_ok_and(|numbers| {
        numbers.len() == 3 && numbers[..] >= REGISTERS_NO_LOGIN_SERVICE_FROM[..]
    });
    (!is_let_in).then(|| {
        format!(
            "skipped, because the published version {version:?} is not known to be 0.71.0 or later; an earlier one registers a login service for the real user"
        )
    })
}

pub fn store_format(store: &Path) -> Result<u32, String> {
    let number = |bytes: &[u8], at: usize| {
        let four = bytes.get(at..at + 4)?;
        Some(u32::from_be_bytes(four.try_into().ok()?))
    };
    let main = fs::read(store).map_err(|error| format!("read {}: {error}", store.display()))?;
    let log = fs::read(format!("{}-wal", store.display())).unwrap_or_default();
    let page = number(&log, 8).map_or(0, |size| size as usize);
    let salt = log.get(16..24);
    let newest_first_page = log
        .get(32..)
        .unwrap_or_default()
        .chunks_exact(24 + page)
        .take_while(|frame| frame.get(8..16) == salt)
        .filter(|frame| number(frame, 0) == Some(1))
        .last()
        .and_then(|frame| number(frame, 24 + 60));
    newest_first_page
        .or_else(|| number(&main, 60))
        .ok_or_else(|| format!("{} holds no store", store.display()))
}

fn written(dir: &Path, found: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|error| format!("list {}: {error}", dir.display()))?;
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        if path.ends_with(".npm") || path.ends_with(".npm-global") {
            continue;
        }
        if path.is_dir() && !path.is_symlink() {
            written(&path, found)?;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !name.contains("langspan") {
                continue;
            }
        }
        found.insert(path);
    }
    Ok(())
}

impl Smoke {
    pub(super) fn find_published(
        &mut self,
        from: &Published,
        source: &Path,
    ) -> Result<String, String> {
        match from {
            Published::Program(program) => self.stage_binary(program, source),
            Published::Latest => {
                let mut npm = self.command(&self.tools.npm, &self.home);
                npm.args(["view", "langspan", "dist-tags.latest"]);
                self.version = self.ok(&mut npm, SLOW)?.stdout.trim().to_owned();
                Ok(format!("npm's latest is {}", self.version))
            }
        }
    }

    fn install_published(&self, from: &Published) -> Result<(), String> {
        if let Published::Program(_) = from {
            return self.install().map(drop);
        }
        let mut npm = self.command(&self.tools.npm, &self.home);
        npm.args(["install", "--global", "--prefix"])
            .arg(self.home.join(".npm-global"))
            .arg(format!("langspan@{}", self.version));
        self.ok(&mut npm, SLOW).map(drop)
    }

    fn state(&self) -> PathBuf {
        self.home.join(".local/state/langspan")
    }

    fn all_written(&self) -> Result<BTreeSet<PathBuf>, String> {
        let mut found = BTreeSet::new();
        written(&self.home, &mut found)?;
        written(&self.work(), &mut found)?;
        Ok(found)
    }

    fn hook(&self, session: &str, phase: &str, more: &str) -> Result<Ran, String> {
        let path = self.home.join(SETTINGS);
        let settings =
            fs::read_to_string(&path).map_err(|error| format!("read {SETTINGS}: {error}"))?;
        let line = settings
            .lines()
            .filter_map(|line| line.trim().strip_prefix(r#""command": ""#))
            .find(|line| line.contains(" hook claude-code"))
            .ok_or_else(|| format!("{SETTINGS} holds no hook:\n{settings}"))?;
        let event = self.base.join("event.json");
        write(
            &event,
            &format!(
                r#"{{"session_id":"{session}","transcript_path":"/dev/null","cwd":"{}","permission_mode":"default","hook_event_name":"{phase}",{more}}}"#,
                self.work().display()
            ),
        )?;
        let event = fs::File::open(&event).map_err(|error| error.to_string())?;
        let mut shell = self.command("/bin/sh", &self.work());
        shell.arg("-c").arg(line.trim_end_matches([',', '"']));
        let ran = proc::run_with(&mut shell, event.into(), QUICK)?;
        self.leak_check(&ran.shown, &ran.text())?;
        ran.require_success()?;
        Ok(ran)
    }

    fn tool(&self, phase: &str, tool: &str, id: &str, input: &str) -> Result<Ran, String> {
        let file = self.work().join(FILE);
        let more = format!(
            r#""tool_name":"{tool}","tool_input":{{"file_path":"{}"{input}}},"tool_use_id":"{id}""#,
            file.display()
        );
        self.hook(ALICE, phase, &more)
    }

    fn edit(&self, id: &str, old: &str, new: &str) -> Result<(), String> {
        let input = format!(r#","old_string":"{old}","new_string":"{new}","replace_all":false"#);
        let before = self.tool("PreToolUse", "Edit", id, &input)?;
        if !before.text().contains(r#""coverage":"admitted""#) {
            return Err(format!("the edit was not admitted:\n{}", before.text()));
        }
        write(&self.work().join(FILE), &format!("{new}\n"))?;
        self.tool("PostToolUse", "Edit", id, &input).map(drop)
    }

    fn said(&self, args: &[&str], wanted: &[&str]) -> Result<Ran, String> {
        let ran = self.cli(args, SLOW)?;
        let text = ran.text();
        match wanted.iter().find(|wanted| !text.contains(**wanted)) {
            None => Ok(ran),
            Some(missing) => Err(format!("{} does not say {missing:?}:\n{text}", ran.shown)),
        }
    }

    fn work_with(&self) -> Result<(), String> {
        fs::create_dir_all(self.work().join("src")).map_err(|error| error.to_string())?;
        self.git(&self.work(), &["init", "-q", "-b", "trunk"])?;
        write(&self.work().join(FILE), "one\n")?;
        self.git(&self.work(), &["add", "."])?;
        self.git(&self.work(), &["commit", "-q", "-m", "base"])?;
        private_dir(&self.home.join(".claude"))?;
        write(&self.home.join(SETTINGS), PERSONS_OWN)
    }

    fn a_session_works(&self) -> Result<(), String> {
        for session in [ALICE, BOB] {
            self.hook(session, "SessionStart", r#""source":"startup""#)?;
            self.hook(session, "UserPromptSubmit", r#""prompt":"go on""#)?;
        }
        self.tool("PostToolUse", "Read", "r1", "")?;
        self.edit("e1", "one", "two")?;
        let listed = self.cli(&["workspace", "list"], QUICK)?;
        let workspace = listed.stdout.split(' ').next().unwrap_or_default();
        let from = format!("claude-code.{ALICE}");
        self.said(
            &["message", workspace, MESSAGE, "--from", &from],
            &["Sent as"],
        )
        .map(drop)
    }

    fn coordinators(&self) -> Result<Vec<String>, String> {
        let mut found = running(&self.state())?;
        found.retain(|line| line.contains("langspan daemon "));
        Ok(found)
    }

    pub(super) fn end_coordinators(&self) {
        for line in self.coordinators().unwrap_or_default() {
            let pid = line.split_whitespace().next().unwrap_or_default();
            let _ = proc::run(std::process::Command::new("kill").arg(pid), QUICK);
        }
    }

    fn one_coordinator(&self, old: &[String], old_answers: bool) -> Result<bool, String> {
        let until = Instant::now() + AN_OLDER_ONE_IS_REPLACED_WITHIN;
        loop {
            let now = self.coordinators()?;
            let is_old = now == old;
            if now.len() == 1 && (!is_old || old_answers) {
                return Ok(is_old);
            }
            if Instant::now() > until {
                return Err(format!(
                    "{AN_OLDER_ONE_IS_REPLACED_WITHIN:?} after the first hook of the new version, one coordinator that answers it should run, not {now:?} (the older one was {old:?})"
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn lost_before_a_hook_registers_it_again(&self) -> Vec<String> {
        let (alice, bob) = (format!("claude-code.{ALICE}"), format!("claude-code.{BOB}"));
        let mine = format!("{FILE}  mine");
        [
            self.said(&["status"], &[&alice, &bob]),
            self.said(&["status", "--mine", "--session", &alice], &[&mine]),
        ]
        .into_iter()
        .filter_map(Result::err)
        .collect()
    }

    fn uninstall(&self, before: &BTreeSet<PathBuf>) -> Result<(), String> {
        let rm = format!("rm -r '{}'", self.state().display());
        self.said(&["uninstall", "--apply"], &[&rm])?
            .require_success()?;
        self.cli(&["uninstall", "--purge", "--apply"], SLOW)?
            .require_success()?;
        let mut left = running(&self.home)?;
        for path in self.all_written()? {
            let names_it = fs::read_to_string(&path).is_ok_and(|text| text.contains("langspan"));
            if names_it || !before.contains(&path) {
                left.push(path.display().to_string());
            }
        }
        if left.is_empty() {
            return Ok(());
        }
        Err(format!(
            "uninstall --purge --apply left behind:\n{}",
            left.join("\n")
        ))
    }

    pub(super) fn upgrade(&mut self, from: &Published, to: &Smoke) -> Result<String, String> {
        self.work_with()?;
        self.install_published(from)?;
        let older = self.version()?;
        let before = self.all_written()?;
        self.cli(&["setup", "--yes", "--hosts", "claude-code"], SLOW)?
            .require_success()?;
        self.a_session_works()?;
        let old = self.coordinators()?;
        let store = self.state().join("state.sqlite3");
        let format = store_format(&store)?;

        self.served = to.served.clone();
        self.tarball = to.tarball.clone();
        self.version = to.version.clone();
        self.install()?;
        let newer = self.version()?;

        let next = self.tool("PostToolUse", "Read", "r2", "")?;
        if next.elapsed > THE_HOST_WAITS {
            return Err(format!(
                "the first hook after the upgrade took {:?}; the host waits {THE_HOST_WAITS:?}",
                next.elapsed
            ));
        }
        let answered = next.text().contains(r#""coverage":"read_recorded""#);
        let is_old = self.one_coordinator(&old, answered)?;
        let mut lost = self.lost_before_a_hook_registers_it_again();
        self.edit("e2", "two", "three")?;
        let told = self
            .hook(BOB, "UserPromptSubmit", r#""prompt":"go on""#)?
            .text();
        if is_old && older != newer {
            self.said(&["doctor"], &["is older than this binary; restart it"])?;
        }
        let runs = if is_old {
            "the older coordinator goes on"
        } else {
            "one new coordinator"
        };

        let now = store_format(&store)?;
        let aside = format!("state.sqlite3.format-{format}");
        let kept = if now != format && self.state().join(&aside).is_file() {
            self.said(&["doctor"], &[&aside])?;
            format!("the old store is kept as {aside}, and doctor says so")
        } else {
            if !told.contains(MESSAGE) {
                lost.push(format!("the message was not delivered:\n{told}"));
            }
            if !lost.is_empty() {
                return Err(format!(
                    "lost by the upgrade, store format {format} to {now}:\n{}",
                    lost.join("\n")
                ));
            }
            "session, message and edit still known".to_owned()
        };
        self.uninstall(&before)?;
        Ok(format!(
            "{older} to {newer}: first hook {} ms, {runs}, store format {format} to {now}, {kept}, nothing left after uninstall",
            next.elapsed.as_millis()
        ))
    }
}
