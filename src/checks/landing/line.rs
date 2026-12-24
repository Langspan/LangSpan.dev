use super::own_folder::{back, follow, make};
use super::{Check, GIT_BUDGET, Target, checkout, gate, gate_log};
use crate::{
    Error,
    checks::integrate::{Ran, Shape, is_ancestor, push_candidate, remote_tip},
    fs::local,
    git::{self, line_writer::LineWriter},
    process::bounded::{poll_until, wait_for_deadline},
};
use std::{
    fs::File,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) const LINE: &str = "refs/langspan/line";
const TURN: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(20);
const WATCH: Duration = Duration::from_secs(1);
const WATCH_AT_MOST: Duration = Duration::from_secs(60);
const STOPPED: [i32; 2] = [128 + 9, 128 + 15];
const LISTED: usize = 64 << 20;

pub(super) struct Place {
    pub(super) root: PathBuf,
    own: PathBuf,
    config: gate::Config,
    main: String,
}

pub(super) struct Turn {
    pub(super) writer: LineWriter,
    _lock: File,
}

pub(super) fn soon() -> Instant {
    Instant::now() + GIT_BUDGET
}

pub(super) fn run(at: &Path, args: &[&str]) -> Result<String, Error> {
    let (status, output, errors) = git::run_with_errors(at, args, &[], soon(), LISTED)?;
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

pub(super) fn named(at: &Path, commit: &str) -> String {
    let ask = ["log", "-1", "--format=%h \"%s\" by %an", commit];
    let named = run(at, &ask).unwrap_or_else(|_| commit.to_owned());
    crate::text::clean(&named, 200)
}

impl Place {
    pub(super) fn at(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
        let found = git::identity(cwd, soon())?;
        let config = gate::read(&found.root, "HEAD", soon())?;
        let id = crate::ids::wire_id("line", &[&found.common_dir.to_string_lossy()]);
        let own = std::path::absolute(state_dir)?.join("line").join(id);
        local::private_directory(&own)?;
        Ok(Self {
            root: found.root,
            own,
            main: format!("refs/langspan/land/{}/{}", config.remote, config.onto),
            config,
        })
    }

    pub(super) fn fetch(&self) -> Result<String, Error> {
        remote_tip(&self.root, &self.config.remote, &self.config.onto, soon())
    }

    pub(super) fn lock(&self) -> Result<File, Error> {
        let lock = local::private_file(&self.own.join("lock"), true)?;
        let free = || Ok(lock.try_lock().is_ok().then_some(()));
        poll_until(Instant::now() + TURN, POLL, free)?.ok_or("others are using the line")?;
        Ok(lock)
    }

    pub(super) fn turn(&self) -> Result<Turn, Error> {
        let lock = self.lock()?;
        let writer = LineWriter::open(&self.root, &self.main, &self.own.join("writer"))?;
        Ok(Turn {
            writer,
            _lock: lock,
        })
    }

    pub(super) fn tip(&self) -> Result<String, Error> {
        commit_at(&self.root, &format!("{LINE}^1"))
            .or_else(|| commit_at(&self.root, &self.main))
            .ok_or_else(|| format!("there is no {} yet", self.main).into())
    }

    pub(super) fn mains(&self) -> impl Iterator<Item = String> {
        let seen = format!("refs/remotes/{}/{}", self.config.remote, self.config.onto);
        let names = [self.main.clone(), seen].into_iter();
        names.filter_map(|name| commit_at(&self.root, &name))
    }

    pub(super) fn log_of(&self, piece: &str) -> PathBuf {
        self.own.join(format!("{piece}.log"))
    }

    fn check(&self, main: &str, commit: &str) -> Result<Option<Passed>, Error> {
        let config = gate::read(&self.root, main, soon())?;
        let log = self.own.join("check.log");
        let check = Check {
            argv: config.gate,
            timeout_s: config.timeout_s,
            symbols: false,
            log: Some(log.clone()),
            baseline: true,
        };
        let target = Target {
            workspace_id: "line".into(),
            remote: self.config.remote.clone(),
            onto: self.config.onto.clone(),
            name: "line".into(),
            branches: Vec::new(),
            shape: Shape::default(),
        };
        let limit = Duration::from_secs(check.timeout_s);
        let run = |dir: &Path| {
            let log = local::private_file(&log, true)?;
            log.set_len(0)?;
            checkout::run_policy(dir, main, &check.argv, limit, &log, &[])
        };
        let (ran, _) = checkout::run(&self.own, &self.root, &target, commit, &check, run)?;
        match ran {
            Ran::Exited(0) => Ok(Some(Passed(commit.to_owned()))),
            Ran::Exited(code) if !STOPPED.contains(&code) => Ok(None),
            _ => {
                let limit = limit.as_secs();
                let why = format!("the check gave no result: it was killed or took over {limit} s");
                Err(format!(
                    "{why}. Nobody is blamed and nothing lands: {}",
                    log.display()
                )
                .into())
            }
        }
    }

    fn push(&self, Passed(commit): Passed) -> Result<bool, Error> {
        let (remote, onto) = (&self.config.remote, &self.config.onto);
        match push_candidate(&self.root, remote, onto, &commit, soon())? {
            None => {}
            Some(refusal) if refusal.stale() => return Ok(false),
            Some(refusal) => return Err(refusal.cause.into()),
        }
        let main = self.fetch()?;
        Ok(is_ancestor(&self.root, &commit, &main, soon())?)
    }
}

struct Passed(String);

struct Waiting {
    id: String,
    commit: String,
}

pub fn line(
    state_dir: &Path,
    cwd: &Path,
    form: &[&str],
    say: &mut dyn FnMut(String),
) -> Result<u8, Error> {
    match form {
        ["folder", path] => say(make(state_dir, cwd, path.as_ref())?),
        ["follow"] => {
            let (done, said) = follow(state_dir, cwd)?;
            say(said);
            return Ok(u8::from(!done));
        }
        ["back", commit] => say(back(state_dir, cwd, commit)?),
        ["land"] | ["land", "watch"] => land(&Place::at(state_dir, cwd)?, form.len() == 2, say)?,
        _ => {
            return Err(
                "usage: langspan line folder PATH | follow | back COMMIT | land [watch]".into(),
            );
        }
    }
    Ok(0)
}

fn land(place: &Place, watch: bool, say: &mut dyn FnMut(String)) -> Result<(), Error> {
    let lock = place.own.join("land.lock");
    let only = local::private_file(&lock, true)?;
    if only.try_lock().is_err() {
        return Err("another lander is at work on this repository".into());
    }
    let (mut taken, mut wait, mut last) = (false, WATCH, String::new());
    loop {
        let landed = loop {
            match place.round(&mut taken, say) {
                Ok(true) => {}
                Ok(false) => break Ok(()),
                Err(why) => break Err(why),
            }
        };
        if !watch || !lock.exists() || !place.root.exists() {
            return landed;
        }
        match landed {
            Ok(()) => (wait, last) = (WATCH, String::new()),
            Err(why) => {
                let why = why.to_string();
                if why != last {
                    say(format!("{why}\nThe lander goes on trying."));
                }
                last = why;
            }
        }
        wait_for_deadline(Instant::now() + wait);
        if !last.is_empty() {
            wait = WATCH_AT_MOST.min(wait * 2);
        }
    }
}

impl Place {
    fn waiting(
        &self,
        main: &str,
        bad: &[String],
        say: &mut dyn FnMut(String),
    ) -> Result<Vec<Waiting>, Error> {
        if commit_at(&self.root, LINE).is_none() {
            return Ok(Vec::new());
        }
        let turn = self.turn()?;
        let back = turn.writer.remake(bad);
        for (id, why) in back.map_err(|why| format!("the line stays as it was: {why:?}"))? {
            let piece = named(&self.root, &id);
            say(format!("{piece} went back to its author: {why:?}"));
        }
        let format = "--format=%H %(trailers:key=LangSpan-Piece,valueonly,separator=%x20)";
        let range = format!("{main}..{}", self.tip()?);
        let ask = ["log", "--reverse", "--first-parent", format, &range];
        let listed = run(&self.root, &ask)?;
        let read = |line: &str| {
            let (commit, ids) = line.split_once(' ').unwrap_or((line, ""));
            let id = ids.split(' ').next_back().filter(|id| !id.is_empty());
            Waiting {
                id: id.unwrap_or(commit).to_owned(),
                commit: commit.to_owned(),
            }
        };
        Ok(listed.lines().map(read).collect())
    }

    fn round(&self, taken: &mut bool, say: &mut dyn FnMut(String)) -> Result<bool, Error> {
        let main = self.fetch()?;
        let pieces = self.waiting(&main, &[], say)?;
        let Some(last) = pieces.last() else {
            return Ok(false);
        };
        let mut push = |passed: Passed, count: usize| {
            let onto = &self.config.onto;
            let commit = passed.0.clone();
            let moved = self.push(passed)?;
            *taken &= !moved;
            say(match moved {
                true => format!("{count} piece(s) checked and on {onto}, now at {commit:.10}"),
                false => format!("{onto} moved during the check: the line is made again"),
            });
            Ok::<_, Error>(moved)
        };
        if let Some(passed) = self.check(&main, &last.commit)? {
            push(passed, pieces.len())?;
            return Ok(true);
        }
        let at = |nth: usize| pieces.get(nth - 1).ok_or("no such piece");
        let (mut good, mut low, mut high) = (None, 0, pieces.len());
        while high - low > 1 {
            let middle = usize::midpoint(low, high);
            match self.check(&main, &at(middle)?.commit)? {
                Some(passed) => (good, low) = (Some(passed), middle),
                None => high = middle,
            }
        }
        if let Some(passed) = good {
            if !push(passed, low)? {
                return Ok(true);
            }
        } else if self.check(&main, &main)?.is_none() {
            let (onto, log) = (&self.config.onto, self.own.join("check.log"));
            let why = "itself fails its check, so nobody is blamed and nothing lands";
            return Err(format!("{onto} {why}: {}", log.display()).into());
        }
        let suspect = at(high)?;
        if let Some(passed) = self.check(&main, &suspect.commit)? {
            push(passed, high - low)?;
            return Ok(true);
        }
        let checked = self.own.join("check.log");
        if std::mem::replace(taken, true) {
            let (piece, onto) = (named(&self.root, &suspect.commit), &self.config.onto);
            let why = format!(
                "{piece} fails the check too, and nothing landed since the last piece was taken out. So {onto} or this machine is suspect, and no more pieces are taken out"
            );
            return Err(format!("{why}: {}", checked.display()).into());
        }
        let log = self.log_of(&suspect.id);
        std::fs::copy(checked, &log)?;
        gate_log::record_failure(&log, &self.config.onto)?;
        let piece = named(&self.root, &suspect.commit);
        let main = self.fetch()?;
        self.waiting(&main, std::slice::from_ref(&suspect.id), say)?;
        say(format!(
            "{piece} fails the check twice and is taken out; {}",
            gate_log::failure(&log)?
        ));
        Ok(true)
    }
}
