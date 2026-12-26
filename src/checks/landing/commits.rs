use super::gate_log;
use super::held::Held;
use super::line::{LINE, LINE_TIP, Place, Rest, busy, commit_at, named, run, saved, soon};
use super::own_folder::Folder;
use crate::{
    Error,
    fs::local,
    git::{self, landing_policy::CONFIG_PATH, line_writer::Answer},
    ownership::{
        line_authors::{self, note_told, sent_from},
        own_folder::own_place,
        reverts,
    },
    process::bounded::{poll_until, wait_for_deadline},
};
use std::{
    fs::File,
    path::Path,
    time::{Duration, Instant},
};

pub(super) const ASIDE: &str = "refs/langspan/line-aside";
const THE_ONE_BEFORE: Duration = Duration::from_secs(60 * 60);
const LOOK: Duration = Duration::from_millis(20);

pub fn land_commits(
    state_dir: &Path,
    cwd: &Path,
    commits: &[String],
    say: &mut dyn FnMut(String),
) -> Result<bool, Error> {
    if commits.is_empty() {
        return Err(
            "name the commits to land, oldest first: `langspan commit --mine` prints them".into(),
        );
    }
    if let [name] = commits
        && let Some(folder) = git::agents::of(cwd)?
        && let Some(result) = own_verdict(state_dir, &folder, name, say)?
    {
        return Ok(result);
    }
    let as_named_now = |name: &String| commit_at(cwd, name).unwrap_or_else(|| name.clone());
    let commits: Vec<_> = commits.iter().map(as_named_now).collect();
    for _ in 0..2 {
        if let Some(landed) = land_as_it_stands(state_dir, cwd, &commits, say)? {
            return Ok(landed);
        }
    }
    Err("the line went on twice while this waited: run this again".into())
}

fn own_verdict(
    state: &Path,
    folder: &git::agents::Agents,
    name: &str,
    say: &mut dyn FnMut(String),
) -> Result<Option<bool>, Error> {
    let by = Instant::now() + Duration::from_secs(100);
    let own = own_place(&std::path::absolute(state)?, &folder.identity()?.common_dir);
    let Some((main, onto)) = line_authors::target(&own) else {
        return Ok(None);
    };
    let id = if name == "HEAD" {
        folder.head()?
    } else {
        let Some(id) = folder.commit(name, by)? else {
            return Ok(None);
        };
        id
    };
    let sent = sent_from(&own, &folder.top)?;
    let Some((piece, _)) = sent.iter().rfind(|(_, commit)| *commit == id) else {
        return Ok(None);
    };
    let log = own.join(format!("{piece}.log"));
    let range = format!("{piece}^..{main}");
    while Instant::now() < by {
        let on_line = format!("{main}..refs/langspan/line^1");
        let is_awaited = line_authors::has_a_lander(&own)
            && line_authors::copy_on(folder, &on_line, piece, by)?.is_some();
        if let Some(at) = line_authors::copy_on(folder, &range, piece, by)? {
            say(format!("{id:.10} is on {onto} as {at:.10}."));
            return Ok(Some(true));
        }
        if log.is_file() && line_authors::taken_out(folder, piece, by)?.is_some() {
            let _ = File::create_new(folder.ours.join(format!("langspan-stop-{id}")));
            let _ = note_told(&own, piece);
            say(format!(
                "{id:.10} was taken out. {}\nRun `langspan line back {id:.10}` here, repair it and commit again.",
                gate_log::failure(&log)
            ));
            return Ok(Some(false));
        }
        if !is_awaited {
            return Ok(None);
        }
        wait_for_deadline((Instant::now() + Duration::from_secs(1)).min(by));
    }
    say(format!(
        "{id:.10} is still being checked. Run `langspan land {id:.10}` again."
    ));
    Ok(Some(false))
}

fn land_as_it_stands(
    state_dir: &Path,
    cwd: &Path,
    commits: &[String],
    say: &mut dyn FnMut(String),
) -> Result<Option<bool>, Error> {
    let folder = Folder::of_named_commits(Place::at(state_dir, cwd)?)?;
    let place = &folder.place;
    let main = place.fetch()?;
    let brings = |commit: &&String| {
        let ask = [
            "diff-tree",
            "-m",
            "--root",
            "--no-commit-id",
            "--name-only",
            "-r",
        ];
        let changed = run(
            &place.root,
            &[&ask, [&***commit, "--", CONFIG_PATH].as_slice()].concat(),
        );
        changed.is_ok_and(|changed| !changed.is_empty())
    };
    let brought = commits.iter().rev().find(brings).map(|one| &**one);
    let waiting: Vec<_> = brought.into_iter().chain([LINE_TIP]).collect();
    if let Err(missing) = place.agreed(&main, &waiting)? {
        return Err(missing.says().into());
    }
    if place.is_off() {
        let (_lander, is_fetched) = place.lander_after_the_one_before(say)?;
        place.puts_the_line_back(&place.lock()?)?;
        let Some(waits) = place.sets_the_line_aside()? else {
            return Ok(None);
        };
        let landed = folder.put_on_the_line(commits, say).and_then(|given| {
            place.lands(is_fetched, &|| false, say)?;
            folder.report(&given, say)
        });
        place.puts_the_line_back(&place.lock()?)?;
        if waits != "0" {
            say(format!(
                "The line is off: {waits} piece(s) wait on it until the person runs `langspan line on`."
            ));
        }
        return landed.map(Some);
    }
    let lander = place.lander().ok();
    place.waiting(&[], say)?;
    let given = folder.put_on_the_line(commits, say)?;
    let (_lander, is_fetched) = match lander {
        Some(lander) => (lander, true),
        None => place.lander_after_the_one_before(say)?,
    };
    place.lands(is_fetched, &|| place.is_off(), say)?;
    if place.is_off() {
        return Err(
            "the line was switched off meanwhile: run this again to land these commits alone"
                .into(),
        );
    }
    let landed = folder.report(&given, say);
    place.rests_if_all_is_done();
    landed.map(Some)
}

struct Given {
    all: bool,
    own: Vec<(String, Option<String>)>,
}

impl Folder {
    fn of_named_commits(place: Place) -> Result<Self, Error> {
        let git = place.own.join("named");
        local::private_directory(&git)?;
        let root = place.here.clone();
        let agents = git::agents::of(&root)?;
        Ok(Self {
            made_by: reverts::mine_commits(&root, soon())?,
            place,
            root,
            git,
            agents,
        })
    }

    fn put_on_the_line(
        &self,
        commits: &[String],
        say: &mut dyn FnMut(String),
    ) -> Result<Given, Error> {
        let mut given = Given {
            all: true,
            own: Vec::new(),
        };
        let (mut made, mut all) = (String::new(), Vec::new());
        for name in commits {
            let own = self.commit(name)?;
            made += &run(&self.root, &["rev-list", "-1", "--parents", &own])?;
            made += "\n";
            all.push(own);
        }
        let turn = self.place.turn()?;
        let chain = self.whole_changes(&made)?;
        for line in made.lines().filter(|line| line.matches(' ').count() > 1) {
            self.check_named_merge(line.split(' ').next().unwrap_or(line))?;
        }
        self.place.asked_for.replace(all);
        if !self.place.is_off() {
            self.place.call()?;
        }
        for change in chain {
            let own = &change.own;
            if let Some(agents) = &self.agents {
                agents.hand_over(own, soon())?;
            }
            let is_whole = change.is_whole();
            let why = match self.finish(&turn.writer, &change)? {
                Answer::Landed(_) => {
                    given.own.push((change.own, None));
                    continue;
                }
                Answer::Already(at) => {
                    given.own.push((change.own, is_whole.then_some(at)));
                    continue;
                }
                Answer::Clash(files) => format!(
                    "clashes with {} in {}. Repair that here, commit and land again",
                    self.place.onto,
                    files.join(", ")
                ),
                Answer::Refused(why) | Answer::NotNow(why) => format!("cannot land: {why}"),
                Answer::MainGaveUp => "was taken off main by somebody".into(),
            };
            say(format!(
                "{} {why}. Nothing of it was pushed.",
                named(&self.root, own)
            ));
            given.all = false;
            break;
        }
        Ok(given)
    }

    fn report(&self, given: &Given, say: &mut dyn FnMut(String)) -> Result<bool, Error> {
        let off = self.off_the_line()?;
        let sent = sent_from(&self.place.own, &self.root.canonicalize()?)?;
        let mut all = given.all;
        for (own, already) in &given.own {
            let piece = named(&self.root, own);
            let newest = sent.iter().rfind(|(_, of)| of == own);
            let is_newest = |id: &str| newest.is_some_and(|(copy, _)| copy == id);
            let Some((id, _, why)) = off.iter().find(|(id, _, _)| is_newest(id)) else {
                if let Some(at) = already
                    && !self.place.on_main(at)?
                {
                    all = false;
                    say(format!(
                        "{piece} did not land: {at:.10} is not on {}.",
                        self.place.onto
                    ));
                    continue;
                }
                say(format!("{piece} is on {}.", self.place.onto));
                continue;
            };
            all = false;
            note_told(&self.place.own, id)?;
            let why = match why.as_str() {
                "taken out" => {
                    let log = gate_log::failure(&self.place.log_of(id));
                    format!("fails the check. {log}")
                }
                why => why.to_owned(),
            };
            say(format!(
                "{piece} did not land: {why}\nRepair it here, commit and land again."
            ));
        }
        Ok(all)
    }
}

impl Place {
    fn lands(
        &self,
        is_fetched: bool,
        is_off: &dyn Fn() -> bool,
        say: &mut dyn FnMut(String),
    ) -> Result<(), Error> {
        let mut held = Held::default();
        let rest = self.rounds(is_fetched, &mut held, is_off, say);
        if !self.is_off() {
            self.keeps(&held)?;
        }
        match rest? {
            Rest::Done(_) => Ok(()),
            Rest::Waits(why) | Rest::Held(why) => Err(why.into()),
        }
    }

    fn lander_after_the_one_before(
        &self,
        say: &mut dyn FnMut(String),
    ) -> Result<(File, bool), Error> {
        if let Ok(lander) = self.lander() {
            return Ok((lander, true));
        }
        say("Another landing is at work here; this one waits for it.".into());
        let free = || Ok(self.lander().ok());
        let lander = poll_until(Instant::now() + THE_ONE_BEFORE, LOOK, free)?;
        let lander = lander.ok_or("the landing before this one is still at work")?;
        Ok((lander, false))
    }

    fn swaps(&self, refs: String) -> Result<(), Error> {
        let how = ["update-ref", "--stdin"];
        let (status, _) = git::run_with_input(&self.root, &how, &[], refs, soon(), 1024)?;
        let moved = status.success().then_some(());
        moved.ok_or_else(|| "Git could not set the line aside or back".into())
    }

    fn sets_the_line_aside(&self) -> Result<Option<String>, Error> {
        let _lock = self.lock()?;
        if !self.is_off() {
            return Ok(None);
        }
        let Some(line) = commit_at(&self.root, LINE) else {
            let no_line = run(&self.root, &["rev-parse", "HEAD^{tree}"])?;
            self.swaps(format!("create {ASIDE} {no_line}\n"))?;
            return Ok(Some("0".into()));
        };
        let here = || (self.remote.clone(), self.onto.clone());
        let (remote, onto) = saved(&self.own).unwrap_or_else(here);
        let range = format!("refs/langspan/land/{remote}/{onto}..{LINE}^1");
        let waits = run(
            &self.root,
            &["rev-list", "--count", "--first-parent", &range],
        )?;
        self.swaps(format!("create {ASIDE} {line}\ndelete {LINE} {line}\n"))?;
        Ok(Some(waits))
    }

    fn puts_the_line_back(&self, _lock: &File) -> Result<(), Error> {
        let Some(aside) = self.aside() else {
            return Ok(());
        };
        let now = commit_at(&self.root, LINE);
        let back = match (commit_at(&self.root, ASIDE), now) {
            (Some(line), Some(now)) => format!("update {LINE} {line} {now}\n"),
            (Some(line), None) => format!("create {LINE} {line}\n"),
            (None, Some(now)) => format!("delete {LINE} {now}\n"),
            (None, None) => String::new(),
        };
        self.swaps(format!("{back}delete {ASIDE} {aside}\n"))
    }

    fn aside(&self) -> Option<String> {
        run(&self.root, &["rev-parse", "--verify", "--quiet", ASIDE]).ok()
    }

    pub(super) fn is_whole(&self) -> Result<(), Error> {
        let whole = self.aside().is_none().then_some(());
        whole.ok_or_else(|| busy("a landing is at work here: run this again when it is done"))
    }

    pub(super) fn has_its_line(&self) -> Result<File, Error> {
        let lock = self.lock()?;
        if let Err(busy) = self.is_whole() {
            let _lander = self.lander().map_err(|_| busy)?;
            self.puts_the_line_back(&lock)?;
        }
        Ok(lock)
    }
}
