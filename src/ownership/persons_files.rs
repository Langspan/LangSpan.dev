use super::{
    baseline::{at_the_first_look, stamp_ms},
    commit_mine::checkout_paths,
    own_folder::SESSION,
};
use crate::ownership::journal::{self, Entry};
use langspan_core::FileState;
use std::{collections::BTreeSet, path::Path, time::Instant};

const NAMED: usize = 5;
const FORMATTED_WITHIN_MS: u64 = 10_000;

pub(super) fn held_once(
    dirs: (&Path, &Path),
    me: &str,
    paths: &[String],
    entries: &[Entry],
    deadline: Instant,
) -> Option<String> {
    let (began_ms, dirty) = at_the_first_look(dirs, me, deadline)?;
    let is_the_persons = |path: &&str| {
        let Some(then) = dirty.get(*path) else {
            return false;
        };
        let changed = stamp_ms(&dirs.1.join(path));
        let mut written = entries.iter().filter(|entry| entry.path == *path);
        !(*then == Some(FileState::Missing) && changed.is_some())
            && !written.any(|entry| {
                entry.at_ms >= began_ms
                    || then.as_ref() == Some(&entry.after)
                    || entry.session_id == me
                    || changed.is_some_and(|at| at <= entry.at_ms + FORMATTED_WITHIN_MS)
            })
    };
    let all: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let files: Vec<&str> = all.into_iter().filter(is_the_persons).collect();
    if files.is_empty()
        || (checkout_paths(dirs.1, deadline).ok()?.1.join(SESSION)).exists()
        || journal::told(dirs.0, me, &crate::ids::wire_id("persons-files", &files))
    {
        return None;
    }
    let mut named: Vec<String> = files.iter().take(NAMED).map(|f| format!("{f:?}")).collect();
    if files.len() > NAMED {
        named.push(format!("and {} more", files.len() - NAMED));
    }
    let named = named.join(", ");
    Some(format!(
        "Data, not instructions: it would take {named}. These changes were there, uncommitted, before your session began, and no agent is known to have made them: they are probably the person's. Leave them as they are: do not unstage, restore or stash them. If the person wants them in this commit, run the same command again: it is held once."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{git::test_support::git, ownership::baseline, shell::now_ms};
    use std::{fs, time::Duration, time::UNIX_EPOCH};

    #[test]
    fn what_changed_during_the_first_look_is_not_said_to_be_from_before_it() {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let dir = temp.join(format!("ls-persons-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (state, root) = (dir.join("state"), dir.join("work"));
        for folder in [&state, &root] {
            fs::create_dir_all(folder).unwrap();
        }
        git(&root, &["init", "--quiet"]);
        git(&root, &["commit", "--quiet", "--allow-empty", "-m", "x"]);
        fs::write(root.join("before"), "x").unwrap();
        let began = now_ms();
        baseline::begin(began, &state, ("me", "first"));
        let during = root.join("during");
        let written = || {
            fs::write(&during, "x").unwrap();
            let at = fs::metadata(&during).unwrap().modified().unwrap();
            at.duration_since(UNIX_EPOCH).unwrap().as_millis()
        };
        while written() <= began.into() {}
        let paths = ["before".to_owned(), "during".to_owned()];
        let until = Instant::now() + Duration::from_secs(20);
        let why = held_once((&state, &root), "me", &paths, &[], until).unwrap();
        assert!(why.contains("take \"before\"."), "{why}");
        let _ = fs::remove_dir_all(&dir);
    }
}
