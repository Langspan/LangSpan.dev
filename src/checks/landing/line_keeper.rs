use super::line::LAND_AS_LONG_AS;
use super::own_folder::clear;
use crate::ownership::own_folder::{CALLED, SESSION, lines, warn};
use crate::process::group::GroupCommand;
use langspan_core::{LivenessStatus, State};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::{Duration, Instant},
};

const LOG_LIMIT: u64 = 1 << 20;
const CLEAR_EVERY: Duration = Duration::from_secs(30);
const AFTER_AN_ERROR: Duration = Duration::from_secs(5);

pub(crate) struct Keeper {
    state_dir: PathBuf,
    landers: BTreeMap<PathBuf, Lander>,
    clear_at: Instant,
}

enum Lander {
    Runs(Child),
    NotBefore(Instant),
}

fn clear_every() -> Duration {
    crate::text::test_setting::at_most("LANGSPAN_TEST_CLEAR_FOLDERS_MS", CLEAR_EVERY)
}

fn folders((own, root): (PathBuf, PathBuf)) -> Vec<(PathBuf, String, PathBuf)> {
    let all = fs::read_dir(root.join(".git/worktrees"))
        .into_iter()
        .flatten();
    let noted = all.flatten().filter_map(|one| {
        let session = fs::read_to_string(one.path().join(SESSION)).ok()?;
        let pointer = fs::read_to_string(one.path().join("gitdir")).ok()?;
        let folder = Path::new(pointer.trim_end()).parent()?.to_owned();
        Some((folder, session.trim_end().to_owned(), own.clone()))
    });
    noted.collect()
}

impl Keeper {
    pub(crate) fn new(state_dir: PathBuf) -> Self {
        for (own, _) in lines(&state_dir) {
            let _ = fs::write(own.join(CALLED), "");
        }
        Self {
            state_dir,
            landers: BTreeMap::new(),
            clear_at: Instant::now() + clear_every(),
        }
    }

    pub(crate) fn look(&mut self) {
        for (own, root) in lines(&self.state_dir) {
            let again = match self.landers.get_mut(&own) {
                Some(Lander::Runs(child)) => match child.try_wait() {
                    Ok(None) => continue,
                    Ok(Some(ended)) if ended.success() => Instant::now(),
                    _ => Instant::now() + AFTER_AN_ERROR,
                },
                Some(Lander::NotBefore(again)) => *again,
                None => Instant::now(),
            };
            let lander = match Instant::now() >= again && own.join(CALLED).exists() {
                true => self.start(&own, &root).map(Lander::Runs),
                false => Ok(Lander::NotBefore(again)),
            };
            let lander = lander.unwrap_or_else(|why| {
                warn("lander_not_started", &root, &why);
                Lander::NotBefore(Instant::now() + AFTER_AN_ERROR)
            });
            self.landers.insert(own, lander);
        }
    }

    pub(crate) fn clear(&mut self, state: impl FnOnce() -> Option<State>) {
        if Instant::now() < self.clear_at {
            return;
        }
        self.clear_at = Instant::now() + clear_every();
        let folders: Vec<_> = lines(&self.state_dir).flat_map(folders).collect();
        let Some(state) = (!folders.is_empty()).then(state).flatten() else {
            return;
        };
        for (folder, session, own) in folders {
            let ended = state.activity().get(&*session).is_some_and(|one| one.ended)
                || (state.session_liveness().get(&*session))
                    .is_some_and(|one| one.status == LivenessStatus::Exited);
            if !ended {
                continue;
            }
            match clear(&self.state_dir, &folder) {
                Ok(true) => {
                    let name = folder.file_name().unwrap_or_default().to_string_lossy();
                    let _ = fs::remove_file(own.join(format!("{name}.told")));
                }
                Ok(false) => {}
                Err(why) => warn("folder_not_cleared", &folder, &why),
            }
        }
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
