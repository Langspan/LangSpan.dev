//! One agent's folder: a Git worktree that stands on a commit of the line, with
//! unfinished work on top. `BASE` is the last commit whose work is given to the
//! line. What a folder still holds is told from there, never from Git's own
//! guess of a common past, so a piece that left the line leaves the folder too.

use super::{LINE, Place, commit_at, named, run, soon};
use crate::{
    Error,
    checks::{integrate::is_ancestor, landing::gate_log},
    git::{
        self, MERGE_SETTINGS,
        line_writer::{Answer, LineWriter, Piece},
    },
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

const BASE: &str = "refs/worktree/langspan/base";
/// The pieces whose lines are unfinished work here again.
const BACK: &str = "refs/worktree/langspan/back/";
/// All tracked files as they were before `back` changed them.
const BEFORE: &str = "refs/worktree/langspan/before-back";
const HOOK: &str = "hook.langspan-line";

/// Make the folder `path` for one agent, on the newest commit of the line.
pub fn make(state_dir: &Path, cwd: &Path, path: &Path) -> Result<String, Error> {
    use crate::ownership::commit::git_hook::runs_configured_hooks;
    let place = Place::at(state_dir, cwd)?;
    if !runs_configured_hooks() {
        return Err("folders for agents need Git 2.54 or later".into());
    }
    place.fetch()?;
    let _lock = place.lock()?;
    let quoted = |path: &Path| format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"));
    let program = quoted(&crate::install::installed_executable(
        &std::env::current_exe()?,
    )?);
    let state = quoted(&std::path::absolute(state_dir)?);
    let command = format!(
        "git rev-parse -q --verify {BASE} >/dev/null || exit 0; unset $(git rev-parse --local-env-vars); \
         [ -x {program} ] || {{ echo 'langspan is not installed there: this commit is not on the line' >&2; exit 0; }}; \
         {program} --state-dir {state} line follow || :"
    );
    // Git refuses to work in a repository with an event and no command.
    for (key, value) in [("command", &*command), ("event", "post-commit")] {
        let key = format!("{HOOK}.{key}");
        if run(&place.root, &["config", "--local", "--get", &key])
            .ok()
            .as_deref()
            != Some(value)
        {
            run(&place.root, &["config", "--local", &key, value])?;
        }
    }
    let path = std::path::absolute(path)?;
    let name = path.to_str().ok_or("the folder's path is not UTF-8")?;
    let tip = place.tip()?;
    let (status, said) = git::network(
        &place.root,
        &["worktree", "add", "--quiet", "--detach", name, &tip],
        soon(),
    )?;
    if !status.success() {
        return Err(format!("Git could not make the folder: {said}").into());
    }
    run(&path, &["update-ref", BASE, &tip])?;
    Ok(format!(
        "{name} is ready. Work there; a plain `git commit` finishes a piece."
    ))
}

/// Give what is committed to the line, then move the folder to the line. What
/// happened, and whether all of it worked.
pub fn follow(state_dir: &Path, cwd: &Path) -> Result<(bool, String), Error> {
    let folder = Folder::at(state_dir, cwd)?;
    let turn = folder.place.turn()?;
    let mut said = Vec::new();
    let given = folder.give(&turn.writer, &mut said)?;
    let moved = given && folder.move_to_line(&mut said)?;
    folder.tell_returned(given, &mut said)?;
    Ok((moved, said.join("\n")))
}

/// Make the piece `id`, which clashed or was taken out, unfinished work here
/// again, on top of the newest line.
pub fn back(state_dir: &Path, cwd: &Path, id: &str) -> Result<String, Error> {
    let folder = Folder::at(state_dir, cwd)?;
    let _turn = folder.place.turn()?;
    folder.back(id)
}

struct Folder {
    place: Place,
    root: PathBuf,
    git: PathBuf,
}

/// Git's lock on the folder's index, which is also the index worked on.
struct Index {
    lock: PathBuf,
    index: PathBuf,
}

impl Drop for Index {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock);
    }
}

impl Index {
    fn git(&self, at: &Path, args: &[&str]) -> Result<String, Error> {
        let index = [("GIT_INDEX_FILE", self.lock.as_os_str())];
        let (status, output, errors) = git::run_with_errors(at, args, &index, soon(), 1 << 20)?;
        if !status.success() {
            return Err(git::said(&errors).into());
        }
        Ok(String::from_utf8(output)?.trim_end().to_owned())
    }
}

impl Folder {
    fn at(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
        let place = Place::at(state_dir, cwd)?;
        let root = place.root.clone();
        let git = PathBuf::from(run(&root, &["rev-parse", "--absolute-git-dir"])?);
        if commit_at(&root, BASE).is_none() {
            return Err("this is not a folder that `langspan line folder` made".into());
        }
        Ok(Self { place, root, git })
    }

    fn commit(&self, name: &str) -> Result<String, Error> {
        commit_at(&self.root, name).ok_or_else(|| format!("there is no commit {name}").into())
    }

    /// The commits not given yet, oldest first, each with what it changes.
    fn chain(&self) -> Result<Vec<(String, String)>, Error> {
        let (head, base) = (self.commit("HEAD")?, self.commit(BASE)?);
        if !is_ancestor(&self.root, &base, &head, soon())? {
            return Ok(vec![(head, base)]);
        }
        let range = format!("{base}..{head}");
        let made = run(
            &self.root,
            &["rev-list", "--reverse", "--first-parent", &range],
        )?;
        let mut from = base;
        let made = made.lines().map(|commit| {
            let from = std::mem::replace(&mut from, commit.to_owned());
            (commit.to_owned(), from)
        });
        Ok(made.collect())
    }

    /// Which commit went to the line for which commit of this folder.
    fn sent(&self) -> Vec<(String, String)> {
        let sent = fs::read_to_string(self.git.join("langspan-sent")).unwrap_or_default();
        let pair = |line: &str| line.split_once(' ').map(|(a, b)| (a.into(), b.into()));
        sent.lines().filter_map(pair).collect()
    }

    fn returned(&self) -> Result<Vec<String>, Error> {
        let refs = run(&self.root, &["for-each-ref", "--format=%(refname)", BACK])?;
        let ids = refs.lines().filter_map(|name| name.strip_prefix(BACK));
        Ok(ids.map(str::to_owned).collect())
    }

    fn give(&self, writer: &LineWriter, said: &mut Vec<String>) -> Result<bool, Error> {
        for (own, from) in self.chain()? {
            let piece = named(&self.root, &own);
            let why = match self.finish(writer, &own, &from)? {
                Answer::Landed(_) | Answer::Already(_) => {
                    run(&self.root, &["update-ref", BASE, &own])?;
                    for id in self.returned()? {
                        run(&self.root, &["update-ref", "-d", &format!("{BACK}{id}")])?;
                    }
                    said.push(format!("langspan: {piece} is on the line."));
                    continue;
                }
                Answer::Clash(files) => {
                    let since = format!("{}..{}", self.commit(BASE)?, self.place.tip()?);
                    let mut ask = vec!["log", "-1", "--format=%H", &since, "--"];
                    ask.extend(files.iter().map(String::as_str));
                    let other = run(&self.root, &ask).unwrap_or_default();
                    let other = other.lines().next().map(|other| named(&self.root, other));
                    format!(
                        "clashes with {} in {}. To settle it, run `langspan line back {own}`: it puts both sides into the files. Repair them and commit again.",
                        other.as_deref().unwrap_or("the line"),
                        files.join(", ")
                    )
                }
                Answer::Refused(why) => format!("cannot go on the line: {why}."),
                Answer::NotNow(why) => {
                    format!("is not on the line now: {why}. `langspan line follow` tries again.")
                }
                Answer::MainGaveUp => "was taken off main by somebody.".into(),
            };
            said.push(format!(
                "langspan: {piece} {why} The commit is kept, and this folder stays as it is."
            ));
            return Ok(false);
        }
        Ok(true)
    }

    /// A commit whose base left the line, or was never on it as such, goes as a
    /// copy: the same change on the newest commit of the line.
    fn finish(&self, writer: &LineWriter, own: &str, from: &str) -> Result<Answer, Error> {
        let replaces = self.returned()?;
        let landed = |answer: &Answer| matches!(answer, Answer::Landed(_) | Answer::Already(_));
        let sent = self
            .sent()
            .into_iter()
            .rfind(|(copy, of)| of == own && copy != own);
        if let Some((commit, _)) = sent {
            let answer = writer.finish(Piece {
                commit,
                base: None,
                replaces: replaces.clone(),
            });
            if landed(&answer) {
                return Ok(answer);
            }
        }
        let tip = self.place.tip()?;
        let direct = is_ancestor(&self.root, from, &tip, soon())?;
        let commit = if direct {
            own.to_owned()
        } else {
            let (tree, clash) = self.merge(from, &tip, own)?;
            if !clash.is_empty() {
                return Ok(Answer::Clash(clash));
            }
            self.copy(own, &tree, &tip)?
        };
        let mut sent = File::options();
        let mut sent = sent
            .create(true)
            .append(true)
            .open(self.git.join("langspan-sent"))?;
        writeln!(sent, "{commit} {own}")?;
        Ok(writer.finish(Piece {
            commit,
            base: direct.then(|| from.to_owned()),
            replaces,
        }))
    }

    fn copy(&self, own: &str, tree: &str, parent: &str) -> Result<String, Error> {
        let text = git::output(&self.root, &["cat-file", "commit", own], soon(), 1 << 24)?;
        let text = String::from_utf8(text).map_err(|_| "the commit message is not UTF-8")?;
        let (head, message) = text.split_once("\n\n").unwrap_or((&text, ""));
        let kept = |line: &&str| !line.starts_with("tree ") && !line.starts_with("parent ");
        let head: Vec<_> = head.lines().filter(kept).collect();
        let head = head.join("\n");
        let text = format!("tree {tree}\nparent {parent}\n{head}\n\n{message}");
        let ask = ["hash-object", "-t", "commit", "-w", "--stdin"];
        let (status, made) = git::run_with_input(&self.root, &ask, text, soon(), 128)?;
        if !status.success() {
            return Err("Git could not copy the commit".into());
        }
        Ok(String::from_utf8(made)?.trim().to_owned())
    }

    /// The change from `base` to `theirs` on top of `ours`: the tree, and the
    /// files in it that hold both sides because they clash.
    fn merge(&self, base: &str, ours: &str, theirs: &str) -> Result<(String, Vec<String>), Error> {
        let base = format!("--merge-base={base}");
        let how = [
            "merge-tree",
            "--write-tree",
            "-z",
            "--name-only",
            "--no-messages",
        ];
        let ask = [&MERGE_SETTINGS[..], &how, &[&base, ours, theirs]].concat();
        let (status, output, errors) =
            git::run_with_errors(&self.root, &ask, &[], soon(), 1 << 24)?;
        let output = String::from_utf8(output)?;
        let mut fields = output.split_terminator('\0').map(str::to_owned);
        match (status.code(), fields.next()) {
            (Some(0 | 1), Some(tree)) => Ok((tree, fields.collect())),
            _ => Err(format!("git merge-tree failed: {}", git::said(&errors)).into()),
        }
    }

    fn move_to_line(&self, said: &mut Vec<String>) -> Result<bool, Error> {
        let (head, tip) = (self.commit("HEAD")?, self.place.tip()?);
        if head == tip {
            return Ok(true);
        }
        let moved = self.shift(&head, &tip, |work| self.on_line(&head, &tip, work));
        said.push(match &moved {
            Ok(()) => format!("langspan: this folder now stands on {tip:.10} of the line."),
            Err(why) => format!("langspan: this folder stays as it is: {why}"),
        });
        Ok(moved.is_ok())
    }

    fn on_line(&self, head: &str, tip: &str, work: &str) -> Result<String, Error> {
        let (tree, clash) = self.merge(head, tip, work)?;
        if clash.is_empty() {
            return Ok(tree);
        }
        let files = clash.join(", ");
        Err(format!(
            "your unfinished lines clash with the line in {files}. Commit them to settle it."
        )
        .into())
    }

    /// The one way a folder moves: all tracked files become `target` of what they
    /// are now, and the folder stands on `tip`. Git refuses, before it writes, to
    /// touch a file that changed meanwhile or that it does not track.
    fn shift(
        &self,
        head: &str,
        tip: &str,
        target: impl FnOnce(&str) -> Result<String, Error>,
    ) -> Result<(), Error> {
        let busy = [
            "rebase-merge",
            "rebase-apply",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
        ];
        if let Some(what) = busy.iter().find(|name| self.git.join(name).exists()) {
            return Err(format!("Git is in the middle of something here ({what})").into());
        }
        let index = self.git.join("index");
        let lock = self.git.join("index.lock");
        let mut made = File::options()
            .write(true)
            .create_new(true)
            .open(&lock)
            .map_err(|_| format!("another Git command is at work here ({})", lock.display()))?;
        let own = Index { lock, index };
        std::io::copy(&mut File::open(&own.index)?, &mut made)?;
        drop(made);
        let staged = ["diff-index", "--cached", "--quiet", head, "--"];
        let (status, _, _) = git::run_with_errors(&self.root, &staged, &[], soon(), 1024)?;
        if !status.success() {
            return Err(
                "something is staged. Commit it or unstage it, then run `langspan line follow`"
                    .into(),
            );
        }
        own.git(&self.root, &["add", "--update", "--", ":/"])?;
        let work = own.git(&self.root, &["write-tree"])?;
        let target = target(&work)?;
        own.git(&self.root, &["read-tree", "-m", "-u", &work, &target])?;
        let moves = format!("option no-deref\nupdate HEAD {tip} {head}\nupdate {BASE} {tip}\n");
        let ask = ["update-ref", "-m", "langspan: moved to the line", "--stdin"];
        let ready = own
            .git(&self.root, &["read-tree", "-m", tip])
            .and_then(|_| {
                let (status, _) = git::run_with_input(&self.root, &ask, moves, soon(), 1024)?;
                Ok(status.success().then_some(()).ok_or("HEAD did not move")?)
            });
        if let Err(why) = ready {
            own.git(&self.root, &["read-tree", "--reset", &target])?;
            own.git(&self.root, &["read-tree", "-m", "-u", &target, &work])?;
            return Err(why);
        }
        fs::rename(&own.lock, &own.index)?;
        Ok(())
    }

    /// The known pieces that are not on the line: ID, commit and why.
    fn off_the_line(&self) -> Result<Vec<(String, String, String)>, Error> {
        if commit_at(&self.root, &format!("{LINE}^3")).is_none() {
            return Ok(Vec::new());
        }
        let list = run(
            &self.root,
            &["log", "-1", "--format=%B", &format!("{LINE}^3")],
        )?;
        let read = |line: &str| {
            let mut words = line.splitn(3, ' ').map(str::to_owned);
            Some((words.next()?, words.next()?, words.next()?))
        };
        let list = list.lines().filter_map(read);
        Ok(list.filter(|(_, _, why)| why != "main has it").collect())
    }

    /// The author hears here that a piece of this folder is not on the line any
    /// more, until its lines are back in the folder.
    fn tell_returned(&self, given: bool, said: &mut Vec<String>) -> Result<(), Error> {
        let off = self.off_the_line()?;
        if off.is_empty() {
            return Ok(());
        }
        let sent: BTreeSet<_> = self.sent().into_iter().map(|(sent, _)| sent).collect();
        let here = self.returned()?;
        for (id, commit, why) in off {
            let taken = why == "taken out";
            if !sent.contains(&id) || here.contains(&id) || !given && !taken {
                continue;
            }
            let piece = named(&self.root, &commit);
            let why = match taken {
                true => format!(
                    "it fails the check. {}",
                    gate_log::failure(&self.place.log_of(&id))?
                ),
                false => why,
            };
            said.push(format!(
                "langspan: your piece {piece} was taken off the line: {why}\nRun `langspan line back {id}` to have its lines here again, repair them and commit."
            ));
        }
        Ok(())
    }

    fn back(&self, id: &str) -> Result<String, Error> {
        let (head, base, tip) = (self.commit("HEAD")?, self.commit(BASE)?, self.place.tip()?);
        let (chain, sent) = (self.chain()?, self.sent());
        let mut ids = BTreeSet::new();
        let off = self.off_the_line()?;
        let piece = off.iter().find(|(one, _, _)| {
            one == id || sent.iter().any(|(copy, own)| copy == one && own == id)
        });
        if !chain.is_empty() {
            if !chain.iter().any(|(own, _)| own == id) {
                return Err(
                    "this folder has a commit that is not on the line: settle that one first"
                        .into(),
                );
            }
            for (own, _) in &chain {
                ids.extend(
                    sent.iter()
                        .filter(|(_, of)| of == own)
                        .map(|(copy, _)| copy.clone()),
                );
                ids.insert(own.clone());
            }
        } else if let Some((id, _, _)) = piece {
            ids.insert(id.clone());
        } else {
            return Err(format!("{id} is not a piece that came back").into());
        }
        for id in &ids {
            run(&self.root, &["update-ref", &format!("{BACK}{id}"), id])?;
        }
        let mut both = Vec::new();
        let moved = self.shift(&head, &tip, |work| {
            self.keep(work, &head)?;
            let (tree, clash) = match piece.filter(|_| chain.is_empty()) {
                None => self.merge(&base, &tip, work)?,
                Some((_, commit, _)) => {
                    let ours = self.on_line(&head, &tip, work)?;
                    self.merge(&format!("{commit}^"), &ours, commit)?
                }
            };
            both = clash;
            Ok(tree)
        });
        if let Err(why) = moved {
            for id in &ids {
                run(&self.root, &["update-ref", "-d", &format!("{BACK}{id}")])?;
            }
            return Err(format!("this folder stays as it is: {why}").into());
        }
        let clash = match both.is_empty() {
            true => String::new(),
            false => format!(" Both sides are in {}: repair that first.", both.join(", ")),
        };
        Ok(format!(
            "The lines of {} are unfinished work here again, on {tip:.10} of the line.{clash} Then commit. The files as they were: {BEFORE}.",
            named(&self.root, id)
        ))
    }

    fn keep(&self, work: &str, head: &str) -> Result<(), Error> {
        let who = [
            "-c",
            "user.name=LangSpan",
            "-c",
            "user.email=langspan@localhost",
        ];
        let what = [
            "commit-tree",
            work,
            "-p",
            head,
            "-m",
            "before langspan line back",
        ];
        let kept = run(&self.root, &[&who[..], &what].concat())?;
        run(&self.root, &["update-ref", BEFORE, &kept]).map(|_| ())
    }
}
