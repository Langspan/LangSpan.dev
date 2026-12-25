use super::gate_log;
use super::included::{copy_included, persons};
use super::line::{LINE, Place, commit_at, named, run, soon};
use crate::{
    Error,
    checks::integrate::is_ancestor,
    git::{
        self, MERGE_SETTINGS,
        line_writer::{Answer, LineWriter, Piece},
    },
    ownership::line_authors,
    ownership::own_folder::{
        ENDED, FOLLOWED, GIVEN, HOOK, HOOK_IS_SET_IN, NO_HOOK_IN_OLD_GIT, SENT, SESSION, head_log,
        made_for, outside_git, retention_days,
    },
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) const BASE: &str = "refs/worktree/langspan/base";
const BACK: &str = "refs/worktree/langspan/back/";
pub(super) const BEFORE: &str = "refs/worktree/langspan/before-move";
pub(super) const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const BUSY: [&str; 5] = [
    "rebase-merge",
    "rebase-apply",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
];

pub(super) fn set_hook(state_dir: &Path, root: &Path, own: &Path) -> Result<(), Error> {
    use crate::ownership::commit::git_hook::{follow_file, runs_configured_hooks};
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
    let old_git = own.join(NO_HOOK_IN_OLD_GIT);
    if follow_file(root, state_dir, &command, soon())?.is_none() {
        let _ = fs::remove_file(old_git);
        return Ok(());
    }
    if git::only_one() && runs_configured_hooks() {
        let _ = fs::remove_file(old_git);
    } else {
        fs::write(old_git, "")?;
    }
    let top = root.to_str().ok_or("the path is not UTF-8")?;
    fs::write(own.join(HOOK_IS_SET_IN), top)?;
    let command_before_event = [("command", &*command), ("event", "post-commit")];
    for (key, value) in command_before_event {
        let key = format!("{HOOK}.{key}");
        let set = run(root, &["config", "--local", "--get", &key]);
        if set.ok().as_deref() != Some(value) {
            run(root, &["config", "--local", &key, value])?;
        }
    }
    Ok(())
}

pub(super) fn make(
    state_dir: &Path,
    cwd: &Path,
    path: &Path,
    session: Option<&str>,
) -> Result<String, Error> {
    let place = Place::at(state_dir, cwd)?;
    if session.is_none() || place.tip().is_err() {
        place.fetch()?;
    }
    let _lock = place.lock()?;
    if session.is_some() && Folder::at(state_dir, path).is_ok_and(|made| made.is_ready()) {
        return Ok(format!("{} is ready.", path.display()));
    }
    set_hook(state_dir, &place.root, &place.own)?;
    let path = std::path::absolute(path)?;
    let name = path.to_str().ok_or("the folder's path is not UTF-8")?;
    let tip = place.tip()?;
    let persons = persons(&place.root)?;
    let deleted = made_for(&persons).find(|(_, folder, _)| *folder == path);
    let sent = deleted.and_then(|(git, ..)| fs::read_to_string(git.join(SENT)).ok());
    let (status, said) = git::network(
        &place.root,
        &[
            "worktree", "add", "--force", "--quiet", "--detach", name, &tip,
        ],
        soon(),
    )?;
    if !status.success() {
        return Err(format!("Git could not make the folder: {said}").into());
    }
    copy_included(&persons, &path)?;
    run(&path, &["update-ref", BASE, &tip])?;
    let folder = Folder::at(state_dir, &path)?;
    let git_goes_on_with_a_log_that_is_there = folder.git.join("logs/HEAD");
    fs::create_dir_all(folder.git.join("logs"))?;
    let log = File::options()
        .create(true)
        .append(true)
        .open(git_goes_on_with_a_log_that_is_there);
    log?;
    if let Some(session) = session {
        folder.note(SESSION, session)?;
    }
    if let Some(sent) = sent {
        folder.note(SENT, sent.trim_end())?;
    }
    folder.note(GIVEN, &tip)?;
    Ok(format!(
        "{name} is ready. Work there; a plain `git commit` finishes a piece."
    ))
}

pub(super) fn follow(state_dir: &Path, cwd: &Path) -> Result<(bool, String), Error> {
    let folder = Folder::at(state_dir, cwd)?;
    let turn = folder.place.turn()?;
    if folder.place.is_off() {
        let said = "langspan: the line is off: this commit stays here and does not go to main. Tell the person.";
        return Ok((false, said.into()));
    }
    fs::write(
        folder.git.join(FOLLOWED),
        head_log(&folder.git).len().to_string(),
    )?;
    folder.recover()?;
    let mut said = Vec::new();
    let given = folder.give(&turn.writer, &mut said)?;
    let moved = given && folder.move_to_line(&mut said)?;
    folder.tell_returned(given, &mut said)?;
    said.extend(folder.place.asks(&folder.git.to_string_lossy())?);
    said.extend(folder.place.stuck());
    Ok((moved, said.join("\n")))
}

pub(super) fn back(state_dir: &Path, cwd: &Path, id: &str) -> Result<String, Error> {
    let folder = Folder::at(state_dir, cwd)?;
    let _turn = folder.place.turn()?;
    folder.recover()?;
    folder.back(&folder.commit(id)?)
}

pub(super) fn settle(state_dir: &Path, cwd: &Path) -> Result<(), Error> {
    let folder = Folder::at(state_dir, cwd)?;
    let _lock = folder.place.lock()?;
    folder.recover()
}

pub(super) fn clear(state_dir: &Path, path: &Path) -> Result<bool, Error> {
    let folder = Folder::at(state_dir, path)?;
    if folder.place.is_called() {
        return Ok(false);
    }
    for cache in outside_git(path)?.0 {
        fs::remove_dir_all(cache)?;
    }
    let _lock = folder.place.lock()?;
    if folder.place.is_called() {
        return Ok(false);
    }
    let (_, others) = outside_git(path)?;
    if !folder.is_done()? || others && !folder.is_over(retention_days(state_dir))? {
        return Ok(false);
    }
    let name = path.to_str().ok_or("the folder's path is not UTF-8")?;
    let common = git::identity(path, soon())?.common_dir;
    let (status, _) = git::network(
        &common,
        &[
            "-c",
            "status.showUntrackedFiles=all",
            "worktree",
            "remove",
            name,
        ],
        soon(),
    )?;
    Ok(status.success())
}

pub(super) struct Folder {
    pub(super) place: Place,
    pub(super) root: PathBuf,
    pub(super) git: PathBuf,
    pub(super) made_by: Vec<(String, String)>,
}

impl Folder {
    fn at(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
        let place = Place::at(state_dir, cwd)?;
        let root = place.root.clone();
        let git = PathBuf::from(run(&root, &["rev-parse", "--absolute-git-dir"])?);
        if commit_at(&root, BASE).is_none() {
            return Err("this is not a folder that `langspan line folder` made".into());
        }
        Ok(Self {
            place,
            root,
            git,
            made_by: Vec::new(),
        })
    }

    fn is_ready(&self) -> bool {
        self.git.join(GIVEN).exists()
    }

    fn is_over(&self, retention_days: Option<u32>) -> Result<bool, Error> {
        let age = self
            .git
            .join(ENDED)
            .metadata()?
            .modified()?
            .elapsed()
            .unwrap_or_default();
        Ok(retention_days.is_some_and(|days| age >= DAY * days))
    }

    fn is_done(&self) -> Result<bool, Error> {
        let sent = self.sent();
        let off = self.off_the_line()?;
        let comes_back = |(id, _, _): &(String, _, _)| sent.iter().any(|(copy, _)| copy == id);
        Ok(self.busy().is_none()
            && !self.moves()
            && self.returned()?.is_empty()
            && !off.iter().any(comes_back)
            && self.chain()?.is_empty())
    }

    pub(super) fn commit(&self, name: &str) -> Result<String, Error> {
        commit_at(&self.root, name).ok_or_else(|| format!("there is no commit {name}").into())
    }

    fn not_on_main(&self) -> Result<String, Error> {
        let (head, base) = (self.commit("HEAD")?, self.commit(BASE)?);
        let mut ask = format!("{head}\n^{base}\n^{}\n", self.place.tip()?);
        for main in self.place.mains().chain(self.noted(GIVEN)) {
            ask += &format!("^{main}\n");
        }
        Ok(ask)
    }

    fn chain(&self) -> Result<Vec<(String, String)>, Error> {
        let (head, base) = (self.commit("HEAD")?, self.commit(BASE)?);
        let how = [
            "rev-list",
            "--first-parent",
            "--reverse",
            "--ignore-missing",
            "--stdin",
        ];
        let made = self.fed(&how, self.not_on_main()?, None)?;
        let Some(first) = made.lines().next() else {
            return Ok(Vec::new());
        };
        let shared = self.commit(&format!("{first}^"))?;
        let again = !is_ancestor(&self.root, &base, &head, soon())?
            && is_ancestor(&self.root, &shared, &base, soon())?
            && self.all_own(&shared, &base)?
            && self.same_files(&shared, &base, &head)?;
        let mut from = if again { base } else { shared };
        let made = made.lines().map(|commit| {
            let from = std::mem::replace(&mut from, commit.to_owned());
            (commit.to_owned(), from)
        });
        Ok(made.collect())
    }

    fn somebody_elses(&self) -> Result<Option<String>, Error> {
        let made = self.fed(
            &["rev-list", "--reverse", "--parents", "--stdin"],
            self.not_on_main()?,
            None,
        )?;
        if made.is_empty() {
            return Ok(None);
        }
        let own = self.made_here()?;
        let made = made
            .lines()
            .map(|one| one.split_once(' ').unwrap_or((one, "")));
        let (own, others): (Vec<_>, Vec<_>) = made.partition(|(id, _)| own.contains(*id));
        let Some((first, _)) = others.first() else {
            return Ok(None);
        };
        let no_merge = own.iter().filter(|(_, parents)| !parents.contains(' '));
        let own: Vec<_> = no_merge.map(|(id, _)| *id).collect();
        let format = "--format=%(refname:short)";
        let kinds = ["refs/heads", "refs/remotes"];
        let ask = [
            &["for-each-ref", format, "--contains", first],
            kinds.as_slice(),
        ]
        .concat();
        let has = run(&self.root, &ask)?;
        let place = has.lines().next().map_or(
            "is not in Git's log of what was made here".into(),
            |branch| format!("is on the branch {branch}"),
        );
        Ok(Some(format!(
            "langspan: {} {place}, and you did not make it here. LangSpan takes only your own commits to main, so nothing goes there from here; all is kept. To send yours alone, run `git checkout --detach {BASE}`, `git cherry-pick {}` and `langspan line follow`.",
            named(&self.root, first),
            if own.is_empty() {
                "COMMIT".into()
            } else {
                own.join(" ")
            },
        )))
    }

    /// Guards against accidents, not against an agent that writes the log itself.
    fn made_here(&self) -> Result<BTreeSet<String>, Error> {
        let log = String::from_utf8_lossy(&head_log(&self.git)).into_owned();
        let (mut own, mut rebased) = (BTreeSet::new(), BTreeSet::new());
        for line in log.lines() {
            let Some((ids, how)) = line.split_once('\t') else {
                continue;
            };
            let mut ids = ids.split(' ').map(str::to_owned);
            let (Some(old), Some(new)) = (ids.next(), ids.next()) else {
                continue;
            };
            let what = how.split([' ', ':']).next().unwrap_or_default();
            let is_new = match what {
                "commit" if how.starts_with("commit (amend)") => {
                    if rebased.contains(&old) {
                        rebased.insert(new);
                        continue;
                    }
                    own.contains(&old) || self.all_own(&format!("{old}^"), &old).unwrap_or(false)
                }
                "commit" => true,
                "cherry-pick" => how != "cherry-pick: fast-forward",
                "revert" | "am" => true,
                "merge" | "pull" if how.contains("Merge made by") => true,
                "rebase" | "pull" => {
                    rebased.insert(new);
                    continue;
                }
                _ => how.contains("langspan commit --"),
            };
            if is_new {
                own.insert(new);
            }
        }
        let git_would_take_head_for_none = own.is_empty();
        if !rebased.is_empty() && !git_would_take_head_for_none {
            let author = |ids: &BTreeSet<String>| {
                let how = ["log", "--no-walk=unsorted", "--ignore-missing", "--stdin"];
                let how = [how.as_slice(), &["--format=%H %at %ae"]].concat();
                self.fed(&how, ids.iter().map(|id| format!("{id}\n")).collect(), None)
            };
            let (known, again) = (author(&own)?, author(&rebased)?);
            let split = |one: &str| {
                one.split_once(' ')
                    .map(|(id, who)| (id.to_owned(), who.to_owned()))
            };
            let known: BTreeSet<_> = known
                .lines()
                .filter_map(split)
                .map(|(_, who)| who)
                .collect();
            let again = again.lines().filter_map(split);
            let again = again.filter(|(_, who)| known.contains(who));
            own.extend(again.map(|(id, _)| id));
        }
        Ok(own)
    }

    fn all_own(&self, from: &str, to: &str) -> Result<bool, Error> {
        let format = "--format=%H %(trailers:key=LangSpan-Piece,valueonly,separator=%x20)";
        let between = run(&self.root, &["log", format, &format!("{from}..{to}")])?;
        let sent = self.sent();
        let own = |id: &str| sent.iter().any(|(copy, own)| copy == id || own == id);
        Ok(between.lines().all(|ids| ids.split(' ').any(own)))
    }

    fn same_files(&self, from: &str, one: &str, two: &str) -> Result<bool, Error> {
        let files = |to| {
            run(
                &self.root,
                &["diff-tree", "-r", "-z", "--name-only", from, to],
            )
        };
        let (one, two) = (files(one)?, files(two)?);
        let two: BTreeSet<_> = two.split_terminator('\0').collect();
        Ok(one.split_terminator('\0').any(|file| two.contains(file)))
    }

    pub(super) fn note(&self, file: &str, line: &str) -> Result<(), Error> {
        let mut to = File::options();
        let mut to = to.create(true).append(true).open(self.git.join(file))?;
        Ok(writeln!(to, "{line}")?)
    }

    fn noted(&self, file: &str) -> Vec<String> {
        let noted = fs::read_to_string(self.git.join(file)).unwrap_or_default();
        noted.lines().map(str::to_owned).collect()
    }

    pub(super) fn sent(&self) -> Vec<(String, String)> {
        let sent = self.noted(SENT);
        let pair = |line: &String| line.split_once(' ').map(|(a, b)| (a.into(), b.into()));
        sent.iter().filter_map(pair).collect()
    }

    pub(super) fn busy(&self) -> Option<&'static str> {
        BUSY.into_iter().find(|name| self.git.join(name).exists())
    }

    fn returned(&self) -> Result<Vec<String>, Error> {
        let refs = run(&self.root, &["for-each-ref", "--format=%(refname)", BACK])?;
        let ids = refs.lines().filter_map(|name| name.strip_prefix(BACK));
        Ok(ids.map(str::to_owned).collect())
    }

    fn give(&self, writer: &LineWriter, said: &mut Vec<String>) -> Result<bool, Error> {
        if let Some(what) = self.busy() {
            said.push(format!("langspan: Git is in the middle of something here ({what}). What you commit goes to the line afterwards, with the next commit or `langspan line follow`."));
            return Ok(false);
        }
        if let Some(why) = self.somebody_elses()? {
            said.push(why);
            return Ok(false);
        }
        for (own, from) in self.chain()? {
            self.place.call()?;
            let piece = named(&self.root, &own);
            let why = match self.finish(writer, &own, &from)? {
                Answer::Landed(_) | Answer::Already(_) => {
                    run(&self.root, &["update-ref", BASE, &own])?;
                    self.note(GIVEN, &own)?;
                    for id in self.returned()? {
                        run(&self.root, &["update-ref", "-d", &format!("{BACK}{id}")])?;
                    }
                    self.place.call_again();
                    said.push(format!("langspan: {piece} is on the line."));
                    continue;
                }
                Answer::Clash(files) => {
                    let since = format!("{from}..{}", self.place.tip()?);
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

    pub(super) fn finish(
        &self,
        writer: &LineWriter,
        own: &str,
        from: &str,
    ) -> Result<Answer, Error> {
        let replaces = self.returned()?;
        let landed = |answer: &Answer| matches!(answer, Answer::Landed(_) | Answer::Already(_));
        let sent = self
            .sent()
            .into_iter()
            .rfind(|(copy, of)| of == own && copy != own);
        if let Some((commit, _)) = sent {
            self.notes_author(&commit, own)?;
            let answer = writer.finish(Piece {
                commit: commit.clone(),
                base: None,
                replaces: replaces.clone(),
            });
            if landed(&answer) {
                return Ok(answer);
            }
            line_authors::note_told(&self.place.own, &commit)?;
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
        self.note(SENT, &format!("{commit} {own}"))?;
        self.notes_author(&commit, own)?;
        let answer = writer.finish(Piece {
            commit: commit.clone(),
            base: direct.then(|| from.to_owned()),
            replaces,
        });
        if matches!(answer, Answer::Clash(_)) {
            line_authors::note_told(&self.place.own, &commit)?;
        }
        Ok(answer)
    }

    fn notes_author(&self, piece: &str, own: &str) -> Result<(), Error> {
        let made_by = self.made_by.iter().find(|(commit, _)| commit == own);
        let session = made_by.map(|(_, session)| session.clone());
        let sent = line_authors::Sent {
            piece: piece.into(),
            commit: own.into(),
            session: session.or_else(|| self.noted(SESSION).into_iter().next()),
            folder: self.root.canonicalize()?,
        };
        line_authors::note_sent(&self.place.own, &sent)
    }

    fn copy(&self, own: &str, tree: &str, parent: &str) -> Result<String, Error> {
        let text = git::output(&self.root, &["cat-file", "commit", own], soon(), 1 << 24)?;
        let text = String::from_utf8(text).map_err(|_| "the commit message is not UTF-8")?;
        let (head, message) = text.split_once("\n\n").unwrap_or((&text, ""));
        let kept = |line: &&str| !line.starts_with("tree ") && !line.starts_with("parent ");
        let head: Vec<_> = head.lines().filter(kept).collect();
        let head = head.join("\n");
        let text = format!("tree {tree}\nparent {parent}\n{head}\n\n{message}");
        self.fed(
            &["hash-object", "-t", "commit", "-w", "--stdin"],
            text,
            None,
        )
    }

    pub(super) fn merge(
        &self,
        base: &str,
        ours: &str,
        theirs: &str,
    ) -> Result<(String, Vec<String>), Error> {
        let base = format!("--merge-base={base}");
        let how = [
            "merge-tree",
            "--write-tree",
            "-z",
            "--name-only",
            "--no-messages",
        ];
        let ask = [MERGE_SETTINGS.as_slice(), &how, &[&base, ours, theirs]].concat();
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

    pub(super) fn off_the_line(&self) -> Result<Vec<(String, String, String)>, Error> {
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
                    gate_log::failure(&self.place.log_of(&id))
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
        let (head, tip) = (self.commit("HEAD")?, self.place.tip()?);
        let (chain, sent) = (self.chain()?, self.sent());
        if let Some(why) = self.somebody_elses()? {
            return Err(why.into());
        }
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
            let (tree, clash) = match piece.filter(|_| chain.is_empty()) {
                None => self.merge(chain.first().map_or(&head, |(_, from)| from), &tip, work)?,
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
}
