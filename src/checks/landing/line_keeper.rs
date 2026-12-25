use super::line::{CHECK, LAND_AS_LONG_AS};
use super::own_folder::{DAY, clear};
use crate::ownership::own_folder::{CALLED, ENDED, HELD, lines, made_for, warn};
use crate::process::group::{GroupCommand, noted};
use langspan_core::{LivenessStatus, State};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::{Duration, Instant, SystemTime},
};

const LOG_LIMIT: u64 = 1 << 20;
const CLEAR_EVERY: Duration = Duration::from_secs(30);
const AFTER_AN_ERROR: Duration = Duration::from_secs(5);
const CLEAR_AFTER_AN_ERROR: Duration = Duration::from_secs(60 * 60);
const LOOK_FOR_MAIN: Duration = Duration::from_secs(60);
const LOOK_AT_MOST: Duration = Duration::from_secs(15 * 60);

pub(crate) struct Keeper {
    state_dir: PathBuf,
    landers: BTreeMap<PathBuf, Lander>,
    looks: BTreeMap<PathBuf, (Instant, Duration)>,
}

pub(crate) struct Clearer {
    state_dir: PathBuf,
    clear_at: Instant,
    kept: BTreeMap<PathBuf, (Stamp, Instant)>,
}

type Stamp = [Option<SystemTime>; 5];

fn stamp(git: &Path, folder: &Path) -> Stamp {
    let all = [
        git,
        folder,
        &git.join("index"),
        &git.join("logs/HEAD"),
        &git.join(ENDED),
    ];
    all.map(|one| one.metadata().ok()?.modified().ok())
}

enum Lander {
    Runs(Child),
    NotBefore(Instant),
}

fn is_time_to_look(looks: &mut BTreeMap<PathBuf, (Instant, Duration)>, own: &Path) -> bool {
    if !own.join(HELD).exists() {
        looks.remove(own);
        return false;
    }
    let first = crate::text::test_setting::at_most("LANGSPAN_TEST_LOOK_FOR_MAIN_MS", LOOK_FOR_MAIN);
    let next = (Instant::now() + first, first);
    let (at, distance) = looks.entry(own.into()).or_insert(next);
    let is_time = Instant::now() >= *at;
    if is_time {
        *distance = LOOK_AT_MOST.min(*distance * 2);
        *at = Instant::now() + *distance;
    }
    is_time
}

fn is_checking(own: &Path) -> bool {
    let check = noted(&own.join(CHECK));
    check.is_some_and(|check| crate::process::probe(&check) == LivenessStatus::Alive)
}

fn clear_every() -> Duration {
    crate::text::test_setting::at_most("LANGSPAN_TEST_CLEAR_FOLDERS_MS", CLEAR_EVERY)
}

fn folders((own, root): (PathBuf, PathBuf)) -> Vec<((PathBuf, PathBuf, String), PathBuf)> {
    made_for(&root).map(|made| (made, own.clone())).collect()
}

impl Keeper {
    pub(crate) fn new(state_dir: PathBuf) -> Self {
        for (own, _) in lines(&state_dir) {
            let _ = fs::write(own.join(CALLED), "");
        }
        Self {
            state_dir,
            landers: BTreeMap::new(),
            looks: BTreeMap::new(),
        }
    }

    pub(crate) fn look(&mut self) -> bool {
        let mut is_landing = false;
        for (own, root) in lines(&self.state_dir) {
            let waits = own.join(CALLED).exists();
            let again = match self.landers.get_mut(&own) {
                Some(Lander::Runs(child)) => match child.try_wait() {
                    Ok(None) => {
                        is_landing |= waits || is_checking(&own);
                        continue;
                    }
                    Ok(Some(ended)) if ended.success() => Instant::now(),
                    _ => Instant::now() + AFTER_AN_ERROR,
                },
                Some(Lander::NotBefore(again)) => *again,
                None => Instant::now(),
            };
            is_landing |= waits;
            let is_free = Instant::now() >= again;
            let lander = match is_free && (waits || is_time_to_look(&mut self.looks, &own)) {
                true => self.start(&own, &root).map(Lander::Runs),
                false => Ok(Lander::NotBefore(again)),
            };
            let lander = lander.unwrap_or_else(|why| {
                warn("lander_not_started", &root, &why);
                Lander::NotBefore(Instant::now() + AFTER_AN_ERROR)
            });
            self.landers.insert(own, lander);
        }
        is_landing
    }

    fn start(&self, own: &Path, root: &Path) -> Result<Child, crate::Error> {
        let program = crate::install::installed_executable(&std::env::current_exe()?)?;
        let log = own.join("lander.log");
        let full = fs::metadata(&log).is_ok_and(|log| log.len() > LOG_LIMIT);
        let log = fs::File::options()
            .create(true)
            .append(!full)
            .write(true)
            .truncate(full)
            .open(log)?;
        let errors = log.try_clone()?;
        let lander = GroupCommand::configured(&program, |command| {
            command
                .arg("--state-dir")
                .arg(&self.state_dir)
                .args(LAND_AS_LONG_AS)
                .current_dir(root)
                .stdin(Stdio::null())
                .stdout(log)
                .stderr(errors);
        });
        Ok(lander.spawn_detached()?)
    }
}

impl Clearer {
    pub(crate) fn new(state_dir: PathBuf) -> Self {
        Self {
            state_dir,
            clear_at: Instant::now() + clear_every(),
            kept: BTreeMap::new(),
        }
    }

    pub(crate) fn clear(&mut self, state: impl FnOnce(&BTreeSet<&str>) -> Option<State>) {
        if Instant::now() < self.clear_at {
            return;
        }
        self.clear_at = Instant::now() + clear_every();
        let folders: Vec<_> = lines(&self.state_dir).flat_map(folders).collect();
        let sessions = folders
            .iter()
            .map(|((_, _, session), _)| &**session)
            .collect();
        let Some(state) = (!folders.is_empty()).then(|| state(&sessions)).flatten() else {
            return;
        };
        for ((git, folder, session), own) in folders {
            let known = state.activity().get(&*session).map(|one| one.ended);
            let exited = (state.session_liveness().get(&*session))
                .is_some_and(|one| one.status == LivenessStatus::Exited);
            let note = git.join(ENDED);
            if known == Some(false) && !exited {
                self.kept.remove(&folder);
                let _ = fs::remove_file(note);
                continue;
            }
            if !note.exists() && (known.is_none() && !exited || fs::write(&note, "").is_err()) {
                continue;
            }
            let now = stamp(&git, &folder);
            let seen = self.kept.get(&folder);
            let is_same = seen.is_some_and(|(seen, until)| *seen == now && Instant::now() < *until);
            if is_same || own.join(CALLED).exists() {
                continue;
            }
            let cleared = clear(&self.state_dir, &folder);
            let again = if cleared.is_ok() {
                DAY
            } else {
                CLEAR_AFTER_AN_ERROR
            };
            let kept = (stamp(&git, &folder), Instant::now() + again);
            self.kept.insert(folder.clone(), kept);
            match cleared {
                Ok(true) => {
                    self.kept.remove(&folder);
                    let name = folder.file_name().unwrap_or_default().to_string_lossy();
                    let _ = fs::remove_file(own.join(format!("{name}.told")));
                }
                Ok(false) => {}
                Err(why) => warn("folder_not_cleared", &folder, &why),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::own_folder::ON;

    #[test]
    fn a_waiting_piece_and_a_working_lander_each_count_as_landing() {
        let base = std::env::temp_dir().join(format!("ls-keeper-{}", std::process::id()));
        let own = base.join("line/one");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join(ON), base.to_str().unwrap()).unwrap();
        let mut keeper = Keeper::new(base.clone());
        let not_before = Lander::NotBefore(Instant::now() + Duration::from_secs(600));
        keeper.landers.insert(own.clone(), not_before);
        assert!(keeper.look(), "a piece waits");
        fs::remove_file(own.join(CALLED)).unwrap();
        assert!(!keeper.look(), "nothing is left to land");

        let lander = GroupCommand::configured(Path::new("cat"), |command| {
            command.stdin(Stdio::piped()).stdout(Stdio::null());
        });
        let mut lander = lander.spawn_detached().unwrap();
        let ends = lander.stdin.take();
        keeper.landers.insert(own.clone(), Lander::Runs(lander));
        assert!(!keeper.look(), "nobody called the lander that looks");
        fs::write(own.join(CALLED), "").unwrap();
        assert!(keeper.look(), "a lander works");
        fs::remove_file(own.join(CALLED)).unwrap();
        drop(ends);
        let Some(Lander::Runs(lander)) = keeper.landers.get_mut(&own) else {
            panic!("the lander was dropped");
        };
        lander.wait().unwrap();
        assert!(!keeper.look(), "the lander has ended");
        fs::remove_dir_all(&base).unwrap();
    }
}
