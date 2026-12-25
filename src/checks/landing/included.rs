use super::{
    line::{run, soon},
    share::above,
};
use crate::{Error, git};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub(super) const NAMES: &str = ".worktreeinclude";
const LISTED: usize = 64 << 20;

fn ignored(at: &Path, names: &BTreeSet<String>) -> Result<BTreeSet<String>, Error> {
    let mut asked: Vec<_> = names.iter().map(String::as_str).collect();
    asked.push("");
    let ask = ["check-ignore", "-z", "--stdin"];
    let (status, said) = git::run_with_input(at, &ask, &[], asked.join("\0"), soon(), LISTED)?;
    if !matches!(status.code(), Some(0 | 1)) {
        return Err(format!(
            "Git could not say which files it ignores in {}",
            at.display()
        )
        .into());
    }
    let said = String::from_utf8(said)?;
    Ok(said.split_terminator('\0').map(str::to_owned).collect())
}

fn named(person: &Path) -> Result<BTreeSet<String>, Error> {
    let Ok(patterns) = fs::read_to_string(person.join(NAMES)) else {
        return Ok(BTreeSet::new());
    };
    let from = format!("--exclude-from={NAMES}");
    let found = run(person, &["ls-files", "-z", "-o", "-i", &from])?;
    let found: BTreeSet<_> = found.split_terminator('\0').map(str::to_owned).collect();
    if found.is_empty() {
        return Ok(found);
    }
    let folders = found.iter().flat_map(|name| above(name)).map(str::to_owned);
    let not_in_git = ignored(person, &found.iter().cloned().chain(folders).collect())?;
    let patterns = patterns
        .lines()
        .filter(|line| !line.starts_with(['#', '!']));
    let first = patterns.filter_map(|line| {
        let line = line.trim_end().trim_start_matches('/');
        line.trim_start_matches("**/").split('/').next()
    });
    let first: BTreeSet<_> = first.collect();
    let mut found = found;
    found.retain(|name| {
        let mut inside = above(name).filter(|above| not_in_git.contains(*above));
        not_in_git.contains(name)
            && inside.all(|folder| folder.split('/').any(|part| first.contains(part)))
    });
    Ok(found)
}

pub(super) fn copy_included(person: &Path, folder: &Path) -> Result<(), Error> {
    let names = named(person)?;
    if names.is_empty() {
        return Ok(());
    }
    let top = folder.canonicalize()?;
    let copy = |name: &String| -> Result<bool, Error> {
        let (from, to) = (person.join(name), folder.join(name));
        if !from.symlink_metadata()?.is_file() || to.symlink_metadata().is_ok() {
            return Ok(false);
        }
        let parent = to.parent().ok_or("a file without a folder")?;
        let there = parent.ancestors().find_map(|one| one.canonicalize().ok());
        if !there.is_some_and(|there| there.starts_with(&top)) {
            return Ok(false);
        }
        fs::create_dir_all(parent)?;
        fs::copy(&from, &to)?;
        Ok(true)
    };
    let (rules, others): (BTreeSet<_>, BTreeSet<_>) = names
        .into_iter()
        .partition(|name| Path::new(name).ends_with(".gitignore"));
    let mut rules_here = BTreeSet::new();
    for name in rules {
        if copy(&name)? {
            rules_here.insert(name);
        }
    }
    let all = rules_here.union(&others).cloned().collect();
    let not_in_git = ignored(folder, &all)?;
    for name in rules_here.difference(&not_in_git) {
        fs::remove_file(folder.join(name))?;
    }
    for name in others.intersection(&not_in_git) {
        copy(name)?;
    }
    Ok(())
}

pub(super) fn commit_checks_left_out(person: &Path) -> Result<Option<String>, Error> {
    let ask = ["rev-parse", "--path-format=absolute", "--git-path", "hooks"];
    let hooks = PathBuf::from(run(person, &ask)?);
    let Ok(below) = hooks.strip_prefix(person) else {
        return Ok(None);
    };
    if below.starts_with(".git") {
        return Ok(None);
    }
    let files = fs::read_dir(&hooks).into_iter().flatten().flatten();
    let names = files.filter_map(|file| Some(below.join(file.file_name()).to_str()?.to_owned()));
    let names: BTreeSet<_> = names.collect();
    if names.is_empty() || ignored(person, &names)?.is_subset(&named(person)?) {
        return Ok(None);
    }
    let below = below.display();
    Ok(Some(format!(
        "\nYour commit checks do not run in the agents' folders, because Git ignores {below}. A line `{below}/` in {NAMES} changes that."
    )))
}

pub(super) fn checks_need_packages(person: &Path, folder: &Path) -> Result<Option<String>, Error> {
    const PACKAGES: &str = "node_modules";
    if !person.join(PACKAGES).is_dir() || folder.join(PACKAGES).exists() {
        return Ok(None);
    }
    let ask = ["rev-parse", "--path-format=absolute", "--git-path", "hooks"];
    let mut hooks = fs::read_dir(run(person, &ask)?)
        .into_iter()
        .flatten()
        .flatten();
    let needs = |hook: fs::DirEntry| {
        fs::read_to_string(hook.path()).is_ok_and(|hook| hook.contains(PACKAGES))
    };
    Ok(hooks.any(needs).then(|| {
        format!(" The commit checks here need {PACKAGES}, which is missing: install the packages before you commit, or they do not run. The line runs the agreed check only.")
    }))
}
