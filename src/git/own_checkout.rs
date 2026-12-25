//! The two checkout layouts whose place needs no Git process: an ordinary
//! repository of this user, with nothing in its settings that could move the
//! checkout, and a worktree `git worktree add` linked to one. A clone that
//! LangSpan made of one for an agent counts as that one, with LangSpan's own
//! Git directory for it. Anything else is `None`, and Git is asked. Read again
//! for every event; nothing is kept.

use super::Identity;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};

const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const GIT_PREFIX: &[u8] = b"GIT_";
const MOVE_NO_CHECKOUT: [&str; 17] = [
    "GIT_ASKPASS",
    "GIT_AUTHOR_DATE",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_NAME",
    "GIT_COMMITTER_DATE",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_CONFIG_SYSTEM",
    "GIT_EDITOR",
    "GIT_EXEC_PATH",
    "GIT_PAGER",
    "GIT_TERMINAL_PROMPT",
    "GIT_TRACE2_EVENT",
    "GIT_TRACE2_PARENT_NAME",
    "GIT_TRACE2_PARENT_SID",
];

pub(crate) struct Checkout {
    pub(crate) root: PathBuf,
    pub(crate) git_dir: PathBuf,
    common_dir: PathBuf,
}

pub(crate) fn identity(cwd: &Path, deadline: Instant) -> Option<Identity> {
    match super::agents::of(cwd) {
        Ok(None) => {}
        found => return found.ok()??.identity().ok(),
    }
    checkout(cwd, deadline).map(|found| Identity {
        root: found.root,
        common_dir: found.common_dir,
    })
}

pub(crate) fn checkout(cwd: &Path, deadline: Instant) -> Option<Checkout> {
    match super::agents::of(cwd) {
        Ok(None) => {}
        found => {
            let agents = found.ok()??;
            agents.follow(deadline).ok()?;
            let Identity { root, common_dir } = agents.identity().ok()?;
            return Some(Checkout {
                root,
                git_dir: agents.ours,
                common_dir,
            });
        }
    }
    if is_redirected() || Instant::now() >= deadline {
        return None;
    }
    placed(cwd, rustix::process::geteuid())
}

fn is_redirected() -> bool {
    std::env::vars_os().any(|(name, _)| {
        name.as_encoded_bytes().starts_with(GIT_PREFIX)
            && !MOVE_NO_CHECKOUT.iter().any(|harmless| name == *harmless)
    })
}

pub(crate) fn own_and_shared_git_dirs(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let dot_git = root.join(".git");
    if is_redirected() {
        return None;
    }
    if fs::symlink_metadata(&dot_git).ok()?.is_dir() {
        let theirs = super::agents::of(root).ok()?;
        let common = theirs.map_or(Some(dot_git.clone()), |agents| {
            Some(agents.identity().ok()?.common_dir)
        })?;
        return Some((dot_git, common));
    }
    let own = root.join(small_text(&dot_git)?.strip_prefix("gitdir: ")?.trim_end());
    let common = small_text(&own.join("commondir")).map(|to| own.join(to.trim_end()));
    Some((own.clone(), common.unwrap_or(own)))
}

pub(super) fn placed(cwd: &Path, user: rustix::process::Uid) -> Option<Checkout> {
    let cwd = fs::canonicalize(cwd).ok()?;
    if user.is_root() || !cwd.is_dir() {
        return None;
    }
    let device = fs::metadata(&cwd).ok()?.dev();
    for dir in cwd.ancestors() {
        let place = fs::symlink_metadata(dir).ok()?;
        if place.dev() != device || dir.join("HEAD").symlink_metadata().is_ok() {
            return None;
        }
        let git_dir = dir.join(".git");
        let found = match fs::symlink_metadata(&git_dir) {
            Ok(found) => found,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        let ours = |meta: &fs::Metadata| meta.uid() == user.as_raw();
        if !place.is_dir() || !ours(&place) || !ours(&found) || found.dev() != device {
            return None;
        }
        let (git_dir, common_dir) = if found.is_dir() {
            (git_dir.clone(), git_dir)
        } else {
            let linked = linked(&git_dir)?;
            ours(&fs::symlink_metadata(&linked.0).ok()?).then_some(linked)?
        };
        return ordinary(&common_dir).then(|| Checkout {
            root: dir.to_owned(),
            git_dir,
            common_dir,
        });
    }
    None
}

fn linked(pointer: &Path) -> Option<(PathBuf, PathBuf)> {
    let text = small_text(pointer)?;
    let named = Path::new(text.strip_prefix("gitdir: ")?.strip_suffix('\n')?);
    let git_dir = named
        .is_absolute()
        .then(|| fs::canonicalize(named).ok())??;
    let worktrees = git_dir.parent()?;
    (worktrees.file_name()? == "worktrees"
        && small_text(&git_dir.join("commondir"))? == "../..\n"
        && missing(&git_dir, "config.worktree")
        && has_a_head(&git_dir))
    .then_some(())?;
    let common_dir = worktrees.parent()?.to_owned();
    Some((git_dir, common_dir))
}

fn missing(git_dir: &Path, name: &str) -> bool {
    fs::symlink_metadata(git_dir.join(name))
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

fn has_a_head(git_dir: &Path) -> bool {
    small_text(&git_dir.join("HEAD")).is_some_and(|head| names_a_head(&head) || is_detached(&head))
}

fn ordinary(git_dir: &Path) -> bool {
    let is_dir =
        |name: &str| fs::symlink_metadata(git_dir.join(name)).is_ok_and(|meta| meta.is_dir());
    missing(git_dir, "commondir")
        && missing(git_dir, "config.worktree")
        && is_dir("objects")
        && is_dir("refs")
        && has_a_head(git_dir)
        && small_text(&git_dir.join("config")).is_some_and(|config| plain_config(&config))
}

fn small_text(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn is_detached(head: &str) -> bool {
    head.strip_suffix('\n')
        .is_some_and(super::oid::Oid::is_valid)
}

/// A branch checked out. An unusual `HEAD` is left to Git.
fn names_a_head(head: &str) -> bool {
    head.strip_prefix("ref: refs/heads/")
        .and_then(|branch| branch.strip_suffix('\n'))
        .is_some_and(|branch| {
            !branch.is_empty()
                && branch
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_/+.".contains(&b))
        })
}

/// Whether every line is of the form `git init` and `git config` write and
/// none can move the checkout, make it bare, read another file or change the
/// repository's format.
fn plain_config(config: &str) -> bool {
    let mut section = String::new();
    let mut versioned = false;
    for line in config.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if let Some(head) = line.strip_prefix('[') {
            let Some(head) = head.strip_suffix(']') else {
                return false;
            };
            let (name, sub) = head.split_once(' ').unwrap_or((head, "\"\""));
            let quoted = sub
                .strip_prefix('"')
                .and_then(|sub| sub.strip_suffix('"'))
                .is_some_and(|sub| !sub.contains(['"', '\\']));
            section = name.to_ascii_lowercase();
            if !quoted || !matches!(section.as_str(), "core" | "remote" | "branch" | "user") {
                return false;
            }
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else {
            return false;
        };
        let known = match (section.as_str(), key.to_ascii_lowercase().as_str(), value) {
            ("core", "repositoryformatversion", "0") => {
                versioned = true;
                true
            }
            ("core", "bare", "false") => true,
            (
                "core",
                "filemode" | "logallrefupdates" | "ignorecase" | "precomposeunicode" | "symlinks",
                "true" | "false",
            ) => true,
            ("remote", "url" | "fetch" | "pushurl", _)
            | ("branch", "remote" | "merge" | "vscode-merge-base", _)
            | ("user", "name" | "email", _) => true,
            _ => false,
        };
        if !known || value.is_empty() || value.contains(['"', '\\', '#', ';']) {
            return false;
        }
    }
    versioned
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str =
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n";

    #[test]
    fn only_settings_that_leave_the_checkout_in_place_are_read_without_git() {
        let remote = "[remote \"origin\"]\n\turl = git@example.invalid:a/b.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n";
        assert!(plain_config(PLAIN));
        assert!(plain_config(&format!("{PLAIN}{remote}")));
        for more in [
            "\tworktree = /elsewhere\n",
            "\tbare = true\n",
            "\tbare\n",
            "\tfilemode = perhaps\n",
            "\trepositoryformatversion = 1\n",
            "[extensions]\n\tworktreeConfig = true\n",
            "[include]\n\tpath = other\n",
            "[includeIf \"gitdir:/\"]\n\tpath = other\n",
            "[user]\n\tname = \"A\n",
            "[user]\n\tname = A \\\n",
            "[user\n",
            "words\n",
        ] {
            assert!(!plain_config(&format!("{PLAIN}{more}")), "{more:?}");
        }
        assert!(!plain_config("[core]\n\tbare = false\n"));
    }

    #[test]
    fn a_head_git_would_not_read_is_left_to_git() {
        assert!(names_a_head("ref: refs/heads/main\n"));
        for head in [
            "",
            "nothing\n",
            "ref: refs/heads/\n",
            "ref: elsewhere\n",
            "a1b2\n",
            "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1\n",
        ] {
            assert!(!names_a_head(head), "{head:?}");
        }
    }
}
