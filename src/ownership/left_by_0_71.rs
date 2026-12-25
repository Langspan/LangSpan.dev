//! What LangSpan 0.71.0 left: its commit hook, and agents' folders that were worktrees.
//! This file goes with the first version that nobody can come to from 0.71.0 any more.

use super::{
    nothing_lost::{IGNORED, OVERLOOKED, is_overlooked, only_here},
    own_folder::{below, own_place, places},
};
use crate::{
    Error,
    git::{self, agents},
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LISTED: usize = 64 << 20;
const HOOK: &str = "hook.langspan-line";
const IS_SET_IN: &str = "hook-is-set-in";

pub(crate) fn folders(state_dir: &Path) -> Vec<PathBuf> {
    let all = below(&state_dir.join(agents::FOLDERS)).flat_map(|one| below(&one));
    all.filter(|one| agents::is_from_0_71(one)).collect()
}

fn folder_around(path: &Path) -> Option<PathBuf> {
    let real = path.canonicalize().ok()?;
    let mut above = real.ancestors();
    let found = above.find(|one| agents::is_from_0_71(one))?;
    Some(found.to_owned())
}

pub(crate) struct Old {
    person: PathBuf,
    commits: Vec<String>,
    files: Vec<String>,
    ignored: String,
}

fn repository_of(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let pointer = fs::read_to_string(folder.join(".git")).ok()?;
    let git = Path::new(pointer.strip_prefix("gitdir: ")?.trim_end());
    let common = git.ancestors().nth(2)?.canonicalize().ok()?;
    let is_known = |state: &Path| own_place(state, &common).is_dir();
    let is_known = folder.ancestors().nth(3).is_some_and(is_known);
    let git = common.join("worktrees").join(git.file_name()?);
    let back = fs::read_to_string(git.join("gitdir")).ok()?;
    let is_its_own = Path::new(back.trim_end()).canonicalize().ok()? == folder.join(".git");
    (is_known && is_its_own).then(|| Some((common.parent()?.to_owned(), git)))?
}

pub(crate) fn look(folder: &Path, by: Instant) -> Result<Old, Error> {
    let folder = folder.canonicalize()?;
    let (person, git) = repository_of(&folder).ok_or("its repository is not there")?;
    let mut here = ["--git-dir=", "--work-tree="].map(str::to_owned);
    for (one, path) in here.iter_mut().zip([&git, &folder]) {
        *one += path.to_str().ok_or("the path is not UTF-8")?;
    }
    let ask = |args: &[&str]| -> Result<String, Error> {
        let here = here.iter().map(String::as_str);
        let args: Vec<_> = here.chain(args.iter().copied()).collect();
        Ok(String::from_utf8(git::output(&person, &args, by, LISTED)?)?)
    };
    let head = ask(&["rev-parse", "HEAD"])?;
    let index = fs::read(git.join("index"))?;
    if !git::index_times::is_plain(&index, head.trim_end().len() / 2) {
        return Err("a repository lies inside it".into());
    }
    let status = [
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--no-renames",
        "--untracked-files=all",
        "-z",
    ];
    let files = ask(&status)?;
    let files = files.split_terminator('\0').filter_map(|one| one.get(3..));
    let overlooked = is_overlooked(&folder, ask(&OVERLOOKED)?.as_bytes());
    let overlooked = overlooked.then_some("what Git was told to overlook");
    let line = ask(&["rev-parse", "--verify", "--quiet", "refs/langspan/line^1"]);
    let main = [
        line.as_deref().map_or("--remotes", str::trim_end),
        "--remotes",
        "--glob=refs/langspan/land",
    ];
    let commits = ask(&[&["rev-list", "--reverse", "HEAD", "--not"] as &[_], &main].concat())?;
    let piece = "--format=%(trailers:key=LangSpan-Piece,valueonly)";
    let pieces = ask(&[&["log", piece] as &[_], &main, &["--not", "HEAD"]].concat())?;
    let landed: BTreeSet<_> = pieces.lines().collect();
    let commits = commits.lines().filter(|one| !landed.contains(one));
    Ok(Old {
        ignored: ask(&IGNORED)?,
        person,
        commits: commits.map(|one| one.chars().take(12).collect()).collect(),
        files: files.chain(overlooked).map(str::to_owned).collect(),
    })
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn is_empty(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|mut all| all.next().is_none())
}

pub(crate) fn unfinished(state_dir: &Path) -> Vec<PathBuf> {
    let is_nothing = |folder: &Path| {
        let old = look(folder, soon());
        let is_nothing = |old: Old| {
            let of_git = old.commits.is_empty() && old.files.is_empty();
            of_git && !only_here(&old.person, folder, &old.ignored).1
        };
        is_empty(folder) || old.is_ok_and(is_nothing)
    };
    let mut all = folders(state_dir);
    all.retain(|folder| !is_nothing(folder));
    all
}

pub(crate) fn finding(state_dir: &Path) -> Option<(bool, String)> {
    let old = unfinished(state_dir);
    let old: Vec<_> = old.iter().map(|one| one.display().to_string()).collect();
    let said = format!(
        "Agents left work that is not on main in folders of LangSpan 0.71.0, and nothing deletes it: {}. Commit there what you want to keep, then run `langspan land COMMIT...` in your checkout. Delete a folder that you do not need.",
        old.join(", ")
    );
    (!old.is_empty()).then_some((false, said))
}

pub(crate) fn refusal(path: &Path, by: Instant) -> Option<String> {
    let folder = folder_around(path)?;
    let some = |all: &[String]| {
        let more = all.len().saturating_sub(8);
        let some: Vec<_> = all.iter().take(8).map(String::as_str).collect();
        let more = (more > 0).then(|| format!(" and {more} more"));
        crate::text::clean(&some.join(" "), 400) + &more.unwrap_or_default()
    };
    let old = match look(&folder, by) {
        Ok(old) => old,
        Err(why) => {
            return Some(format!(
                "Tell the person that {} cannot be read: {why}",
                folder.display()
            ));
        }
    };
    let person = crate::hosts::vendor::quote(&old.person.to_string_lossy());
    let mut said = format!(
        "begin each command with `cd {person} &&`. The next write there names your new folder."
    );
    if !old.commits.is_empty() {
        said += &format!(
            " Not on main yet: land these commits with `cd {person} && langspan land {}`.",
            some(&old.commits)
        );
    }
    if !old.files.is_empty() {
        said += &format!(
            " Not committed: {}. Copy what you need of them from {}.",
            some(&old.files),
            folder.display()
        );
    }
    Some(said)
}

fn is_our_command(command: &str, state: &str) -> bool {
    let program = command
        .split_once("[ -x ")
        .and_then(|(_, rest)| rest.split_once(" ] || "))
        .map(|(program, _)| program)
        .filter(|program| program.trim_end_matches('\'').ends_with("langspan"));
    program.is_some_and(|program| {
        command
            == format!(
                "git rev-parse -q --verify refs/worktree/langspan/base >/dev/null || exit 0; unset $(git rev-parse --local-env-vars); \
                 [ -x {program} ] || {{ echo 'langspan is not installed there: this commit is not on the line' >&2; exit 0; }}; \
                 {program} --state-dir {state} line follow || :"
            )
    })
}

fn hook_is_ours(root: &Path, is_ours: &dyn Fn(&str) -> bool) -> Result<bool, Error> {
    let ask = [
        "config",
        "--local",
        "--null",
        "--get-regexp",
        r"^hook\.langspan-line\.",
    ];
    let (status, said) = git::run_with_env(root, &ask, &[], soon(), 65536)?;
    let said = String::from_utf8(said)?;
    let mut entries: Vec<_> = said.split_terminator('\0').collect();
    entries.sort_unstable();
    let [command, "hook.langspan-line.event\npost-commit"] = entries.as_slice() else {
        return Ok(false);
    };
    let command = command.strip_prefix("hook.langspan-line.command\n");
    Ok(status.success() && command.is_some_and(is_ours))
}

pub(crate) fn hooks_go(state_dir: &Path, apply: bool) -> Result<Vec<PathBuf>, Error> {
    let state = std::path::absolute(state_dir)?;
    let state = crate::hosts::vendor::quote(&state.to_string_lossy());
    let is_ours = |command: &str| is_our_command(command, &state);
    let mut gone = super::git_hook::follow_files_go(state_dir, &is_ours, apply)?;
    for own in places(state_dir) {
        let note = own.join(IS_SET_IN);
        let Ok(root) = fs::read_to_string(&note).map(PathBuf::from) else {
            continue;
        };
        if root.is_dir() && hook_is_ours(&root, &is_ours)? {
            if apply {
                let ask = ["config", "--local", "--remove-section", HOOK];
                git::output(&root, &ask, soon(), 4096)?;
            }
            gone.push(format!("{HOOK} in {}", root.join(".git/config").display()).into());
        }
        if apply {
            fs::remove_file(note)?;
        }
    }
    Ok(gone)
}
