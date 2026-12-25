use crate::{
    Error,
    install::user_install::Leftover,
    ownership::{
        commit::git_hook::HookChange,
        left_by_0_71,
        nothing_lost::{self, unfinished, without_notes},
        own_folder::{LINE_LOCK, ON, agrees_no_more, all_folders, places},
    },
    process::bounded::poll_until,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const SWITCHES_ON_IN: Duration = Duration::from_secs(5);

pub(super) fn leftover(
    home: &Path,
    state_dir: &Path,
    purge: bool,
    (install, every_host): (bool, bool),
) -> Result<Option<Leftover>, Error> {
    let hold_work = || hold_work(state_dir);
    Leftover::check(home, state_dir, purge, install, every_host, hold_work)
}

fn hold_work(state_dir: &Path) -> Vec<PathBuf> {
    [
        unfinished(all_folders(state_dir)),
        without_notes(state_dir),
        left_by_0_71::unfinished(state_dir),
    ]
    .concat()
}

pub(super) fn end(
    leftover: &Leftover,
    state_dir: &Path,
    purge: bool,
    executable: &Path,
    apply: bool,
) -> Result<(usize, Vec<String>), Error> {
    if purge && apply {
        if let Some(folder) = hold_work(state_dir).first() {
            return Err(format!("{} has work again that is not on main", folder.display()).into());
        }
        nothing_lost::let_all_go(state_dir)?;
    }
    leftover.finish(executable, apply)
}

fn locked(own: &Path) -> Option<fs::File> {
    let lock = fs::File::open(own.join(LINE_LOCK)).ok()?;
    let (until, look) = (Instant::now() + SWITCHES_ON_IN, Duration::from_millis(20));
    let free = || Ok(lock.try_lock().is_ok().then_some(()));
    poll_until(until, look, free).ok()??;
    Some(lock)
}

pub(super) fn landing_ends(state_dir: &Path, apply: bool) -> Result<Vec<HookChange>, Error> {
    let change = |path| HookChange {
        path,
        applied: apply,
        content: None,
        advice: None,
    };
    let mut changes = Vec::new();
    changes.extend(agrees_no_more(state_dir, apply)?.map(change));
    changes.extend(
        left_by_0_71::hooks_go(state_dir, apply)?
            .into_iter()
            .map(change),
    );
    for own in places(state_dir) {
        let _no_one_switches_it_on = apply.then(|| locked(&own));
        let on = own.join(ON);
        if let Ok(root) = fs::read_to_string(&on) {
            if apply {
                fs::remove_file(on)?;
            }
            changes.push(change(format!("the landing line of {root}").into()));
        }
    }
    Ok(changes)
}
