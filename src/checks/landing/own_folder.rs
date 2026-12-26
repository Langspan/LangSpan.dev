use super::clone;
use super::folder_move::killed_here;
use super::included::{checks_need_packages, copy_included};
use super::line::{LINE, Place, commit_at, is_busy, named, run, soon};
use crate::{
    Error,
    checks::integrate::is_ancestor,
    git::{
        self, MERGE_SETTINGS,
        agents::{self, Agents, BUSY, hidden},
        line_writer::{Answer, LineWriter, Piece},
    },
    ownership::line_authors,
    ownership::nothing_lost::{Safe, has_files, left, let_go, outside_git, put_back, save},
    ownership::own_folder::{
        BEGINS, ENDED, FAILED, FOLLOWED, GIVEN, LINE_SEEN, MADE_IN, PLAN, RETURNED, SESSION,
        SETTLED, STAYS, first_notice, head_log, line_now, local_only, own_place, retention_days,
        unfinished,
    },
    time::clock::UnixMs,
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const A_CALL_WAITS: Duration = Duration::from_millis(300);
const NAMED: usize = 5;
pub(super) const DAY: Duration = Duration::from_secs(24 * 60 * 60);
pub(super) fn make(
    state_dir: &Path,
    cwd: &Path,
    path: &Path,
    session: Option<&str>,
) -> Result<String, Error> {
    let place = Place::for_folder(state_dir, cwd)?;
    let made = make_in(&place, state_dir, path, session);
    let failed = path.with_extension(FAILED);
    let failed = place
        .own
        .join(failed.file_name().ok_or("a folder needs a name")?);
    match &made {
        Ok(_) if failed.exists() => fs::remove_file(failed)?,
        Err(why) if session.is_some() && !is_busy(why) => fs::write(failed, why.to_string())?,
        _ => {}
    }
    made
}

fn begins_with(place: &Place, name: &str, unsaved: &str, folder: &Path) -> Result<String, Error> {
    let names: Vec<_> = unsaved
        .split_terminator('\0')
        .filter_map(|one| one.get(3..))
        .collect();
    let (count, first) = (
        names.len(),
        names.iter().take(3).copied().collect::<Vec<_>>(),
    );
    let without = match count {
        0 => String::new(),
        _ => format!(
            ", without what is not committed in {}: {count} files, such as {}. What you wrote there stays there; write it again here",
            place.root.display(),
            crate::text::clean(&first.join(", "), usize::MAX)
        ),
    };
    let tip = crate::text::clean(name, 90);
    let checks = checks_need_packages(&place.root, folder)?.unwrap_or_default();
    Ok(format!("It began at {tip}{without}.{checks}"))
}

fn make_in(
    place: &Place,
    state_dir: &Path,
    path: &Path,
    session: Option<&str>,
) -> Result<String, Error> {
    if !place.local() && (session.is_none() || place.tip().is_err()) {
        place.fetch()?;
    }
    let _lock = place.folder_lock()?;
    let made = agents::of(path).ok().flatten();
    let is_ready = |made: &Agents| made.head().is_ok() && made.ours.join(GIVEN).exists();
    if session.is_some() && made.as_ref().is_some_and(is_ready) {
        return Ok(format!("{} is ready.", path.display()));
    }
    let begun = Instant::now();
    let path = std::path::absolute(path)?;
    let above = path.parent().ok_or("a folder needs a place")?;
    fs::create_dir_all(above)?;
    let path = above
        .canonicalize()?
        .join(path.file_name().ok_or("a folder needs a name")?);
    let making = hidden(&path).filter(|_| path.starts_with(&place.state_dir));
    let making = making.ok_or_else(|| {
        let all = place.state_dir.join(agents::FOLDERS);
        format!("a folder can only be two levels below {}", all.display())
    })?;
    let tip = place.tip()?;
    let ask = ["log", "-1", "--format=%T %h \"%s\" by %an", &tip];
    let said = run(&place.root, &ask)?;
    let (tree, name) = said.split_once(' ').ok_or("the line has no tree")?;
    let ours = agents::ours_of(&path).ok_or("a folder needs a place")?;
    if agents::folder_of(&ours).as_ref() != Some(&path) {
        return Err("only a folder of Codex can have a name that begins with codex-".into());
    }
    let mut again = String::new();
    if session.is_some() && ours.join(GIVEN).exists() {
        again = format!("Your folder {} was gone and is made again.", path.display());
    }
    if path.exists() && (session.is_none() || path.join(".git").symlink_metadata().is_ok()) {
        return Err(format!("{} is there already", path.display()).into());
    }
    let moved_away_with_work = ours.join(GIVEN).exists().then_some(&making);
    for (nth, there) in [&path].into_iter().chain(moved_away_with_work).enumerate() {
        if there.exists() && fs::remove_dir(there).is_err() {
            let now = UnixMs::now().as_millis();
            let aside = path.with_extension(format!("aside-{now}{nth}"));
            fs::rename(there, &aside)?;
            again += &format!(" What was there is in {}.", aside.display());
        }
    }
    let earlier = [GIVEN, SETTLED].map(|note| (note, fs::read(ours.join(note))));
    clone::clear_away(&making)?;
    fs::create_dir_all(&making)?;
    let status = [
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--no-renames",
        "-z",
    ];
    let person = &*place.root;
    let (made, unsaved) = std::thread::scope(|scope| {
        let unsaved = scope.spawn(|| run(person, &status).map_err(|why| why.to_string()));
        let made = clone::make((person, &place.common), &making, &path, (&tip, tree));
        (made, unsaved.join())
    });
    let ours = match made {
        Ok(made) => made.ours,
        Err(why) => {
            clone::clear_away(&making)?;
            return Err(why);
        }
    };
    let unsaved = unsaved.map_err(|_| "the look at the person's checkout was cut off")??;
    copy_included(&place.checkout, &making)?;
    let begins = begins_with(place, name, &unsaved, &making)?;
    fs::write(ours.join(BEGINS), &begins)?;
    let git = making.join(".git");
    let git_goes_on_with_a_log_that_is_there = git.join("logs/HEAD");
    fs::create_dir_all(git.join("logs"))?;
    let log = File::options()
        .create(true)
        .append(true)
        .open(git_goes_on_with_a_log_that_is_there);
    log?;
    if let Some(session) = session {
        fs::write(ours.join(SESSION), format!("{session}\n"))?;
    }
    for (note, earlier) in earlier {
        if let Ok(earlier) = earlier {
            fs::write(ours.join(note), earlier)?;
        }
    }
    let mut given = File::options()
        .create(true)
        .append(true)
        .open(ours.join(GIVEN))?;
    writeln!(given, "{tip}")?;
    drop(given);
    fs::write(ours.join(FOLLOWED), &tip)?;
    fs::write(ours.join(LINE_SEEN), line_now(&place.common))?;
    fs::rename(making, &path)?;
    fs::write(
        place.own.join(MADE_IN),
        begun.elapsed().as_millis().to_string(),
    )?;
    if !again.is_empty() {
        let folder = Folder::at(state_dir, &path)?;
        folder.says(&tip, &format!("langspan: {again} {begins}"))?;
    }
    let name = path.display();
    let finishes = match session {
        Some(_) => "a plain `git commit` finishes",
        None => "`git commit` and then `langspan line follow` finish",
    };
    Ok(format!("{name} is ready. Work there; {finishes} a piece."))
}

const UNTOLD: &str = "langspan-untold";

#[derive(Default)]
struct Said {
    all: Vec<String>,
    trouble: Vec<String>,
    is_tried_again: bool,
}

impl Said {
    fn push(&mut self, text: String) {
        self.all.push(text);
    }

    fn trouble(&mut self, text: String) {
        self.trouble.push(text.clone());
        self.all.push(text);
    }

    fn passes(&mut self, text: String) {
        self.is_tried_again = true;
        self.trouble(text);
    }

    fn first(&mut self, text: String) {
        self.all.insert(0, text);
    }
}

fn is_in_a_sandbox() -> bool {
    let sandbox = ["CODEX_SANDBOX", "CODEX_SANDBOX_NETWORK_DISABLED"];
    sandbox.iter().any(|name| std::env::var_os(name).is_some())
}

fn seen_from_a_sandbox(state_dir: &Path, cwd: &Path) -> Result<(bool, String), Error> {
    let own = agents::of(cwd)?.ok_or("not a folder of an agent")?;
    let head = own.head()?;
    let noted = |file| fs::read_to_string(own.ours.join(file)).unwrap_or_default();
    let line = own_place(
        &std::path::absolute(state_dir)?,
        &own.identity()?.common_dir,
    );
    let (goes, said) = if local_only(state_dir, &line) && noted(FOLLOWED) != head {
        (true, STAYS)
    } else if noted(FOLLOWED) != head {
        (
            true,
            "langspan: LangSpan puts this commit on the line by itself. You are told if it cannot.",
        )
    } else if noted(GIVEN).lines().last() == Some(&head) {
        (true, "langspan: this commit was given to the line.")
    } else {
        (
            false,
            "langspan: this commit is not on the line, and LangSpan does not try again. Do what you were told about it, then commit.",
        )
    };
    Ok((goes, said.into()))
}

pub(super) fn follow(
    state_dir: &Path,
    cwd: &Path,
    is_asked: bool,
) -> Result<(bool, String), Error> {
    if is_in_a_sandbox() {
        return seen_from_a_sandbox(state_dir, cwd);
    }
    let folder = Folder::found(state_dir, cwd)?;
    let agents = folder.agents()?;
    if let Err(why) = agents.follow(soon()) {
        folder.says_once_why_not(&why, is_asked)?;
        return Err(why.into());
    }
    let turn = folder.place.turn_with(folder.place.folder_lock()?)?;
    if unfinished::folder_note(&folder.place.own, &folder.root).exists()
        && matches!(
            crate::ownership::nothing_lost::unsaved_files(agents),
            Ok(false)
        )
    {
        unfinished::forget_folder(&folder.place.own, &folder.root);
    }
    let head = folder.commit("HEAD")?;
    if !is_asked && folder.noted(FOLLOWED).first() == Some(&head) {
        return Ok((true, String::new()));
    }
    let mut said = Said::default();
    let done = folder.goes_on(&turn.writer, is_asked, &mut said);
    let done = done.or_else(|why| match is_asked {
        true => Err(why),
        false => {
            said.passes(format!(
                "langspan: what you committed is not on the line: {why}. LangSpan tries again by itself."
            ));
            Ok(false)
        }
    })?;
    if done && folder.place.local() && (is_asked || first_notice(agents).is_some()) {
        said.first(STAYS.into());
    }
    let untold = folder.git.join(UNTOLD);
    let hears = if is_asked { &said.trouble } else { &said.all };
    let earlier = fs::read_to_string(&untold).unwrap_or_default();
    let hears = hears.join("\n");
    let earlier = earlier.lines().filter(|line| !hears.contains(line));
    let hears = earlier.chain(hears.lines()).collect::<Vec<_>>().join("\n");
    let is_heard = hears.is_empty() || folder.tells(&head, &hears);
    if !is_heard {
        fs::write(untold, hears + "\n")?;
    } else if untold.exists() {
        fs::remove_file(untold)?;
    }
    if said.is_tried_again {
        let _ = fs::remove_file(folder.git.join(FOLLOWED));
    } else if is_heard && folder.busy().is_none() {
        let now = folder.commit("HEAD")?;
        let has_only_moved = folder.base().is_ok_and(|given| given == now);
        fs::write(
            folder.git.join(FOLLOWED),
            if has_only_moved { now } else { head },
        )?;
    }
    Ok((done, said.all.join("\n")))
}

pub(super) fn back(state_dir: &Path, cwd: &Path, id: &str) -> Result<String, Error> {
    if is_in_a_sandbox() {
        return Err(format!("this sandbox allows no change to the line. Run `langspan line back {id}` in your folder as a command of its own: then LangSpan does it for you.").into());
    }
    let folder = Folder::at(state_dir, cwd)?;
    let _turn = folder.place.turn()?;
    folder.recover()?;
    folder.back(&folder.commit(id)?)
}

pub(super) fn settle(state_dir: &Path, cwd: &Path) -> Result<(), Error> {
    let folder = Folder::at(state_dir, cwd)?;
    let is_cut_off = || folder.git.join(PLAN).exists();
    let no_longer = Instant::now() + A_CALL_WAITS;
    let waits = || is_cut_off() || Instant::now() < no_longer;
    let Some(_lock) = folder.place.lock_while(waits)? else {
        return Ok(());
    };
    folder.place.is_whole()?;
    let line = line_now(&folder.place.common);
    folder.recover()?;
    let mut dirty = false;
    let news = folder.catches_up(&mut dirty);
    if is_cut_off() {
        return news.map(drop);
    }
    if !dirty {
        fs::write(folder.git.join(LINE_SEEN), line)?;
    }
    let news = news.unwrap_or_else(|why| format!("langspan: this folder stays as it is: {why}"));
    match news.is_empty() {
        true => Ok(()),
        false => folder.says(&folder.commit("HEAD")?, &news),
    }
}

pub(super) fn clear(
    state_dir: &Path,
    (path, session): (&Path, &str),
    goes: bool,
    task: &str,
) -> Result<bool, Error> {
    let person = agents::known_as(path)?.identity()?.common_dir;
    let person = person.parent().ok_or("a repository without a checkout")?;
    let place = Place::at(state_dir, person)?;
    if place.is_called() {
        return Ok(false);
    }
    let _lock = place.lock()?;
    let going = hidden(path).ok_or("the folder's path is not UTF-8")?;
    let gone = going.with_extension("gone");
    put_back(&going, path)?;
    let agents = agents::known_as(path)?;
    let owner = fs::read_to_string(agents.ours.join(SESSION))?;
    if owner.trim_end() != session {
        return Ok(false);
    }
    let mut others = false;
    if agents.is_there() {
        let (caches, ignored) = outside_git(&agents)?;
        for cache in caches {
            fs::remove_dir_all(cache)?;
        }
        others = ignored;
    }
    let days = retention_days(state_dir);
    let is_over = || -> Result<bool, Error> {
        let ended = agents.ours.join(ENDED).metadata()?.modified()?;
        let age = ended.elapsed().unwrap_or_default();
        Ok(days.is_some_and(|days| age >= DAY * days))
    };
    if !goes {
        return Ok(false);
    }
    let made_until_now = |agents: &Agents| (agents.head().ok(), head_log(agents));
    let before = made_until_now(&agents);
    let left = left(&agents, Safe::OnMain)?;
    if left.unsaved {
        unfinished::draft(&place.own, path, session, task)?;
    }
    if !left.unsaved || !agents.ours.join(ENDED).exists() {
        unfinished::forget_folder(&place.own, path);
    }
    if left.files || (others || !left.named.is_empty()) && !is_over()? {
        return Ok(false);
    }
    save(&agents, &[left.named, left.logged].concat())?;
    if agents.is_there() {
        clone::clear_away(&going)?;
        fs::create_dir_all(going.parent().ok_or("no parent")?)?;
        fs::rename(path, &going)?;
        let now = agents.at(&going);
        let has_more = has_files(&now).unwrap_or(true)
            || !others && outside_git(&now).map_or(true, |(_, others)| others);
        if made_until_now(&now) != before || has_more {
            fs::rename(&going, path)?;
            return Ok(false);
        }
        fs::rename(going, &gone)?;
        killed_here("gone");
    }
    clone::clear_away(&gone)?;
    let_go(&agents, days)?;
    Ok(true)
}

pub(super) fn listed(all: &[&str]) -> String {
    let more = all.len().saturating_sub(NAMED);
    let first = all.iter().take(NAMED).copied().collect::<Vec<_>>();
    let more = match more {
        0 => String::new(),
        _ => format!(" and {more} more"),
    };
    crate::text::clean(&first.join(", "), 200) + &more
}

pub(super) struct Change {
    pub(super) own: String,
    from: String,
    brought: Option<String>,
    holds: Vec<String>,
}

impl Change {
    fn whole(self, holds: Vec<String>) -> Self {
        let from = self.brought.clone().unwrap_or(self.from);
        Self {
            from,
            holds,
            ..self
        }
    }

    pub(super) fn is_whole(&self) -> bool {
        self.brought.as_ref() == Some(&self.from)
    }
}

pub(super) struct Folder {
    pub(super) place: Place,
    pub(super) root: PathBuf,
    pub(super) git: PathBuf,
    pub(super) agents: Option<Agents>,
    pub(super) made_by: Vec<(String, String)>,
}

impl Folder {
    fn at(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
        let folder = Self::found(state_dir, cwd)?;
        folder.agents()?.follow(soon())?;
        Ok(folder)
    }

    fn says_once_why_not(&self, why: &git::GitError, is_asked: bool) -> Result<(), Error> {
        let head = self.agents()?.head()?;
        let is_final = matches!(why, git::GitError::Invalid(_)) && !is_asked;
        let text = format!("langspan: what you committed is not on the line: {why}");
        if is_final && self.tells(&head, &text) {
            fs::write(self.git.join(FOLLOWED), head)?;
        }
        Ok(())
    }

    fn found(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
        let place = Place::for_folder(state_dir, cwd)?;
        let root = place.here.clone();
        let agents = agents::of(&root)?;
        let agents = agents.ok_or("this is not a folder that `langspan line folder` made")?;
        Ok(Self {
            place,
            root,
            git: agents.ours.clone(),
            agents: Some(agents),
            made_by: Vec::new(),
        })
    }

    pub(super) fn agents(&self) -> Result<&Agents, Error> {
        Ok(self.agents.as_ref().ok_or("not a folder of an agent")?)
    }

    fn goes_on(&self, writer: &LineWriter, is_asked: bool, said: &mut Said) -> Result<bool, Error> {
        if is_asked {
            self.recover()?;
        }
        let done = self.give(writer, said)?;
        if done && is_asked {
            let news = self.catches_up(&mut false)?;
            if !news.is_empty() {
                said.push(news);
            }
        }
        if self.place.local() && !self.place.has_remote_base() {
            return Ok(done);
        }
        let asks = self.place.asks(&self.git.to_string_lossy())?;
        for news in asks.into_iter().chain(self.place.stuck()) {
            said.trouble(news);
        }
        Ok(done)
    }

    fn tells(&self, head: &str, text: &str) -> bool {
        let to = line_authors::Sent {
            piece: head.into(),
            commit: head.into(),
            session: self.noted(SESSION).into_iter().next(),
            folder: self.root.clone(),
        };
        self.place.delivers(&to, &[head, text], text) == Some(true)
    }

    fn says(&self, head: &str, text: &str) -> Result<(), Error> {
        if !self.tells(head, text) {
            let mut untold = File::options()
                .create(true)
                .append(true)
                .open(self.git.join(UNTOLD))?;
            writeln!(untold, "{text}")?;
            let _ = fs::remove_file(self.git.join(FOLLOWED));
        }
        Ok(())
    }

    pub(super) fn commit(&self, name: &str) -> Result<String, Error> {
        let no_commit = || format!("there is no commit {name}");
        let Some(agents) = &self.agents else {
            return Ok(commit_at(&self.root, name).ok_or_else(no_commit)?);
        };
        Ok(agents.commit(name, soon())?.ok_or_else(no_commit)?)
    }

    fn base(&self) -> Result<String, Error> {
        Ok(self.noted(GIVEN).pop().ok_or("this folder is on no line")?)
    }

    fn not_on_main(&self, head: &str) -> Result<(String, String), Error> {
        let base = self.base()?;
        let mut ask = format!("{head}\n^{base}\n");
        for one in self.place.reached()?.into_iter().chain(self.noted(GIVEN)) {
            ask += &format!("^{one}\n");
        }
        let how = ["rev-list", "--reverse", "--parents", "--stdin"];
        let made = self.fed(&how, ask.clone(), None)?;
        Ok((ask, made))
    }

    fn chain(&self, ask: String) -> Result<Vec<Change>, Error> {
        let how = [
            "rev-list",
            "--first-parent",
            "--parents",
            "--reverse",
            "--ignore-missing",
            "--stdin",
        ];
        let made = self.fed(&how, ask, None)?;
        let mut chain = self.changes(&made)?;
        if let Some(first) = chain.first_mut().filter(|one| one.brought.is_none()) {
            let (head, base) = (self.commit("HEAD")?, self.base()?);
            let shared = &first.from;
            if *shared != base
                && !is_ancestor(&self.root, &base, &head, soon())?
                && is_ancestor(&self.root, shared, &base, soon())?
                && self.all_own(shared, &base)?
                && self.same_files(shared, &base, &head)?
            {
                first.from = base;
            }
        }
        Ok(chain)
    }

    pub(super) fn changes(&self, made: &str) -> Result<Vec<Change>, Error> {
        let mut chain: Vec<Change> = Vec::new();
        for line in made.lines() {
            let mut ids = line.split_ascii_whitespace();
            let own = ids.next().ok_or("missing commit")?;
            let parent = ids.next().ok_or_else(|| format!("{own:.10} has no commit before it here. If this clone was made with --depth, run `git fetch --unshallow`, then land it again"))?;
            let brought = match (ids.next(), ids.next()) {
                (Some(other), None) if self.is_landed_or_waits(other)? => Some(other.into()),
                _ => None,
            };
            chain.push(Change {
                own: own.into(),
                from: parent.into(),
                brought,
                holds: Vec::new(),
            });
        }
        Ok(chain)
    }

    pub(super) fn whole_changes(&self, made: &str) -> Result<Vec<Change>, Error> {
        let mut chain: Vec<Change> = Vec::new();
        for change in self.changes(made)? {
            if change.brought.is_none() {
                chain.push(change);
                continue;
            }
            let (mut kept, mut holds) = (Vec::new(), vec![change.from.clone()]);
            for earlier in chain {
                match is_ancestor(&self.root, &earlier.own, &change.from, soon())? {
                    true => holds.push(earlier.own),
                    false => kept.push(earlier),
                }
            }
            kept.push(change.whole(holds));
            chain = kept;
        }
        Ok(chain)
    }

    fn holds_unnamed(&self, change: &Change, tip: &str) -> Result<Option<String>, Error> {
        if self.agents.is_some() || !change.is_whole() {
            return Ok(None);
        }
        let Change { own, from, .. } = change;
        let (from, tip) = (format!("^{from}"), format!("^{tip}"));
        let ask = ["rev-list", "--reverse", "--no-merges", own, &from, &tip];
        let holds = run(&self.root, &ask)?;
        let named = self.place.asked_for.borrow();
        let unnamed: Vec<_> = holds
            .lines()
            .filter(|one| !named.iter().any(|name| name == one))
            .map(|one| format!("{one:.10}"))
            .collect();
        Ok((!unnamed.is_empty()).then(|| {
            let all = unnamed.join(" ");
            format!(
                "it also holds {all}. To land them too, name them: `langspan land {all} {own:.10}`"
            )
        }))
    }

    fn ends(&self) -> Result<impl Iterator<Item = String>, Error> {
        let main = commit_at(&self.place.root, &self.place.main);
        Ok([Some(self.place.tip()?), main].into_iter().flatten())
    }

    fn is_landed_or_waits(&self, id: &str) -> Result<bool, Error> {
        for at in self.ends()? {
            if is_ancestor(&self.root, id, &at, soon())? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn check_named_merge(&self, own: &str) -> Result<(), Error> {
        if self.agents.is_some() {
            let folder = Self::found(&self.place.state_dir, &self.root)?;
            let (_, made) = folder.not_on_main(own)?;
            if let Some(why) = folder.somebody_elses(&made)? {
                return Err(why.into());
            }
        }
        Ok(())
    }

    fn somebody_elses(&self, made: &str) -> Result<Option<String>, Error> {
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
        let own: Vec<_> = no_merge.map(|(id, _)| format!("{id:.10}")).collect();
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
            "langspan: {} {place}, and you did not make it here, so nothing goes to main from here; all is kept. To send yours alone, run `git checkout --detach {:.10}`, `git cherry-pick {}` and `langspan line follow`.",
            crate::text::clean(&named(&self.root, first), 90),
            self.base()?,
            if own.is_empty() {
                "COMMIT".into()
            } else {
                own.join(" ")
            },
        )))
    }

    fn made_here(&self) -> Result<BTreeSet<String>, Error> {
        let log = String::from_utf8_lossy(&head_log(self.agents()?)).into_owned();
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
        let sent = self.sent()?;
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

    pub(super) fn sent(&self) -> Result<Vec<(String, String)>, Error> {
        line_authors::sent_from(&self.place.own, &self.root)
    }

    pub(super) fn busy(&self) -> Option<&'static str> {
        BUSY.into_iter().find(|name| self.git.join(name).exists())
    }

    fn comes_back(&self, ids: impl IntoIterator<Item = String>) -> Result<(), Error> {
        let ids: Vec<_> = ids.into_iter().collect();
        Ok(fs::write(self.git.join(RETURNED), ids.join("\n"))?)
    }

    fn give(&self, writer: &LineWriter, said: &mut Said) -> Result<bool, Error> {
        if let Some(what) = self.busy() {
            said.push(format!("langspan: Git is in the middle of something here ({what}). What you commit goes to the line when that is over."));
            return Ok(false);
        }
        let head = self.commit("HEAD")?;
        let (mut ask, mut made) = self.not_on_main(&head)?;
        let mut others = self.somebody_elses(&made)?;
        if others.is_some() && !self.place.local() && self.place.fetch().is_ok() {
            (ask, made) = self.not_on_main(&head)?;
            others = self.somebody_elses(&made)?;
        }
        if let Some(why) = others {
            said.trouble(why);
            return Ok(false);
        }
        let mut chain = self.chain(ask)?.into_iter();
        let (mut resolved, mut clashed) = (None, Vec::new());
        while let Some(change) = resolved.take().or_else(|| chain.next()) {
            let Change { own, from, .. } = &change;
            self.place.call()?;
            let piece = crate::text::clean(&named(&self.root, own), 90);
            let mut passes = false;
            let why = match self.finish(writer, &change)? {
                Answer::Landed(_) | Answer::Already(_) => {
                    let _ = self.place.call();
                    self.note(GIVEN, own)?;
                    for id in self.noted(RETURNED) {
                        self.note(SETTLED, &id)?;
                    }
                    self.comes_back([])?;
                    said.push(format!("langspan: {piece} is on the line."));
                    continue;
                }
                Answer::Clash(files) => {
                    clashed.push(own.clone());
                    if let Some(merge) = chain.find(|one| one.brought.is_some()) {
                        resolved = Some(merge.whole(clashed.clone()));
                        continue;
                    }
                    let since = format!("{from}..{}", self.place.tip()?);
                    let mut ask = vec!["log", "-1", "--format=%H", &since, "--"];
                    ask.extend(files.iter().map(String::as_str));
                    let other = run(&self.root, &ask).unwrap_or_default();
                    let other = other
                        .lines()
                        .next()
                        .map(|other| crate::text::clean(&named(&self.root, other), 90));
                    format!(
                        "clashes with {} in {}. To settle it, run `langspan line back {own}`: it puts both sides into the files. Repair them and commit again.",
                        other.as_deref().unwrap_or("the line"),
                        files.join(", ")
                    )
                }
                Answer::Refused(why) => format!("cannot go on the line: {why}."),
                Answer::NotNow(why) => {
                    passes = true;
                    format!("is not on the line now: {why}. LangSpan tries again by itself.")
                }
                Answer::MainGaveUp => "was taken off main by somebody.".into(),
            };
            let why = format!(
                "langspan: {piece} {why} The commit is kept, and this folder stays as it is."
            );
            match passes {
                true => said.passes(why),
                false => said.trouble(why),
            }
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) fn finish(&self, writer: &LineWriter, change: &Change) -> Result<Answer, Error> {
        let Change { own, from, .. } = change;
        let mut replaces = self.noted(RETURNED);
        replaces.extend(change.holds.iter().cloned());
        let landed = |answer: &Answer| matches!(answer, Answer::Landed(_) | Answer::Already(_));
        let sent = self
            .sent()?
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
        let ends = change.brought.as_ref().map(|_| self.ends()).transpose()?;
        for at in ends.into_iter().flatten() {
            let (tree, clash) = self.merge(&self.place.root, from, &at, own)?;
            let now = run(&self.place.root, &["rev-parse", &format!("{at}^{{tree}}")])?;
            if clash.is_empty() && tree == now {
                return Ok(Answer::Already(at));
            }
        }
        if let Some(why) = self.holds_unnamed(change, &tip)? {
            return Ok(Answer::Refused(why));
        }
        let direct = is_ancestor(&self.root, from, &tip, soon())?;
        let commit = if direct {
            own.to_owned()
        } else {
            let (tree, clash) = self.merge(&self.place.root, from, &tip, own)?;
            if !clash.is_empty() {
                return Ok(Answer::Clash(clash));
            }
            self.copy(own, &tree, &tip)?
        };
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
        let how = ["hash-object", "-t", "commit", "-w", "--stdin"];
        clone::fed(&self.place.root, &how, text)
    }

    pub(super) fn merge(
        &self,
        at: &Path,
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
        let (status, output, errors) = git::run_with_errors(at, &ask, &[], soon(), 1 << 24)?;
        let output = String::from_utf8(output)?;
        let mut fields = output.split_terminator('\0').map(str::to_owned);
        match (status.code(), fields.next()) {
            (Some(0 | 1), Some(tree)) => Ok((tree, fields.collect())),
            _ => Err(format!("git merge-tree failed: {}", git::said(&errors)).into()),
        }
    }

    fn changed(&self, head: &str, to: &str) -> Result<Vec<String>, Error> {
        let how = ["diff-tree", "-r", "-z", "--name-only"];
        let all = ["--ignore-submodules=none", head, to];
        let said = run(&self.root, &[how.as_slice(), &all].concat())?;
        Ok(said.split_terminator('\0').map(str::to_owned).collect())
    }

    fn unfinished(&self) -> Result<BTreeSet<String>, Error> {
        let ask = [
            "status",
            "--porcelain",
            "--no-renames",
            "--untracked-files=no",
            "-z",
        ];
        let open = run(&self.root, &ask)?;
        let open = open.split_terminator('\0').filter_map(|one| one.get(3..));
        Ok(open.map(str::to_owned).collect())
    }

    fn catches_up(&self, dirty: &mut bool) -> Result<String, Error> {
        let tip = self.sees_main()?;
        let head = self.commit("HEAD")?;
        let is_all_given = self.base()? == head;
        if head == tip || !is_all_given {
            return Ok(String::new());
        }
        let changed = self.changed(&head, &tip)?;
        if changed.is_empty() {
            self.moves_only_head(&head, &tip)?;
            return Ok(String::new());
        }
        let open = self.unfinished()?;
        let theirs = changed.iter().map(String::as_str);
        if open.is_empty() {
            if let Some(why) = self.shift(&head, &tip, &tip)? {
                return Ok(format!(
                    "langspan: main has moved on, but {why}. Commit it, or give it another name, and this folder follows. Until then your commits are merged with it."
                ));
            }
            let theirs = listed(&theirs.collect::<Vec<_>>());
            return Ok(format!(
                "langspan: this folder now stands on {tip:.10} of the line. Others changed {theirs}."
            ));
        }
        *dirty = true;
        let both: Vec<_> = theirs.filter(|one| open.contains(*one)).collect();
        let both = match both.is_empty() {
            true => String::new(),
            false => format!(" Others changed files you have open: {}.", listed(&both)),
        };
        Ok(format!(
            "langspan: main has moved on. This folder follows when nothing in it is unfinished; until then your commits are merged with it.{both}"
        ))
    }

    pub(super) fn off_the_line(&self) -> Result<Vec<(String, String, String)>, Error> {
        if commit_at(&self.place.root, &format!("{LINE}^3")).is_none() {
            return Ok(Vec::new());
        }
        let list = run(
            &self.place.root,
            &["log", "-1", "--format=%B", &format!("{LINE}^3")],
        )?;
        let read = |line: &str| {
            let mut words = line.splitn(3, ' ').map(str::to_owned);
            Some((words.next()?, words.next()?, words.next()?))
        };
        let list = list.lines().filter_map(read);
        Ok(list.filter(|(_, _, why)| why != "main has it").collect())
    }

    fn back(&self, id: &str) -> Result<String, Error> {
        let (head, tip) = (self.commit("HEAD")?, self.place.tip()?);
        let (ask, made) = self.not_on_main(&head)?;
        if let Some(why) = self.somebody_elses(&made)? {
            return Err(why.into());
        }
        let (chain, sent) = (self.chain(ask)?, self.sent()?);
        let mut ids = BTreeSet::new();
        let off = self.off_the_line()?;
        let on_line = "--format=%(trailers:key=LangSpan-Piece,valueonly)";
        let on_line = run(&self.root, &["log", "-1", on_line, id])?;
        let piece = off.iter().find(|(one, _, _)| {
            one == id || sent.iter().any(|(copy, own)| copy == one && own == id)
        });
        let piece = piece.or_else(|| off.iter().find(|(one, _, _)| *one == on_line));
        if !chain.is_empty() {
            if !chain.iter().any(|one| one.own == id) {
                return Err(
                    "this folder has a commit that is not on the line: settle that one first"
                        .into(),
                );
            }
            for Change { own, .. } in &chain {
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
        let (base, lines) = match (chain.first(), piece) {
            (None, Some((_, commit, _))) => (format!("{commit}^"), commit),
            (first, _) => (first.map_or(&head, |one| &one.from).clone(), &head),
        };
        let (tree, both) = self.merge(&self.root, &base, &tip, lines)?;
        let open = self.unfinished()?;
        if !open.is_empty() {
            let open: Vec<_> = open.iter().map(String::as_str).collect();
            let open = listed(&open);
            return Err(format!("commit what is unfinished here first ({open}), then run this again. Nothing was changed.").into());
        }
        for id in &ids {
            self.hold(&format!("made/{id}"), id)?;
        }
        let earlier = self.noted(RETURNED);
        self.comes_back(earlier.iter().cloned().chain(ids.iter().cloned()))?;
        let moved = self.shift(&head, &tip, &tree);
        if let Some(why) = moved.unwrap_or_else(|why| Some(why.to_string())) {
            self.comes_back(earlier)?;
            return Err(format!("this folder stays as it is: {why}").into());
        }
        for id in ids {
            if off.iter().any(|(piece, ..)| piece == &id)
                && let Err(why) = unfinished::returned(&self.place.own, &id)
            {
                crate::ownership::own_folder::warn("refusal_not_cleared", &self.root, &why);
            }
        }
        let clash = match both.is_empty() {
            true => String::new(),
            false => format!(" Both sides are in {}: repair that first.", both.join(", ")),
        };
        Ok(format!(
            "The lines of {} are unfinished work here again, on {tip:.10} of the line.{clash} Then commit. The files as they were: {head}.",
            named(&self.root, id),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_pieces_on_the_line_do_not_push_out_what_the_person_must_hear() {
        let mut said = Said::default();
        for piece in ["a", "b", "c", "d", "e"] {
            said.push(format!("langspan: {} is on the line.", piece.repeat(90)));
        }
        said.first(STAYS.into());
        let heard = crate::text::clean(&said.all.join("\n"), 400);
        assert!(heard.contains("langspan line land"), "{heard}");
    }
}
