use super::authors::REFUSAL_TOLD;
use super::clone::fed;
use super::consent::{Agreed, main_checkout};
use super::found_check;
use super::held::Held;
use super::included::{commit_checks_left_out, copy_included};
use super::own_folder::{back, follow, make, settle};
use super::{GIT_BUDGET, checkout, disk::has_room, gate_log};
use crate::{
    Error,
    checks::integrate::{FetchError, NOTED, Ran, is_ancestor, push_candidate, remote_tip},
    fs::local,
    git::{
        self,
        landing_policy::{CONFIG_PATH, Policy},
        line_writer::{LineWriter, Remade},
        oid::Oid,
    },
    ownership::own_folder::{
        CALLED, HELD, LANDS, LINE_LOCK, NOT_ON, OFF, ON, STARTING, YES, a_start_is_at_work,
        folders_of, has_agreed, is_off, is_off_everywhere, local_only, made_for, own_place,
        retention_days, says_it_starts, switch_everywhere,
    },
    ownership::{line_authors::tidy, nothing_lost::unfinished, worktree::push_hook},
    process::{
        bounded::{poll_until, wait_for_deadline},
        group::{end_noted, noted},
    },
};
use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub(super) const LINE: &str = "refs/langspan/line";
pub(super) const LINE_TIP: &str = "refs/langspan/line^1";
const TURN: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(20);
const WATCH: Duration = Duration::from_secs(1);
const WATCH_AT_MOST: Duration = Duration::from_secs(60);
const STARTS_FOR: Duration = Duration::from_secs(60 * 60);
const STARTS_AGAIN_IN: Duration = Duration::from_secs(10);
const TIMES_A_FAILED_ROUND: u32 = 5;
const STOPPED: [i32; 2] = [128 + 9, 128 + 15];
pub(super) const LAND_AS_LONG_AS: [&str; 3] = ["line", "land", "waiting"];
pub(super) const CHECK: &str = "check.process";
const LOCK: &str = "land.lock";
const UNSIGNED: &str = "unsigned";
pub(super) const REFUSED: &str = "refused";
const STUCK: &str = "stuck";
const NOT_TOLD: &str = "an author could not be told how a piece ended: the next lander tells them";
const ASKED: &str = "asked";
const ASKS_AGAIN: Duration = Duration::from_secs(60 * 60);
const LISTED: usize = 64 << 20;

pub(super) struct Place {
    pub(super) state_dir: PathBuf,
    pub(super) root: PathBuf,
    pub(super) here: PathBuf,
    pub(super) checkout: PathBuf,
    pub(super) common: PathBuf,
    pub(super) own: PathBuf,
    pub(super) remote: String,
    pub(super) onto: String,
    main: String,
    was_on: bool,
    pub(super) asked_for: RefCell<Vec<String>>,
    pub(super) is_all_told: Cell<bool>,
}

pub(super) struct Turn {
    pub(super) writer: LineWriter,
    _lock: File,
}

pub(super) fn soon() -> Instant {
    Instant::now() + GIT_BUDGET
}

pub(super) fn run(at: &Path, args: &[&str]) -> Result<String, Error> {
    let plain = [&["-c", "log.showSignature=false"], args].concat();
    let (status, output, errors) = git::run_with_errors(at, &plain, &[], soon(), LISTED)?;
    if !status.success() {
        let what = args.first().copied().unwrap_or_default();
        return Err(format!("git {what} failed: {}", git::said(&errors)).into());
    }
    Ok(String::from_utf8(output)?.trim_end().to_owned())
}

pub(super) fn commit_at(at: &Path, name: &str) -> Option<String> {
    let name = format!("{name}^{{commit}}");
    run(at, &["rev-parse", "--verify", "--quiet", &name]).ok()
}

pub(super) fn commits_at(at: &Path, names: &[&str]) -> Result<Vec<Option<String>>, Error> {
    let ask = names.iter().map(|name| format!("{name}^{{commit}}\n"));
    let said = fed(
        at,
        &["cat-file", "--batch-check=%(objectname)"],
        ask.collect(),
    )?;
    let ids: Vec<_> = said
        .lines()
        .map(|id| Oid::is_valid(id).then(|| id.to_owned()))
        .collect();
    if ids.len() != names.len() {
        return Err("Git did not answer for every commit".into());
    }
    Ok(ids)
}

pub(super) fn named(at: &Path, commit: &str) -> String {
    let ask = ["log", "-1", "--format=%h \"%s\" by %an", commit];
    let named = run(at, &ask).unwrap_or_else(|_| commit.to_owned());
    crate::text::clean(&named, 200)
}

pub(super) fn from_head(root: &Path) -> Result<(String, String), Error> {
    match Policy::find(root, "HEAD", soon())? {
        Some(config) => Ok((config.remote, config.onto)),
        None => found_check::target_the_remote_names(root),
    }
}

pub(super) fn saved(own: &Path) -> Option<(String, String)> {
    let saved = std::fs::read_to_string(own.join(LANDS)).ok()?;
    let (remote, onto) = saved.split_once('\n')?;
    Some((remote.into(), onto.into()))
}

impl Place {
    pub(super) fn at(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
        Self::with(state_dir, cwd, |own, root| {
            let on = own.join(ON).exists() || !found_check::has(root, "HEAD", CONFIG_PATH);
            let saved = on.then(|| saved(own)).flatten();
            saved.map_or_else(|| from_head(root), Ok)
        })
    }

    pub(super) fn for_folder(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
        let mut place = Self::at(state_dir, cwd)?;
        if place.local() {
            place.main = format!("refs/heads/{}", place.onto);
        }
        Ok(place)
    }

    fn remote_base(&self) -> Option<String> {
        let name = format!("refs/langspan/land/{}/{}", self.remote, self.onto);
        commit_at(&self.root, &name)
    }

    pub(super) fn has_remote_base(&self) -> bool {
        !self.is_off() && !self.own.join(NOT_ON).exists() && self.remote_base().is_some()
    }

    pub(super) fn local(&self) -> bool {
        local_only(&self.state_dir, &self.own)
    }

    fn with(
        state_dir: &Path,
        cwd: &Path,
        lands: impl FnOnce(&Path, &Path) -> Result<(String, String), Error>,
    ) -> Result<Self, Error> {
        let place = Self::seen(state_dir, cwd, lands)?;
        local::private_directory(&place.own)?;
        Ok(place)
    }

    pub(super) fn seen(
        state_dir: &Path,
        cwd: &Path,
        lands: impl FnOnce(&Path, &Path) -> Result<(String, String), Error>,
    ) -> Result<Self, Error> {
        let found = git::identity(cwd, soon())?;
        let state_dir = std::path::absolute(state_dir)?;
        let own = own_place(&state_dir, &found.common_dir);
        let git = found.root.join(".git");
        let is_clone = git.is_dir() && git != found.common_dir;
        let persons = found.common_dir.parent().filter(|_| is_clone);
        let root = persons.unwrap_or(&found.root);
        let (remote, onto) = lands(&own, root)?;
        Ok(Self {
            was_on: own.join(ON).exists() && !is_off(&state_dir, &own),
            state_dir,
            checkout: main_checkout(root, &found.common_dir),
            root: root.to_owned(),
            here: found.root,
            main: format!("refs/langspan/land/{remote}/{onto}"),
            remote,
            onto,
            own,
            common: found.common_dir,
            asked_for: RefCell::default(),
            is_all_told: Cell::new(true),
        })
    }

    fn signs(&self, unsigned: bool) -> Result<&'static str, Error> {
        let note = self.own.join(UNSIGNED);
        let tried = self.writer(&self.main)?.unsigned(false).try_to_sign();
        match tried {
            None => {}
            Some(Ok(())) if !unsigned => {}
            Some(_) if unsigned => {
                std::fs::write(note, "")?;
                return Ok("\nWhat goes to main through the line is not signed, as you asked.");
            }
            Some(tried) => {
                let why = tried.err().unwrap_or_default();
                return Err(format!("your commits are signed (commit.gpgsign), and LangSpan could not sign one without asking you: {why}. Load the key into its agent and try again. Or run `langspan line on unsigned`: what goes to main through the line is then not signed.").into());
            }
        }
        if note.exists() {
            std::fs::remove_file(note)?;
        }
        Ok("")
    }

    fn waits_for(&self, main: &str) -> Result<String, Error> {
        if commit_at(&self.root, LINE).is_none() {
            return Ok(String::new());
        }
        let range = format!("{main}..{LINE}^1");
        let how = ["log", "--first-parent", "--reverse", "--format=%h \"%s\""];
        let waits = run(&self.root, &[how.as_slice(), &[&range]].concat())?;
        let waits: Vec<_> = waits
            .lines()
            .map(|one| crate::text::clean(one, 200))
            .collect();
        Ok(waits.join(", "))
    }

    /// The line of the old target keeps a name, so that no piece that was taken off is lost.
    fn leaves_nothing_behind(&self) -> Result<(), Error> {
        let Some((remote, onto)) = saved(&self.own) else {
            return Ok(());
        };
        if (&remote, &onto) == (&self.remote, &self.onto) {
            return Ok(());
        }
        let old = format!("refs/langspan/land/{remote}/{onto}");
        let fetched = commit_at(&self.root, &old);
        let branch = format!("refs/heads/{onto}");
        let waits = self.waits_for(fetched.as_deref().unwrap_or(&branch))?;
        if fetched.is_none() && !waits.is_empty() {
            return Err(format!("Pieces still wait on {onto}: {waits}. Run `langspan line land` on {onto} before switching targets.").into());
        }
        if !waits.is_empty() {
            return Err(format!("pieces on the line still wait for {onto} of {remote}, and the branch you have checked out lands on {} of {}: {waits}. Check out a branch that lands on {onto} and run `langspan line on` there first.", self.onto, self.remote).into());
        }
        if let Some(line) = commit_at(&self.root, LINE) {
            let kept = format!("refs/langspan/line-before/{line}");
            run(&self.root, &["update-ref", &kept, &line])?;
            run(&self.root, &["update-ref", "-d", LINE, &line])?;
        }
        Ok(())
    }

    pub(super) fn stuck(&self) -> Option<String> {
        let read = |file| std::fs::read_to_string(self.own.join(file)).ok();
        let stuck = || read(STUCK).map(|why| format!("nothing lands now: {why}"));
        let why = crate::text::clean(&read(REFUSED).or_else(stuck)?, 400);
        Some(format!("langspan: {why} Tell the person."))
    }

    /// For each reason once in an hour at most, and once for each folder.
    pub(super) fn asks(&self, by: &str) -> Result<Option<String>, Error> {
        let Some(main) = self.remote_base() else {
            return Ok(None);
        };
        let asked = self.own.join(ASKED);
        let why = self.agreed(&main, &[LINE_TIP])?.err().map(|why| why.says());
        let Some(why) = why else {
            if asked.exists() {
                std::fs::remove_file(asked)?;
            }
            return Ok(None);
        };
        let reason = format!("{}\n", crate::text::literal(&why));
        let earlier = std::fs::read_to_string(&asked).unwrap_or_default();
        let known = earlier.strip_prefix(&reason);
        let age = asked
            .metadata()
            .ok()
            .and_then(|note| note.modified().ok()?.elapsed().ok());
        let is_told = |known: &str| {
            known.lines().any(|one| one == by) || age.is_some_and(|age| age < ASKS_AGAIN)
        };
        if known.is_some_and(is_told) {
            return Ok(None);
        }
        let known = known.unwrap_or_default();
        std::fs::write(asked, format!("{reason}{known}{by}\n"))?;
        Ok(Some(format!("langspan: your piece waits: {why}")))
    }

    pub(super) fn is_off(&self) -> bool {
        let target = saved(&self.own);
        let here = (self.remote.clone(), self.onto.clone());
        !self.own.join(ON).exists()
            || is_off(&self.state_dir, &self.own)
            || target.is_some_and(|target| target != here)
    }

    pub(super) fn fetch(&self) -> Result<String, Error> {
        remote_tip(&self.checkout, &self.remote, &self.onto, soon())
    }

    pub(super) fn lock_while(&self, waits: impl Fn() -> bool) -> Result<Option<File>, Error> {
        let lock = local::private_file(&self.own.join(LINE_LOCK), true)?;
        let ours = || match lock.try_lock() {
            Ok(()) => Ok(Some(true)),
            Err(_) => Ok((!waits()).then_some(false)),
        };
        let ours = poll_until(Instant::now() + TURN, POLL, ours)?;
        Ok((ours == Some(true)).then_some(lock))
    }

    pub(super) fn lock(&self) -> Result<File, Error> {
        self.lock_while(|| true)?
            .ok_or_else(|| busy("others are using the line"))
    }

    pub(super) fn turn(&self) -> Result<Turn, Error> {
        self.turn_with(self.lock()?)
    }

    pub(super) fn turn_with(&self, lock: File) -> Result<Turn, Error> {
        Ok(Turn {
            writer: self.writer(&self.main)?,
            _lock: lock,
        })
    }

    fn writer(&self, main: &str) -> Result<LineWriter, Error> {
        let writer = LineWriter::open(&self.root, main, &self.own.join("writer"))?;
        let unsigned = self.own.join(UNSIGNED).exists();
        Ok(writer
            .programs(local::programs_of(&self.state_dir)?)
            .unsigned(unsigned))
    }

    pub(super) fn folder_lock(&self) -> Result<File, Error> {
        let lock = self.has_its_line()?;
        let is_same =
            saved(&self.own).is_none_or(|to| to == (self.remote.clone(), self.onto.clone()));
        if !is_same || self.local() != self.main.starts_with("refs/heads/") {
            return Err(busy("landing was switched just now"));
        }
        if self.local()
            && let Some(tip) = commit_at(&self.root, LINE_TIP)
            && let Some(head) = commit_at(&self.root, &format!("refs/heads/{}", self.onto))
            && head != tip
            && is_ancestor(&self.root, &tip, &head, soon())?
        {
            self.writer(&head)?
                .remake_all()
                .map_err(|why| format!("the line stays as it was: {why:?}"))?;
        }
        Ok(lock)
    }

    pub(super) fn tip(&self) -> Result<String, Error> {
        commit_at(&self.root, LINE_TIP)
            .or_else(|| commit_at(&self.root, &self.main))
            .ok_or_else(|| format!("there is no {} yet", self.main).into())
    }

    fn seen_main(&self) -> String {
        format!("refs/remotes/{}/{}", self.remote, self.onto)
    }

    pub(super) fn mains(&self) -> Result<Vec<String>, Error> {
        let known = commits_at(&self.root, &[&self.main, &self.seen_main()])?;
        Ok(known.into_iter().flatten().collect())
    }

    pub(super) fn reached(&self) -> Result<Vec<String>, Error> {
        let names = [LINE_TIP, &self.main, &self.seen_main()];
        let known: Vec<_> = commits_at(&self.root, &names)?
            .into_iter()
            .flatten()
            .collect();
        if known.is_empty() {
            return Err(format!("there is no {} yet", self.main).into());
        }
        Ok(known)
    }

    pub(super) fn log_of(&self, piece: &str) -> PathBuf {
        self.own.join(format!("{piece}.log"))
    }

    fn rests(&self, may: impl FnOnce() -> bool) -> bool {
        let Ok(_lock) = self.lock() else {
            return false;
        };
        let rests = may();
        if rests {
            let _ = std::fs::remove_file(self.own.join(CALLED));
        }
        rests
    }

    pub(super) fn rests_if_all_is_done(&self) {
        let nothing_waits = || self.waits_for(&self.main).is_ok_and(|all| all.is_empty());
        if self.is_all_told.get() {
            self.rests(nothing_waits);
        }
    }

    pub(super) fn call(&self) -> Result<(), Error> {
        if self.local() {
            return Ok(());
        }
        Ok(crate::ownership::own_folder::call(
            &self.state_dir,
            &self.own,
        )?)
    }

    pub(super) fn is_called(&self) -> bool {
        self.called().is_some()
    }

    fn called(&self) -> Option<SystemTime> {
        self.own.join(CALLED).metadata().ok()?.modified().ok()
    }

    fn check(&self, (agreed, main): (&Agreed, &str), commit: &str) -> Result<Checked, Error> {
        if self.was_on && self.is_off() {
            return Err("the line is off: nothing is checked".into());
        }
        has_room(&self.own)?;
        let (config, from) = agreed.check();
        let by = (config, from, main);
        let log = self.own.join("check.log");
        let limit = Duration::from_secs(config.timeout_s);
        let process = self.own.join(CHECK);
        let env = [(NOTED, process.as_path())];
        let log = local::private_file(&log, true)?;
        log.set_len(0)?;
        let mut left = String::new();
        let run = |dir: &Path| {
            copy_included(&self.checkout, dir)?;
            let ran = checkout::run_policy(dir, by, &config.gate, limit, &log, &env)?;
            if ran == Ran::Exited(0) {
                left = checkout::left(&self.own, dir)
                    .unwrap_or_else(|why| format!(". What it left was not looked at: {why}"));
            }
            Ok(ran)
        };
        match checkout::run(&self.own, &self.root, commit, run) {
            Ok(Ran::Exited(0)) => Ok(Checked::Passed(Passed(commit.to_owned(), left))),
            Ok(Ran::Exited(code)) if !STOPPED.contains(&code) => Ok(Checked::Failed),
            Err(why) => {
                has_room(&self.own)?;
                Ok(Checked::NoResult(why.to_string()))
            }
            Ok(_) => {
                let limit = limit.as_secs();
                let why = format!("the check gave no result: it was killed or took over {limit} s");
                Ok(Checked::NoResult(why))
            }
        }
    }

    fn push(
        &self,
        main: &str,
        Passed(commit, _): Passed,
        agreed: &Agreed,
    ) -> Result<Option<String>, Error> {
        if self.was_on && self.is_off() {
            return Err("the line is off: nothing is pushed".into());
        }
        let _ = std::fs::remove_file(self.own.join(STUCK));
        let (remote, onto) = (&self.remote, &self.onto);
        let no_hook_file = push_hook::is_only_ours(&self.root, soon());
        let address = agreed.still(self)?;
        let to = (&**remote, &*address, &**onto);
        let why = match push_candidate(&self.root, to, (main, &commit), no_hook_file, soon()) {
            Ok(None) => None,
            Ok(Some(refusal)) if refusal.stale() => return Ok(None),
            Ok(Some(refusal)) if !refusal.is_final() => Some(refusal.cause.into()),
            Err(why) => Some(why),
            Ok(Some(refusal)) => {
                let why = format!(
                    "{onto} on {remote} takes no pushes from here: it is protected, needs a pull request, or you may not write there. If it takes only pull requests, push the commits to a branch of their own and open one with `gh pr create`. The pieces are kept, and nothing is tried again until you run `langspan line on` again. {}",
                    refusal.cause
                );
                std::fs::write(self.own.join(REFUSED), &why)?;
                return Err(why.into());
            }
        };
        if let Some(why) = why
            && !self.has_landed(&commit)
        {
            return Err(why);
        }
        let seen = self.seen_main();
        let seen = commit_at(&self.root, &seen).map(|_| seen);
        let both = [Some(self.main.clone()), seen].into_iter().flatten();
        let moves = both
            .map(|name| format!("update {name} {commit}\n"))
            .collect();
        fed(&self.root, &["update-ref", "--stdin"], moves)?;
        Ok(Some(commit))
    }

    fn has_landed(&self, commit: &str) -> bool {
        self.fetch()
            .and_then(|main| Ok(is_ancestor(&self.root, commit, &main, soon())?))
            .unwrap_or(false)
    }
}

pub(super) fn first_error(log: &Path) -> String {
    let lines = gate_log::failure_lines(log);
    let first = lines.into_iter().next().unwrap_or_default();
    format!("{:?}", crate::text::truncate(&first, 80))
}

struct Passed(String, String);

enum Checked {
    Passed(Passed),
    Failed,
    NoResult(String),
}

pub(crate) fn line(
    state_dir: &Path,
    cwd: &Path,
    form: &[&str],
    say: &mut dyn FnMut(String),
) -> Result<u8, Error> {
    let by_a_person = || {
        use std::io::IsTerminal;
        std::io::stdin().is_terminal() && !crate::process::may_be_an_agents()
    };
    if matches!(form, ["on" | "off", ..]) && !by_a_person() {
        return Err("Only the owner can switch the line on or off, in a terminal of their own. An agent started this, or nobody can tell who did.".into());
    }
    match form {
        [switch @ ("on" | "off"), "everywhere"] => {
            say(switch_everywhere(state_dir, *switch == "on")?.into());
        }
        ["on"] => say(on_again(state_dir, cwd, false)?),
        ["on", "unsigned"] => say(on_again(state_dir, cwd, true)?),
        ["start"] => start(state_dir, cwd)?,
        ["off"] => say(off(state_dir, cwd)?),
        ["folder", path] => say(make(state_dir, cwd, path.as_ref(), None)?),
        ["folder", path, session] => say(make(state_dir, cwd, path.as_ref(), Some(session))?),
        ["settle"] => settle(state_dir, cwd)?,
        ["follow", unseen @ ..] if matches!(unseen, [] | ["unseen"]) => {
            let (done, said) = follow(state_dir, cwd, unseen.is_empty())?;
            say(said);
            return Ok(u8::from(!done));
        }
        ["back", commit] => say(back(state_dir, cwd, commit)?),
        ["land"] => {
            let place = Place::at(state_dir, cwd)?;
            if !place.local() {
                land(&place, Until::Tried, say)?;
            } else if by_a_person() && place.here == place.checkout {
                say(bring_in(&place)?);
            } else if place.has_remote_base()
                && let Err(missing) = place.agreed(&place.fetch()?, &[LINE_TIP])?
            {
                say(missing.says());
            } else {
                return Err(
                    "Run `langspan line land` in your own terminal in the main checkout.".into(),
                );
            }
        }
        ["land", "waiting"] => land(&Place::at(state_dir, cwd)?, Until::NothingWaits, say)?,
        ["land", "watch"] => land(&Place::at(state_dir, cwd)?, Until::Stopped, say)?,
        _ => {
            return Err(
                "usage: langspan line on [unsigned | everywhere] | off [everywhere] | folder PATH | follow | back COMMIT | land [watch]"
                    .into(),
            );
        }
    }
    Ok(0)
}

pub(super) fn busy(why: &'static str) -> Error {
    std::io::Error::new(std::io::ErrorKind::WouldBlock, why).into()
}

pub(super) fn is_busy(why: &Error) -> bool {
    let is_busy = |why: &std::io::Error| why.kind() == std::io::ErrorKind::WouldBlock;
    why.downcast_ref().is_some_and(is_busy)
}

fn passes_by_itself(why: &Error) -> bool {
    let said = why.to_string();
    let mut locks = ["could not lock config file", "cannot lock ref"].iter();
    is_busy(why)
        || why.is::<FetchError>() && git::remote::unreachable(&said)
        || locks.any(|lock| said.contains(lock))
}

pub(crate) fn waiting_here(state: &Path) -> Option<String> {
    let here = std::env::current_dir().ok()?;
    let place = Place::seen(state, &here, |own, _| saved(own).ok_or("no line".into())).ok()?;
    if !place.local() || !place.own.join(ON).exists() {
        return None;
    }
    let range = format!("refs/heads/{}..{LINE_TIP}", place.onto);
    let count = ["rev-list", "--first-parent", "--count", &range];
    let n = run(&place.root, &count).ok()?;
    match n.as_str() {
        "0" => None,
        "1" => Some("1 finished commit waits. Bring it in: langspan line land".into()),
        _ => Some(format!(
            "{n} finished commits wait. Bring them in: langspan line land"
        )),
    }
}

fn bring_in(place: &Place) -> Result<String, Error> {
    let _lock = place.has_its_line()?;
    if !place.local() {
        return Err(busy(
            "landing was switched on just now: finished work goes in by itself",
        ));
    }
    let root = &place.checkout;
    let branch = run(root, &["symbolic-ref", "--quiet", "HEAD"]);
    if branch.ok() != Some(format!("refs/heads/{}", place.onto)) {
        return Err(format!(
            "Switch to {} in your checkout and run `langspan line land` again.",
            place.onto
        )
        .into());
    }
    let Some(mut tip) = commit_at(root, LINE_TIP) else {
        return Ok("No finished commits wait.".into());
    };
    let head = commit_at(root, "HEAD").ok_or("there is no HEAD yet")?;
    if is_ancestor(root, &tip, &head, soon())? {
        return Ok("No finished commits wait.".into());
    }
    let base = format!("{LINE}^2");
    if !is_ancestor(root, &head, &tip, soon())?
        && is_ancestor(root, &base, &head, soon())?
        && !run(root, &["diff", "--name-only", "--merge-base", &tip, &head])?.is_empty()
    {
        place.writer(&head)?.remake_all().map_err(|why| {
            format!("Could not fast-forward: {why:?}. Review and merge {LINE_TIP} yourself.")
        })?;
        tip = place.tip()?;
    }
    let merge = [
        "merge",
        "--ff-only",
        "--no-autostash",
        "--no-overwrite-ignore",
        &tip,
    ];
    run(root, &merge)
        .map_err(|why| format!("{why} Could not fast-forward. Save any edits in the way and retry. If the histories diverged, review and merge {LINE_TIP} yourself.").into())
}

fn start_local(state: &Path, cwd: &Path) -> Result<(), Error> {
    let place = Place::with(state, cwd, |own, root| {
        if let Some(target) = saved(own) {
            return Ok(target);
        }
        if let Some(config) = Policy::find(root, "HEAD", soon())? {
            return Ok((config.remote, config.onto));
        }
        let remote = run(root, &["symbolic-ref", "refs/remotes/origin/HEAD"]);
        let name = remote.as_deref().unwrap_or_default();
        let onto = match name.strip_prefix("refs/remotes/origin/") {
            Some(branch) => branch.into(),
            None if commit_at(root, "refs/heads/main").is_some() => "main".into(),
            None if commit_at(root, "refs/heads/master").is_some() => "master".into(),
            None => run(root, &["symbolic-ref", "--short", "HEAD"])?,
        };
        Ok(("origin".into(), onto))
    })?;
    run(&place.root, &["rev-parse", "--verify", "HEAD"])?;
    if !place.root.join(".git").is_dir() || found_check::has(&place.root, "HEAD", ".gitmodules") {
        return Err("Agent folders need the main checkout without submodules.".into());
    }
    let _turn = place.turn_with(place.has_its_line()?)?;
    if !has_agreed(state) {
        return Err("Run `langspan setup` first.".into());
    }
    let no_remote = run(&place.root, &["remote"])?.is_empty();
    if !no_remote && place.own.join(ON).exists() && !place.own.join(NOT_ON).exists() {
        return Ok(());
    }
    if no_remote {
        std::fs::write(place.own.join(NOT_ON), "")?;
    }
    let target = format!("{}\n{}", place.remote, place.onto);
    std::fs::write(place.own.join(LANDS), target)?;
    let root = place.root.to_str().ok_or("the path is not UTF-8")?;
    std::fs::write(place.own.join(ON), root)?;
    Ok(())
}

fn start(state_dir: &Path, cwd: &Path) -> Result<(), Error> {
    let found = git::identity(cwd, soon())?;
    let own = own_place(&std::path::absolute(state_dir)?, &found.common_dir);
    if has_agreed(state_dir) {
        let no_remote = run(&found.root, &["remote"])?.is_empty();
        if no_remote || is_off(state_dir, &own) || !own.join(YES).exists() {
            let result = start_local(state_dir, cwd);
            if let Err(why) = &result
                && let Ok(lock) = local::private_file(&own.join(LINE_LOCK), true)
                && lock.try_lock().is_ok()
                && !own.join(ON).exists()
            {
                let _ = std::fs::write(own.join(NOT_ON), why.to_string());
            }
            let _ = std::fs::remove_file(own.join(STARTING));
            return result;
        }
    }
    let is_wanted = || has_agreed(state_dir) && !is_off(state_dir, &own);
    if !is_wanted() {
        return Err("landing is not agreed to, or it is off here".into());
    }
    let (give_up, mut pause) = (Instant::now() + STARTS_FOR, WATCH);
    let (switched_on, not_on) = (own.join(ON), own.join(NOT_ON));
    let written = || switched_on.metadata()?.modified();
    let before = not_on.exists().then(|| written().ok()).flatten();
    let is_on = || written().is_ok_and(|at| Some(at) != before);
    let mut is_told = false;
    let mut started = Ok(());
    while is_wanted() && !is_on() {
        started = on(state_dir, cwd, None).map(drop);
        let Err(why) = &started else { break };
        if is_on() || !passes_by_itself(why) {
            break;
        }
        let is_over = Instant::now() >= give_up;
        if !is_told && (is_over || !is_busy(why)) {
            std::fs::write(&not_on, format!("LangSpan tries again by itself. {why}"))?;
            is_told = true;
        }
        if is_over {
            return started;
        }
        wait_for_deadline(Instant::now() + pause);
        pause = (pause * 2).min(STARTS_AGAIN_IN);
    }
    if !is_wanted() || is_on() {
        let _ = std::fs::remove_file(&not_on);
        started = Ok(());
    } else if let Err(why) = &started {
        let has = |args: &[&str]| run(&found.root, args).is_ok_and(|said| !said.is_empty());
        let can_land = has(&["remote"]) && has(&["rev-parse", "HEAD"]);
        let why = if can_land {
            why.to_string()
        } else {
            String::new()
        };
        std::fs::write(not_on, why)?;
    }
    let _ = std::fs::remove_file(own.join(STARTING));
    started
}

fn on(state_dir: &Path, cwd: &Path, owner_unsigned: Option<bool>) -> Result<String, Error> {
    let is_set_up = || match has_agreed(state_dir) {
        true => Ok(()),
        false => Err("landing is not set up on this machine: run `langspan setup` first"),
    };
    is_set_up()?;
    if is_off_everywhere(state_dir) {
        return Err(
            "landing is off on this whole machine: run `langspan line on everywhere` first".into(),
        );
    }
    let place = Place::with(state_dir, cwd, |_, root| from_head(root))?;
    if !place.root.join(".git").is_dir() {
        return Err("run this in the repository's main checkout".into());
    }
    place.has_its_line()?;
    let main = place.fetch()?;
    is_set_up()?;
    if found_check::has(&place.root, &main, ".gitmodules") {
        return Err(format!("{} has submodules. They stay empty in the folders of agents and of the check, so the line cannot be on here.", place.onto).into());
    }
    let target = (&*place.remote, &*place.onto);
    let check = match found_check::policy_at(&place.root, &main, &main) {
        Some(_) => place.goes_nowhere().map_or_else(String::new, |why| {
            format!("\nBut nothing goes to {}: {why}", place.onto)
        }),
        None => format!(
            "\nBut {}",
            found_check::is_missing(&place.root, &main, target)
        ),
    };
    let lock = place.lock()?;
    let is_on = || place.own.join(ON).exists() && !place.own.join(NOT_ON).exists();
    if owner_unsigned.is_none() && (is_on() || is_off(state_dir, &place.own)) {
        return Ok(String::new());
    }
    is_set_up()?;
    let signs = place.signs(owner_unsigned.unwrap_or(false))?;
    let left_out = commit_checks_left_out(&place.root)?.unwrap_or_default();
    let root = place.root.to_str().ok_or("the path is not UTF-8")?;
    let folders = folders_of(&place.state_dir, &place.root, &place.own);
    local::private_directory(&folders)?;
    let folders = folders.display();
    place.is_whole()?;
    place.leaves_nothing_behind()?;
    std::fs::write(
        place.own.join(LANDS),
        format!("{}\n{}", place.remote, place.onto),
    )?;
    for old in [REFUSED, REFUSAL_TOLD, STUCK, HELD, NOT_ON] {
        let _ = std::fs::remove_file(place.own.join(old));
    }
    std::fs::write(place.own.join(ON), root)?;
    drop(lock);
    if owner_unsigned.is_none() {
        crate::ownership::own_folder::call(state_dir, &place.own)?;
    }
    let how_long = retention_days(state_dir).map_or("until you delete them".into(), |days| {
        format!("for {days} days")
    });
    Ok(format!(
        "On for {root}: agents work in folders of their own, and what they commit is checked and goes to {}. `langspan line off` ends it.\nFiles that Git ignores stay in {folders} {how_long} after a session ends (`retention_days`); caches and node_modules go at once.{check}{left_out}{signs}",
        place.onto
    ))
}

fn on_again(state_dir: &Path, cwd: &Path, unsigned: bool) -> Result<String, Error> {
    let common = git::identity(cwd, soon())?.common_dir;
    let own = own_place(&std::path::absolute(state_dir)?, &common);
    let (off, aside) = (own.join(OFF), own.join("off-before"));
    let found = std::fs::read(&off).unwrap_or_default();
    let is_as_found = |at: &Path| std::fs::read(at).unwrap_or_default() == found;
    let at_work = match has_agreed(state_dir) {
        true => says_it_starts(&own)?,
        false => None,
    };
    let said = on(state_dir, cwd, Some(unsigned));
    if at_work.is_some() {
        let _ = std::fs::remove_file(own.join(STARTING));
    }
    let said = said?;
    let mut goes_on = is_as_found(&off);
    if goes_on && std::fs::rename(&off, &aside).is_ok() {
        goes_on = is_as_found(&aside);
        if goes_on {
            std::fs::remove_file(aside)?;
        } else {
            std::fs::rename(aside, off)?;
        }
    }
    if !goes_on {
        let _ = std::fs::remove_file(own.join(ON));
        return Err("landing was switched off meanwhile, and it stays off".into());
    }
    crate::ownership::own_folder::call(state_dir, &own)?;
    Ok(said)
}

fn off(state_dir: &Path, cwd: &Path) -> Result<String, Error> {
    let place = Place::with(state_dir, cwd, |own, _| Ok(saved(own).unwrap_or_default()))?;
    let mut each_time = File::options();
    let mut off = each_time
        .create(true)
        .append(true)
        .open(place.own.join(OFF))?;
    off.write_all(b"\n")?;
    let on = place.own.join(ON);
    let root = std::fs::read_to_string(&on).map_or(place.root.clone(), PathBuf::from);
    let _ = std::fs::remove_file(place.own.join(CALLED));
    let mut said = format!(
        "Off for {} until you run `langspan line on`. Finished commits wait locally for `langspan line land`.",
        root.display()
    );
    if a_start_is_at_work(&place.own) {
        said += "\nLanding was just being switched on here; that stops too.";
    }
    let waits = place.waits_for(&place.main).unwrap_or_default();
    if !waits.is_empty() {
        said += &format!(
            "\nOn the line and not on {} until it is on again: {waits}",
            place.onto
        );
    }
    for folder in unfinished(made_for(&root, &place.own).map(|(_, folder, _)| folder)) {
        said += &format!("\nUnfinished work: {}", folder.display());
    }
    Ok(said)
}

#[derive(PartialEq)]
enum Until {
    Tried,
    NothingWaits,
    Stopped,
}

fn land(place: &Place, until: Until, say: &mut dyn FnMut(String)) -> Result<(), Error> {
    let lock = place.own.join(LOCK);
    let _lander = place.lander()?;
    if until != Until::Tried {
        place.end_checks_with_the_project(lock.clone())?;
    }
    let (mut held, mut wait, mut last) = (Held::default(), WATCH, String::new());
    if until != Until::Tried {
        held = place.held();
        last = std::fs::read_to_string(place.own.join(STUCK)).unwrap_or_default();
    }
    let is_gone = || !lock.exists() || !place.root.exists();
    let is_off = || place.is_off() || place.local();
    loop {
        if is_off() {
            say("the line is off: the lander ends".into());
            return Ok(());
        }
        let is_refused = || place.own.join(REFUSED).exists();
        if until != Until::Tried && is_refused() {
            place.tells_all(&mut held, say)?;
            if place.rests(is_refused) {
                return Ok(());
            }
            continue;
        }
        let (started, called) = (Instant::now(), place.called());
        let rest = place.rounds(false, &mut held, &is_off, say);
        let has_to_wait = matches!(rest, Ok(Rest::Waits(_) | Rest::Held(_)));
        let mut landed_all = None;
        let landed = match rest {
            Ok(Rest::Done(tip)) => {
                landed_all = tip;
                Ok(())
            }
            Ok(Rest::Waits(why)) => {
                say(why);
                Ok(())
            }
            Ok(Rest::Held(why)) => Err(why.into()),
            Err(why) => Err(why),
        };
        if until == Until::Tried && is_refused() {
            place.tells_all(&mut held, say)?;
        }
        if until == Until::Tried || is_gone() {
            return landed;
        }
        place.keeps(&held)?;
        if landed.is_ok() {
            let _ = std::fs::remove_file(place.own.join(STUCK));
        }
        let may_rest = || {
            let is_as_before = has_to_wait && place.called() == called;
            is_as_before
                || match &landed_all {
                    Some(tip) => place.tip().is_ok_and(|now| now == *tip),
                    None => (place.waits_for(&place.main)).is_ok_and(|all| all.is_empty()),
                }
        };
        let is_over = landed.is_ok() || has_to_wait;
        if until == Until::NothingWaits && is_over && !place.is_all_told.get() {
            return Err(NOT_TOLD.into());
        }
        let rests = || until == Until::NothingWaits && place.rests(may_rest);
        match landed {
            _ if is_off() => continue,
            Ok(()) if rests() => return Ok(()),
            Ok(()) if until == Until::NothingWaits => continue,
            Ok(()) => (wait, last) = (WATCH, String::new()),
            Err(why) if is_refused() => {
                say(why.to_string());
                continue;
            }
            Err(_) if !has_to_wait && place.tells_all(&mut held, say).is_ok() && rests() => {
                return Ok(());
            }
            Err(why) => {
                let why = why.to_string();
                std::fs::write(place.own.join(STUCK), &why)?;
                if why != last {
                    say(format!("{why}\nThe lander goes on trying."));
                }
                last = why;
                if has_to_wait && rests() {
                    return Ok(());
                }
            }
        }
        let long = wait.max(started.elapsed() * TIMES_A_FAILED_ROUND);
        let more = || Ok((place.called() != called || is_off() || is_gone()).then_some(()));
        poll_until(Instant::now() + long, WATCH, more)?;
        if !last.is_empty() {
            wait = WATCH_AT_MOST.min(wait * 2);
        }
    }
}

pub(super) enum Rest {
    Done(Option<String>),
    Waits(String),
    Held(String),
}

pub(super) enum Next {
    Rest(Rest),
    Again,
    On(String),
}

impl Place {
    pub(super) fn lander(&self) -> Result<File, Error> {
        let only = local::private_file(&self.own.join(LOCK), true)?;
        if only.try_lock().is_err() {
            return Err("another lander is at work on this repository".into());
        }
        only.set_len(0)?;
        std::io::Write::write_all(&mut &only, std::process::id().to_string().as_bytes())?;
        if let Some(check) = noted(&self.own.join(CHECK)) {
            end_noted(&check);
        }
        Ok(only)
    }

    pub(super) fn rounds(
        &self,
        mut is_fetched: bool,
        held: &mut Held,
        is_off: &dyn Fn() -> bool,
        say: &mut dyn FnMut(String),
    ) -> Result<Rest, Error> {
        while !is_off() {
            git::forget_owner_ssh();
            if !std::mem::take(&mut is_fetched) {
                self.fetch()?;
            }
            match self.round(held, is_off, say)? {
                Next::Rest(rest) => return Ok(rest),
                Next::Again => {}
                Next::On(pushed) if self.tip()? == pushed => return Ok(Rest::Done(Some(pushed))),
                Next::On(_) => is_fetched = true,
            }
        }
        Ok(Rest::Done(None))
    }

    fn end_checks_with_the_project(&self, lock: PathBuf) -> Result<(), Error> {
        let (root, note) = (self.root.clone(), self.own.join(CHECK));
        let watch = move || {
            let mut check = None;
            loop {
                check = noted(&note).or(check);
                if let Some(check) = check.as_ref().filter(|_| !lock.exists() || !root.exists()) {
                    end_noted(check);
                }
                wait_for_deadline(Instant::now() + WATCH);
            }
        };
        let thread = std::thread::Builder::new().name("langspan-line-end".into());
        Ok(thread.spawn(watch).map(drop)?)
    }

    pub(super) fn waiting(
        &self,
        bad: &[String],
        say: &mut dyn FnMut(String),
    ) -> Result<Remade, Error> {
        let turn = self.turn()?;
        let remade = turn.writer.remake(bad);
        let remade = remade.map_err(|why| format!("the line stays as it was: {why:?}"))?;
        for (id, why) in &remade.back {
            let piece = named(&self.root, id);
            say(format!("{piece} went back to its author: {why:?}"));
        }
        if remade.pieces.is_empty() && !self.is_off() {
            tidy(&self.own, |piece| {
                remade.off.iter().any(|(id, ..)| id == piece)
            })?;
        }
        Ok(remade)
    }

    fn tells_all(&self, held: &mut Held, say: &mut dyn FnMut(String)) -> Result<(), Error> {
        let on_line = self.waiting(&[], say)?;
        self.tells(held, &on_line)?;
        let all = self.is_all_told.get().then_some(());
        all.ok_or_else(|| NOT_TOLD.into())
    }

    fn main_fails(&self, by: (&Agreed, &str), held: &mut Held) -> Result<bool, Error> {
        let (onto, main) = (&self.onto, by.1);
        let why = match self.check(by, main)? {
            Checked::Passed(_) => {
                held.main_passes();
                return Ok(false);
            }
            Checked::Failed => {
                let error = first_error(&self.own.join("check.log"));
                format!("{onto} itself fails its check. The check says: {error}")
            }
            Checked::NoResult(why) => format!("{why}, on {onto} itself too"),
        };
        held.fails(main);
        let log = self.log_of("main");
        std::fs::copy(self.own.join("check.log"), &log)?;
        held.why = format!(
            "{why}. Nobody is blamed and nothing lands until {onto} or a piece changes, or somebody runs `langspan line land`. Full log: {}",
            log.display()
        );
        Ok(true)
    }

    fn round(
        &self,
        held: &mut Held,
        is_off: &dyn Fn() -> bool,
        say: &mut dyn FnMut(String),
    ) -> Result<Next, Error> {
        let on_line = self.waiting(&[], say)?;
        held.looks_at(&on_line.main);
        self.tells(held, &on_line)?;
        let (main, pieces) = (&*on_line.main, &on_line.pieces);
        let Some((_, last)) = pieces.last() else {
            *held = Held::default();
            return Ok(Next::Rest(Rest::Done(None)));
        };
        let agreed = match self.agreed(main, &[LINE_TIP])? {
            Ok(agreed) => agreed,
            Err(missing) => return Ok(Next::Rest(Rest::Waits(missing.says()))),
        };
        if let Some(why) = held.rests_at(last) {
            return Ok(Next::Rest(Rest::Held(why.into())));
        }
        let by = (&agreed, main);
        let mut on_main = main.to_owned();
        let mut push = |held: &mut Held, passed: Passed, count: usize| {
            let onto = &self.onto;
            let (commit, left) = (passed.0.clone(), passed.1.clone());
            git::forget_owner_ssh();
            let moved = self.push(&on_main, passed, &agreed)?;
            if let Some(now) = &moved {
                on_main.clone_from(now);
                *held = Held::default();
            }
            say(match moved.is_some() {
                true => {
                    format!("{count} piece(s) checked and on {onto}, now at {commit:.10}{left}")
                }
                false => format!("{onto} moved during the check: the line is made again"),
            });
            Ok::<_, Error>(moved.map_or(Next::Again, Next::On))
        };
        if let Checked::Passed(passed) = self.check(by, last)? {
            return push(held, passed, pieces.len());
        }
        held.fails(last);
        let at = |nth: usize| pieces.get(nth - 1).ok_or("no such piece");
        let (mut good, mut low, mut high) = (None, 0, pieces.len());
        while high - low > 1 {
            let middle = usize::midpoint(low, high);
            let (_, commit) = at(middle)?;
            if !held.is_known_to_fail(commit) {
                if let Checked::Passed(passed) = self.check(by, commit)? {
                    (good, low) = (Some(passed), middle);
                    continue;
                }
                held.fails(commit);
            }
            high = middle;
        }
        if let Some(passed) = good {
            if matches!(push(held, passed, low)?, Next::Again) {
                return Ok(Next::Again);
            }
        } else if self.main_fails(by, held)? {
            for (nth, (_, commit)) in pieces.iter().enumerate().rev() {
                if commit == last || !held.failed_less_often_than_main(commit) {
                    continue;
                }
                if self.fetch()? != main || self.tip()? != *last {
                    return Ok(Next::Again);
                }
                if let Checked::Passed(passed) = self.check(by, commit)? {
                    return push(held, passed, nth + 1);
                }
                held.fails(commit);
            }
            let Some(why) = held.rests_at(last).map(str::to_owned) else {
                return Err(held.why.clone().into());
            };
            self.tells(held, &on_line)?;
            return Ok(Next::Rest(Rest::Held(why)));
        }
        let suspect = at(high)?;
        let commit = &suspect.1;
        let why = match self.check(by, commit)? {
            Checked::Passed(passed) => return push(held, passed, high - low),
            Checked::Failed => String::new(),
            Checked::NoResult(why) => format!("error: {why}\n"),
        };
        self.take_out(suspect, why, held, is_off, say)
    }

    fn take_out(
        &self,
        (suspect, commit): &(String, String),
        why: String,
        held: &mut Held,
        is_off: &dyn Fn() -> bool,
        say: &mut dyn FnMut(String),
    ) -> Result<Next, Error> {
        if is_off() {
            return Ok(Next::Again);
        }
        let log = self.log_of(suspect);
        let said = std::fs::read(self.own.join("check.log"))?;
        std::fs::write(&log, [why.as_bytes(), &said].concat())?;
        let piece = named(&self.root, commit);
        self.fetch()?;
        if is_off() {
            return Ok(Next::Again);
        }
        let on_line = self.waiting(std::slice::from_ref(suspect), say)?;
        self.tells(held, &on_line)?;
        say(format!(
            "{piece} fails the check twice and is taken out; {}",
            gate_log::failure(&log)
        ));
        Ok(Next::Again)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_after_the_second_failure_stops_before_fetching() {
        let base = std::env::temp_dir().join(format!("ls-stop-check-{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
        run(&root, &["init", "-q"]).unwrap();
        let place = Place::with(&base, &root, |_, _| Ok(("absent".into(), "main".into()))).unwrap();
        std::fs::write(place.own.join(ON), "on").unwrap();
        std::fs::write(place.own.join("check.log"), "failed").unwrap();
        let stopped = || place.is_off() || place.local();
        assert!(!stopped());
        std::fs::write(place.own.join(OFF), "").unwrap();
        let bad = ("bad".into(), "HEAD".into());
        let result = place.take_out(
            &bad,
            String::new(),
            &mut Held::default(),
            &stopped,
            &mut |_| {},
        );
        std::fs::remove_dir_all(base).unwrap();
        assert!(matches!(result, Ok(Next::Again)), "{:?}", result.err());
    }

    #[test]
    fn a_switch_before_the_lock_stops_what_was_seen_before_it() {
        let base = std::env::temp_dir().join(format!("ls-switched-{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
        run(&root, &["init", "-q", "-b", "main"]).unwrap();
        let lands = |_: &Path, _: &Path| Ok(("origin".into(), "main".into()));
        let own = Place::with(&base, &root, lands).unwrap().own;
        let has = |file: &str, text: &str| std::fs::write(own.join(file), text).unwrap();
        for (file, text) in [(LANDS, "origin\nmain"), (YES, ""), (OFF, "")] {
            has(file, text);
        }
        let seen = || Place::for_folder(&base, &root).unwrap();
        let refused = |place: &Place| place.folder_lock().is_err_and(|why| is_busy(&why));
        let local = seen();
        assert!(!refused(&local));
        let aside = "refs/langspan/line-aside";
        let tree = run(&root, &["write-tree"]).unwrap();
        let set_aside = || run(&root, &["update-ref", aside, &tree]).unwrap();
        set_aside();
        let lander = local.lander().unwrap();
        assert!(refused(&local));
        assert!(bring_in(&local).is_err_and(|why| is_busy(&why)));
        drop(lander);
        local.folder_lock().unwrap();
        local.is_whole().unwrap();
        set_aside();
        assert_eq!(bring_in(&local).unwrap(), "No finished commits wait.");
        local.is_whole().unwrap();
        std::fs::remove_file(own.join(OFF)).unwrap();
        assert!(refused(&local));
        assert!(bring_in(&local).is_err_and(|why| is_busy(&why)));
        let pushes = seen();
        assert!(!refused(&pushes));
        has(LANDS, "origin\ntrunk");
        assert!(refused(&pushes));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_start_goes_on_only_after_a_reason_that_passes() {
        for passing in [
            busy("others are using the line"),
            FetchError("could not fetch: Connection refused".into()).into(),
            "git config failed: error: could not lock config file .git/config: File exists".into(),
        ] {
            assert!(passes_by_itself(&passing), "{passing}");
        }
        for lasting in [
            "this repository has no remote to land on".into(),
            git::GitError::TimedOut.into(),
            FetchError("could not fetch: Git operation deadline elapsed".into()).into(),
            FetchError("could not fetch: Permission denied (publickey).".into()).into(),
            FetchError("could not fetch: Repository not found.".into()).into(),
            Error::from("LangSpan could not sign one: the agent timed out"),
        ] {
            assert!(!passes_by_itself(&lasting), "{lasting}");
        }
    }
}
