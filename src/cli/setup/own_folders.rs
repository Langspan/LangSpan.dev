use crate::{
    Error,
    install::user_install::Leftover,
    ownership::{
        commit::git_hook::HookChange,
        own_folder::{
            HOOK, HOOK_IS_SET_IN, LINE_LOCK, ON, agrees_no_more, all_folders, places, unfinished,
        },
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
    let unfinished = || unfinished(all_folders(state_dir));
    Leftover::check(home, state_dir, purge, install, every_host, unfinished)
}

fn hook_not_set(own: &Path, apply: bool) -> Result<Option<PathBuf>, Error> {
    let note = own.join(HOOK_IS_SET_IN);
    let Ok(root) = fs::read_to_string(&note).map(PathBuf::from) else {
        return Ok(None);
    };
    if apply {
        if root.is_dir() {
            let ask = ["config", "--local", "--remove-section", HOOK];
            let until = Instant::now() + Duration::from_secs(10);
            crate::git::run_with_env(&root, &ask, &[], until, 4096)?;
        }
        fs::remove_file(note)?;
    }
    Ok(Some(
        format!("{HOOK} in {}", root.join(".git/config").display()).into(),
    ))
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
    for own in places(state_dir) {
        let _no_one_switches_it_on = apply.then(|| locked(&own));
        let on = own.join(ON);
        if let Ok(root) = fs::read_to_string(&on) {
            if apply {
                fs::remove_file(on)?;
            }
            changes.push(change(format!("the landing line of {root}").into()));
        }
        changes.extend(hook_not_set(&own, apply)?.map(change));
    }
    Ok(changes)
}
