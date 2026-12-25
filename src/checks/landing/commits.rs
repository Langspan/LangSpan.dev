use super::gate_log;
use super::line::{LINE, LINE_TIP, Place, commit_at, named, run, saved, soon};
use super::own_folder::Folder;
use crate::{
    Error,
    fs::local,
    git::{self, landing_policy::CONFIG_PATH, line_writer::Answer},
    process::bounded::poll_until,
};
use std::{
    fs::File,
    path::Path,
    time::{Duration, Instant},
};

const ASIDE: &str = "refs/langspan/line-aside";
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
    let folder = Folder::of_named_commits(Place::at(state_dir, cwd)?)?;
    let place = &folder.place;
    let main = place.fetch()?;
    let brings = |commit: &&String| {
        let ask = ["diff-tree", "--root", "--no-commit-id", "--name-only", "-r"];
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
        let (_lander, main) = place.lander_after_the_one_before(main, say)?;
        place.puts_the_line_back()?;
        let waits = place.sets_the_line_aside()?;
        let landed = folder.put_on_the_line(commits, say).and_then(|given| {
            place.lands(main, &|| false, say)?;
            folder.report(&given, say)
        });
        place.puts_the_line_back()?;
        if waits != "0" {
            say(format!(
                "The line is off: {waits} piece(s) wait on it until the person runs `langspan line on`."
            ));
        }
        return landed;
    }
    place.waiting(&main, &[], say)?;
    let given = folder.put_on_the_line(commits, say)?;
    let (_lander, main) = place.lander_after_the_one_before(main, say)?;
    place.lands(main, &|| place.is_off(), say)?;
    if place.is_off() {
        return Err(
            "the line was switched off meanwhile: run this again to land these commits alone"
                .into(),
        );
    }
    folder.report(&given, say)
}

struct Given {
    all: bool,
    own: Vec<String>,
}

impl Folder {
    fn of_named_commits(place: Place) -> Result<Self, Error> {
        let git = place.own.join("named");
        local::private_directory(&git)?;
        let root = place.root.clone();
        Ok(Self { place, root, git })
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
        let chain = commits.iter().map(|name| {
            let own = self.commit(name)?;
            let from = self.commit(&format!("{own}^"))?;
            Ok((own, from))
        });
        let chain = chain.collect::<Result<Vec<_>, Error>>()?;
        let turn = self.place.turn()?;
        for (own, from) in chain {
            let why = match self.finish(&turn.writer, &own, &from)? {
                Answer::Landed(_) | Answer::Already(_) => {
                    given.own.push(own);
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
                named(&self.root, &own)
            ));
            given.all = false;
            break;
        }
        Ok(given)
    }

    fn report(&self, given: &Given, say: &mut dyn FnMut(String)) -> Result<bool, Error> {
        let (off, sent) = (self.off_the_line()?, self.sent());
        let mut all = given.all;
        for own in &given.own {
            let piece = named(&self.root, own);
            let copies = |id: &str| sent.iter().any(|(copy, of)| copy == id && of == own);
            let Some((id, _, why)) = off.iter().find(|(id, _, _)| copies(id)) else {
                say(format!("{piece} is on {}.", self.place.onto));
                continue;
            };
            all = false;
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
        main: Option<String>,
        is_off: &dyn Fn() -> bool,
        say: &mut dyn FnMut(String),
    ) -> Result<(), Error> {
        let waits = self.rounds(main, &mut false, is_off, say)?;
        waits.map_or(Ok(()), |why| Err(why.into()))
    }

    /// The state of main is still known only if nobody else was landing.
    fn lander_after_the_one_before(
        &self,
        main: String,
        say: &mut dyn FnMut(String),
    ) -> Result<(File, Option<String>), Error> {
        if let Ok(lander) = self.lander() {
            return Ok((lander, Some(main)));
        }
        say("Another landing is at work here; this one waits for it.".into());
        let free = || Ok(self.lander().ok());
        let lander = poll_until(Instant::now() + THE_ONE_BEFORE, LOOK, free)?;
        let lander = lander.ok_or("the landing before this one is still at work")?;
        Ok((lander, None))
    }

    fn swaps(&self, refs: String) -> Result<(), Error> {
        let how = ["update-ref", "--stdin"];
        let (status, _) = git::run_with_input(&self.root, &how, &[], refs, soon(), 1024)?;
        let moved = status.success().then_some(());
        moved.ok_or_else(|| "Git could not set the line aside or back".into())
    }

    fn sets_the_line_aside(&self) -> Result<String, Error> {
        let _lock = self.lock()?;
        if !self.is_off() {
            return Err("the line was just switched on: run this again".into());
        }
        let Some(line) = commit_at(&self.root, LINE) else {
            let no_line = run(&self.root, &["rev-parse", "HEAD^{tree}"])?;
            self.swaps(format!("create {ASIDE} {no_line}\n"))?;
            return Ok("0".into());
        };
        let here = || (self.remote.clone(), self.onto.clone());
        let (remote, onto) = saved(&self.own).unwrap_or_else(here);
        let range = format!("refs/langspan/land/{remote}/{onto}..{LINE}^1");
        let waits = run(
            &self.root,
            &["rev-list", "--count", "--first-parent", &range],
        )?;
        self.swaps(format!("create {ASIDE} {line}\ndelete {LINE} {line}\n"))?;
        Ok(waits)
    }

    fn puts_the_line_back(&self) -> Result<(), Error> {
        let _lock = self.lock()?;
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
        whole.ok_or_else(|| "a landing is at work here: run this again when it is done".into())
    }

    pub(super) fn has_its_line(&self) -> Result<(), Error> {
        if let Err(busy) = self.is_whole() {
            let _lander = self.lander().map_err(|_| busy)?;
            self.puts_the_line_back()?;
        }
        Ok(())
    }
}
