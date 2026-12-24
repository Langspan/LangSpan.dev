use super::line::{LINE, Place, commit_at, named, run, saved, soon};
use super::own_folder::Folder;
use super::{found_check, gate_log};
use crate::{
    Error,
    fs::local,
    git::{self, line_writer::Answer},
    process::bounded::poll_until,
};
use std::{
    fs::File,
    path::Path,
    time::{Duration, Instant},
};

const ASIDE: &str = "refs/langspan/line-aside";
const THE_ONE_BEFORE: Duration = Duration::from_secs(60 * 60);
const LOOK: Duration = Duration::from_millis(200);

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
    let check = found_check::look(&place.root, &place.own, &main, (&place.remote, &place.onto))?;
    if !check.is_empty() {
        say(check.trim_start().to_owned());
    }
    if place.is_off() {
        let _lander = place.lander_after_the_one_before(say)?;
        place.puts_the_line_back()?;
        let waits = place.sets_the_line_aside()?;
        let landed = folder.put_on_the_line(commits, say).and_then(|given| {
            place.rounds(&mut false, &|| false, say)?;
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
    let given = folder.put_on_the_line(commits, say)?;
    let _lander = place.lander_after_the_one_before(say)?;
    place.rounds(&mut false, &|| place.is_off(), say)?;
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
    fn lander_after_the_one_before(&self, say: &mut dyn FnMut(String)) -> Result<File, Error> {
        if let Ok(lander) = self.lander() {
            return Ok(lander);
        }
        say("Another landing is at work here; this one waits for it.".into());
        let free = || Ok(self.lander().ok());
        poll_until(Instant::now() + THE_ONE_BEFORE, LOOK, free)?
            .ok_or_else(|| "the landing before this one is still at work".into())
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
            return Ok("0".into());
        };
        let (remote, onto) = saved(&self.own).ok_or("the line has no branch to land on")?;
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
        let Some(line) = commit_at(&self.root, ASIDE) else {
            return Ok(());
        };
        let now = commit_at(&self.root, LINE).unwrap_or_default();
        let back = match now.is_empty() {
            true => format!("create {LINE} {line}\n"),
            false => format!("update {LINE} {line} {now}\n"),
        };
        self.swaps(format!("{back}delete {ASIDE} {line}\n"))
    }

    pub(super) fn is_whole(&self) -> Result<(), Error> {
        let whole = commit_at(&self.root, ASIDE).is_none().then_some(());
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
