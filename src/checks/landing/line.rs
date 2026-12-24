//! The landing over the line of `git::line_writer`: agents commit in folders of
//! their own (`folder`), each commit joins the line at once, and the lander here
//! checks the line and pushes exactly the commit that passed.

mod folder;

pub use folder::{back, follow, make};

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

const LINE: &str = "refs/langspan/line";
const TURN: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(20);
const WATCH: Duration = Duration::from_secs(1);
const LISTED: usize = 64 << 20;

/// One repository's line, as seen from one checkout of it.
struct Place {
    root: PathBuf,
    /// Outside every checkout: the locks, the logs and the check's folder.
    own: PathBuf,
    config: gate::Config,
    main: String,
}

/// Held by everybody who changes the line or a folder that stands on it.
struct Turn {
    writer: LineWriter,
    _lock: File,
}

fn soon() -> Instant {
    Instant::now() + GIT_BUDGET
}

fn run(at: &Path, args: &[&str]) -> Result<String, Error> {
    let (status, output, errors) = git::run_with_errors(at, args, &[], soon(), LISTED)?;
    if !status.success() {
        let what = args.first().copied().unwrap_or_default();
        return Err(format!("git {what} failed: {}", git::said(&errors)).into());
    }
    Ok(String::from_utf8(output)?.trim_end().to_owned())
}

fn commit_at(at: &Path, name: &str) -> Option<String> {
    let name = format!("{name}^{{commit}}");
    run(at, &["rev-parse", "--verify", "--quiet", &name]).ok()
}

/// A commit as people know it, with the start of its ID.
fn named(at: &Path, commit: &str) -> String {
    let ask = ["log", "-1", "--format=%h \"%s\" by %an", commit];
    let named = run(at, &ask).unwrap_or_else(|_| commit.to_owned());
    crate::text::clean(&named, 200)
}

impl Place {
    fn at(state_dir: &Path, cwd: &Path) -> Result<Self, Error> {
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

    fn fetch(&self) -> Result<String, Error> {
        remote_tip(&self.root, &self.config.remote, &self.config.onto, soon())
    }

    fn lock(&self) -> Result<File, Error> {
        let lock = local::private_file(&self.own.join("lock"), true)?;
        let free = || Ok(lock.try_lock().is_ok().then_some(()));
        poll_until(Instant::now() + TURN, POLL, free)?.ok_or("others are using the line")?;
        Ok(lock)
    }

    fn turn(&self) -> Result<Turn, Error> {
        let lock = self.lock()?;
        let writer = LineWriter::open(&self.root, &self.main, &self.own.join("writer"))?;
        Ok(Turn {
            writer,
            _lock: lock,
        })
    }

    /// What a folder stands on and the lander pushes.
    fn tip(&self) -> Result<String, Error> {
        commit_at(&self.root, &format!("{LINE}^1"))
            .or_else(|| commit_at(&self.root, &self.main))
            .ok_or_else(|| format!("there is no {} yet", self.main).into())
    }

    fn log_of(&self, piece: &str) -> PathBuf {
        self.own.join(format!("{piece}.log"))
    }

    /// The check of main as fetched, run on exactly `commit`.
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
        Ok((ran == Ran::Exited(0)).then(|| Passed(commit.to_owned())))
    }

    /// The only way to main: a commit that passed, never forced. False if
    /// somebody else moved main.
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

/// A commit whose check passed. Only `Place::check` makes one.
struct Passed(String);

struct Waiting {
    id: String,
    commit: String,
}

/// Check and push until nothing waits, or with `watch` for good.
pub fn land(
    state_dir: &Path,
    cwd: &Path,
    watch: bool,
    say: &mut dyn FnMut(String),
) -> Result<(), Error> {
    let place = Place::at(state_dir, cwd)?;
    let only = local::private_file(&place.own.join("land.lock"), true)?;
    if only.try_lock().is_err() {
        return Err("another lander is at work on this repository".into());
    }
    loop {
        while place.round(say)? {}
        if !watch {
            return Ok(());
        }
        wait_for_deadline(Instant::now() + WATCH);
    }
}

impl Place {
    /// The line on main as it is now, and the pieces that wait on it.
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

    /// One check of everything that waits. If it fails, halving finds the piece.
    /// Returns whether to look again.
    fn round(&self, say: &mut dyn FnMut(String)) -> Result<bool, Error> {
        let main = self.fetch()?;
        let pieces = self.waiting(&main, &[], say)?;
        let Some(last) = pieces.last() else {
            return Ok(false);
        };
        let mut push = |passed: Passed, count: usize| {
            let onto = &self.config.onto;
            let commit = passed.0.clone();
            let moved = self.push(passed)?;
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
        let (mut good, mut low, mut high) = (None, 0, pieces.len());
        while high - low > 1 {
            let middle = usize::midpoint(low, high);
            match self.check(&main, &pieces[middle - 1].commit)? {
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
        let suspect = &pieces[high - 1];
        if let Some(passed) = self.check(&main, &suspect.commit)? {
            push(passed, high - low)?;
            return Ok(true);
        }
        let log = self.log_of(&suspect.id);
        std::fs::copy(self.own.join("check.log"), &log)?;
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
